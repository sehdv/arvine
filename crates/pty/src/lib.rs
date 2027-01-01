use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::Instant;

use arvine_mux::osc::{OscEvent, OscParser};
use arvine_mux::wake::Wake;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

pub mod busy;
mod emulator;
use emulator::Emulator;
mod find;
pub use find::find_in_snapshot;

pub const DEFAULT_SCROLLBACK_LINES: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellColor {
    Default,
    Rgb(u8, u8, u8),
    /// One of the 16 named colors, kept as an index so the UI can theme it.
    Ansi(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyledSpan {
    pub text: String,
    pub fg: CellColor,
    pub bg: CellColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub dim: bool,
    pub inverse: bool,
}

/// Cells of one row that a match covers, from column `start` to before column `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    pub row: usize,
    pub start: u16,
    pub end: u16,
}

/// One match, top row first; it has more than one piece when it runs over a wrapped row end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub pieces: Vec<Piece>,
}

/// Matches oldest first: the newest 10,000, with `more` set when older ones were left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub matches: Vec<Match>,
    pub more: bool,
    /// Lines that moved into the history while the view was held (`hold_view`), read with the rows.
    /// Between two results of one stretch in which the hold stayed on, a row moved up by the
    /// difference. When the hold goes on or off, or lines cannot be tracked (a reset, a cleared
    /// history, a resize, a switch of screens), it jumps by 2^32, past every row: the caller then
    /// does what it does without a hold.
    pub pushed: u64,
    /// Lines the view was scrolled back, read with the rows.
    pub scrollback_offset: usize,
}

#[derive(Debug, Clone)]
pub struct PtyConfig {
    pub program: Option<String>,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub cols: u16,
    pub rows: u16,
    pub scrollback_lines: usize,
    pub env: BTreeMap<String, String>,
    /// Notified from the reader thread whenever output or liveness changes.
    pub wake: Option<Wake>,
}

impl Default for PtyConfig {
    fn default() -> Self {
        Self {
            program: None,
            args: Vec::new(),
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            cols: 100,
            rows: 30,
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            env: BTreeMap::new(),
            wake: None,
        }
    }
}

/// The shape the program asked the cursor to have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Bar,
    Underline,
}

// The emulator converts with `into`, so that tests can compile its source without naming this enum.
impl From<alacritty_terminal::vte::ansi::CursorShape> for CursorShape {
    fn from(shape: alacritty_terminal::vte::ansi::CursorShape) -> Self {
        use alacritty_terminal::vte::ansi::CursorShape as Asked;
        match shape {
            Asked::Beam => Self::Bar,
            Asked::Underline => Self::Underline,
            Asked::Block | Asked::HollowBlock | Asked::Hidden => Self::Block,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenSnapshot {
    pub cols: u16,
    pub rows: u16,
    pub lines: Vec<String>,
    pub styled_lines: Vec<Vec<StyledSpan>>,
    /// Per row: true when the row soft-wraps into the next one.
    pub wrapped: Vec<bool>,
    pub cursor_row: u16,
    pub cursor_col: u16,
    /// False while the program has the cursor hidden.
    pub cursor_visible: bool,
    /// Block unless the program asked otherwise. No blinking: an idle window stays idle.
    pub cursor_shape: CursorShape,
    pub scrollback_offset: usize,
    pub alive: bool,
}

type SharedWriter = Arc<Mutex<Box<dyn Write + Send>>>;

pub struct PtySession {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: SharedWriter,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    emulator: Arc<Mutex<Emulator>>,
    /// Tells the emulator that input was sent, without its lock.
    input: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<OscEvent>>>,
    alive: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    exit: Mutex<Option<i32>>,
    /// The started program is a shell without arguments.
    shell: bool,
}

impl PtySession {
    pub fn spawn(config: PtyConfig) -> Result<Self, String> {
        check_size(config.cols, config.rows)?;
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: config.rows,
                cols: config.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("open pty: {e}"))?;

        let asked = config.program.is_some();
        let program = match config.program {
            Some(p) => {
                let env_path = config
                    .env
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
                    .map(|(_, v)| v.as_str());
                let resolved = resolve_with_path(&p, env_path);
                check_batch_args(&guard_program(&resolved), &config.args)?;
                resolved
            }
            None => default_shell(),
        };
        let shell = busy::is_shell(asked.then_some(program.as_str()), &config.args);
        let mut cmd = CommandBuilder::new(&program);
        for arg in &config.args {
            cmd.arg(arg);
        }
        cmd.cwd(&config.cwd);
        for (k, v) in &config.env {
            cmd.env(k, v);
        }
        if cfg!(windows) {
            let prompt = cmd_prompt(&program, &config.args, cmd.iter_full_env_as_str());
            if let Some(prompt) = prompt {
                // Mark A in front, so that the pane knows where its prompts begin.
                cmd.env("PROMPT", format!(r"$E]133;A$E\{prompt}"));
            }
        }

        #[cfg(windows)]
        restore_ctrl_c();
        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("spawn pty command '{program}': {e}"))?;
        drop(pair.slave);

        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("clone pty reader: {e}"))?;
        let writer = Arc::new(Mutex::new(
            pair.master
                .take_writer()
                .map_err(|e| format!("take pty writer: {e}"))?,
        ));

        let emulator = Emulator::new(config.cols, config.rows, config.scrollback_lines);
        let input = emulator.input();
        let emulator = Arc::new(Mutex::new(emulator));
        let events = Arc::new(Mutex::new(Vec::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let generation = Arc::new(AtomicU64::new(1));

        let gen_bg = Arc::clone(&generation);
        let wake = config.wake;
        let changed = move || {
            gen_bg.fetch_add(1, Ordering::Release);
            if let Some(w) = &wake {
                w.notify();
            }
        };
        spawn_reader(
            reader,
            Arc::clone(&writer),
            Arc::clone(&emulator),
            Arc::clone(&events),
            Arc::clone(&alive),
            changed,
        );

        Ok(Self {
            master: Mutex::new(pair.master),
            writer,
            child: Mutex::new(child),
            emulator,
            input,
            events,
            alive,
            generation,
            exit: Mutex::new(None),
            shell,
        })
    }

    /// Monotonic dirty counter incremented whenever PTY output, resize, scrollback,
    /// or liveness changes. Allows UI loops to skip repaints with ~0% idle CPU.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn write_input(&self, bytes: &[u8]) -> Result<(), String> {
        // Typed, pasted or sent by a command: the terminal's own replies and resizes do not
        // come this way.
        self.input.store(true, Ordering::SeqCst);
        let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        w.write_all(bytes).map_err(|e| format!("write pty: {e}"))?;
        w.flush().map_err(|e| format!("flush pty: {e}"))?;
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        check_size(cols, rows)?;
        let master = self.master.lock().unwrap_or_else(|e| e.into_inner());
        resize_both(&self.emulator, cols, rows, || {
            master
                .resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| format!("resize pty: {e}"))
        })?;
        self.generation.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub fn scroll_up(&self, lines: usize) -> usize {
        let mut emu = self.emulator();
        emu.scroll_up(lines);
        self.generation.fetch_add(1, Ordering::Release);
        emu.scrollback_offset()
    }

    pub fn scroll_down(&self, lines: usize) -> usize {
        let mut emu = self.emulator();
        emu.scroll_down(lines);
        self.generation.fetch_add(1, Ordering::Release);
        emu.scrollback_offset()
    }

    /// Plain text search through history and screen (only the screen on the alternate screen).
    /// Upper and lower case are the same unless `text` has an upper case letter. A match may run
    /// over a wrapped row end, never over a line break. There is no Unicode normalisation.
    ///
    /// A piece's `row` counts up from the last screen row (0) and holds until the next output,
    /// resize or clear.
    pub fn find(&self, text: &str) -> Found {
        // The lock is released before the matching.
        let (rows, pushed, scrollback_offset) = {
            let emulator = self.emulator();
            (
                find::rows(&emulator),
                emulator.pushed(),
                emulator.scrollback_offset(),
            )
        };
        Found {
            pushed,
            scrollback_offset,
            ..find::search(&rows, text)
        }
    }

    /// Scrolls so that `row`, as `find` counts it, is visible; false when it is not there.
    pub fn show_row(&self, row: usize) -> bool {
        self.show(|emu| find::show_row(emu, row))
    }

    /// Shows a match of an earlier `find` made while the view was held: `row` is its piece's row
    /// and `pushed` that result's `Found::pushed`. Lines that arrived since are counted in, under
    /// one lock with the scroll, and the hold stays on. False, with nothing changed, when the row
    /// can no longer be placed (`pushed` jumped or the hold is off) or has left the history.
    pub fn show_found(&self, row: usize, pushed: u64) -> bool {
        self.show(|emu| find::show_found(emu, row, pushed))
    }

    fn show(&self, scroll: impl FnOnce(&mut Emulator) -> bool) -> bool {
        let mut emu = self.emulator();
        let before = emu.scrollback_offset();
        let there = scroll(&mut emu);
        if emu.scrollback_offset() != before {
            self.generation.fetch_add(1, Ordering::Release);
        }
        there
    }

    pub fn scroll_to_bottom(&self) {
        let mut emu = self.emulator();
        if emu.scrollback_offset() != 0 {
            self.generation.fetch_add(1, Ordering::Release);
        }
        // Also at the bottom: it ends a hold.
        emu.scroll_to_bottom();
    }

    /// While on, output keeps the same lines in view, also from the bottom, until the user
    /// scrolls, the size or screen changes or the history is cleared.
    pub fn hold_view(&self, on: bool) {
        self.emulator().hold_view(on);
    }

    /// Scrolls to the nearest prompt above the top of the view, prompt in the first row; false
    /// when there is none. Shells tell where their prompts begin with OSC 133;A.
    pub fn previous_prompt(&self) -> bool {
        self.jump(Emulator::previous_prompt)
    }

    /// Scrolls to the nearest prompt below the top of the view; one on the last screen can only
    /// be reached at the bottom. Without one, goes to the bottom and returns false.
    pub fn next_prompt(&self) -> bool {
        self.jump(Emulator::next_prompt)
    }

    fn jump(&self, to: fn(&mut Emulator) -> bool) -> bool {
        let mut emu = self.emulator();
        let before = emu.scrollback_offset();
        let there = to(&mut emu);
        if emu.scrollback_offset() != before {
            self.generation.fetch_add(1, Ordering::Release);
        }
        there
    }

    /// True while a full-screen app (alternate screen) is running.
    pub fn in_alternate_screen(&self) -> bool {
        self.emulator().alternate_screen()
    }

    /// True while the app has enabled bracketed paste mode (DECSET 2004).
    pub fn bracketed_paste(&self) -> bool {
        self.emulator().bracketed_paste()
    }

    pub fn scrollback_offset(&self) -> usize {
        self.emulator().scrollback_offset()
    }

    pub fn snapshot(&self) -> ScreenSnapshot {
        self.emulator().snapshot(self.is_alive())
    }

    fn emulator(&self) -> MutexGuard<'_, Emulator> {
        self.emulator.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn drain_events(&self) -> Vec<OscEvent> {
        let mut q = self.events.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *q)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Exit code once the child has exited; None while it runs. Never blocks.
    pub fn exit_code(&self) -> Option<i32> {
        // Not gated on `alive`: on Windows the reader may not see EOF after the child exits.
        let mut cached = self.exit.lock().unwrap_or_else(|e| e.into_inner());
        if cached.is_some() {
            return *cached;
        }
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(Some(status)) = child.try_wait() {
            *cached = Some(status.exit_code() as i32);
        }
        *cached
    }

    /// True while closing the pane would stop work: a living program, or a shell that runs a
    /// command. Unknown counts as true. Never blocks on the child.
    pub fn runs_command(&self, running: &busy::Running) -> bool {
        let ended = self.exit_code().is_some();
        let pid = self
            .child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .process_id();
        let active = pid
            .filter(|_| self.shell && !ended)
            .and_then(|pid| running.active(pid, &self.master));
        busy::busy(self.shell, ended, active)
    }

    /// Last `max_lines` lines of history plus screen, oldest first, trailing blanks
    /// dropped. Keeps the scroll offset and does not bump `generation`.
    pub fn tail(&self, max_lines: usize) -> Vec<String> {
        self.emulator().tail(max_lines)
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.kill();
    }
}

/// Lets Ctrl+C reach the programs in a pane. A process started with it disabled (a new process
/// group, or a parent that ignores it) hands that on to every child. Once, before the first one.
/// https://learn.microsoft.com/en-us/windows/console/setconsolectrlhandler
#[cfg(windows)]
fn restore_ctrl_c() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: no handler pointer is passed; only this process's ignore flag changes. A
        // failure leaves Ctrl+C as it was, so the result is ignored.
        unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0) };
    });
}

fn check_size(cols: u16, rows: u16) -> Result<(), String> {
    match (cols, rows) {
        (_, 0) => Err("pty rows must be >= 1".to_string()),
        (0, _) => Err("pty cols must be >= 1".to_string()),
        _ => Ok(()),
    }
}

/// Resizes the console, then the emulator, under one emulator lock: the console can repaint for
/// the new size at once, and the reader must not apply that to the old grid, which loses or
/// doubles history lines.
// shortcut: hundreds of unread resizes could block the console call while the reader waits for
// this lock, hanging both; revisit if a reader can stall that long.
fn resize_both(
    emulator: &Mutex<Emulator>,
    cols: u16,
    rows: u16,
    console: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let mut emulator = emulator.lock().unwrap_or_else(|e| e.into_inner());
    console()?;
    emulator.resize(cols, rows);
    Ok(())
}

/// Reads output until EOF, calling `changed` after each change. A second thread shows a
/// synchronized update at its deadline, because the reader may be blocked by then; it sleeps
/// until a deadline is sent and ends with the reader.
fn spawn_reader(
    mut reader: Box<dyn Read + Send>,
    writer: SharedWriter,
    emulator: Arc<Mutex<Emulator>>,
    events: Arc<Mutex<Vec<OscEvent>>>,
    alive: Arc<AtomicBool>,
    changed: impl Fn() + Clone + Send + 'static,
) {
    let (deadline_tx, deadline_rx) = mpsc::channel::<Instant>();
    {
        let (writer, emulator, changed) = (writer.clone(), emulator.clone(), changed.clone());
        std::thread::spawn(move || {
            for deadline in deadline_rx {
                std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
                let replies = {
                    let mut emu = emulator.lock().unwrap_or_else(|e| e.into_inner());
                    // Ended already, or extended: then its new deadline is queued too.
                    if emu.sync_deadline().is_none_or(|d| d > Instant::now()) {
                        continue;
                    }
                    emu.flush_sync()
                };
                changed();
                send_replies(&writer, &replies);
            }
        });
    }
    std::thread::spawn(move || {
        let mut osc = OscParser::new();
        let mut buf = vec![0u8; 65536];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => {
                    // Nobody is left to read the replies.
                    let _ = emulator
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .flush_sync();
                    alive.store(false, Ordering::SeqCst);
                    changed();
                    break;
                }
                Ok(n) => {
                    let chunk = &buf[..n];
                    let parsed = osc.feed(chunk);
                    if !parsed.is_empty() {
                        let mut q = events.lock().unwrap_or_else(|e| e.into_inner());
                        q.extend(parsed);
                    }
                    let (replies, deadline) = {
                        let mut emu = emulator.lock().unwrap_or_else(|e| e.into_inner());
                        (emu.advance(chunk), emu.sync_deadline())
                    };
                    if let Some(deadline) = deadline {
                        let _ = deadline_tx.send(deadline);
                    }
                    changed();
                    send_replies(&writer, &replies);
                }
            }
        }
    });
}

/// Answers terminal queries. Call without the emulator lock: the write blocks while the program
/// does not read.
fn send_replies(writer: &SharedWriter, replies: &str) {
    if replies.is_empty() {
        return;
    }
    let mut w = writer.lock().unwrap_or_else(|e| e.into_inner());
    let _ = w.write_all(replies.as_bytes());
    let _ = w.flush();
}

/// Pure helper for deterministic ANSI-to-styled-span tests.
pub fn render_ansi_spans(bytes: &[u8], cols: u16, rows: u16) -> Vec<Vec<StyledSpan>> {
    let mut emu = Emulator::new(cols.max(1), rows.max(1), 0);
    let _ = emu.advance(bytes);
    emu.styled_lines()
}

/// Crisp modern dark-terminal 16-color ANSI palette.
pub const ANSI16: [(u8, u8, u8); 16] = [
    (0x18, 0x18, 0x18), // 0 black
    (0xe0, 0x6c, 0x75), // 1 red
    (0x73, 0xc9, 0x91), // 2 green
    (0xe5, 0xc0, 0x7b), // 3 yellow
    (0x61, 0xaf, 0xef), // 4 blue
    (0xc6, 0x78, 0xdd), // 5 magenta
    (0x56, 0xb6, 0xc2), // 6 cyan
    (0xd4, 0xd4, 0xd4), // 7 white
    (0x66, 0x66, 0x66), // 8 bright black
    (0xf4, 0x87, 0x71), // 9 bright red
    (0x89, 0xd1, 0x85), // 10 bright green
    (0xf5, 0xd7, 0x8a), // 11 bright yellow
    (0x7d, 0xc4, 0xff), // 12 bright blue
    (0xd6, 0x99, 0xe8), // 13 bright magenta
    (0x72, 0xd1, 0xdc), // 14 bright cyan
    (0xff, 0xff, 0xff), // 15 bright white
];

fn xterm256_to_rgb(idx: u8) -> (u8, u8, u8) {
    match idx {
        0..=15 => ANSI16[usize::from(idx)],
        16..=231 => {
            let n = idx - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            let scale = |c: u8| if c == 0 { 0 } else { 55 + c * 40 };
            (scale(r), scale(g), scale(b))
        }
        232..=255 => {
            let v = 8 + (idx - 232) * 10;
            (v, v, v)
        }
    }
}

fn default_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".to_string())
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
    }
}

/// The PROMPT that makes an interactive cmd report its folder (OSC 9;9) before showing the usual
/// `$P$G`. None for other programs, for cmd with arguments and when the user chose a prompt. cmd
/// hands its own default `$P$G` down to child processes, so that value counts as unset.
pub fn cmd_prompt<'a>(
    program: &str,
    args: &[String],
    env: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<&'static str> {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let interactive_cmd = args.is_empty()
        && (name.eq_ignore_ascii_case("cmd") || name.eq_ignore_ascii_case("cmd.exe"));
    let chosen = env
        .into_iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("PROMPT") && !v.eq_ignore_ascii_case("$P$G"));
    (interactive_cmd && !chosen).then_some(r"$E]9;9;$P$E\$P$G")
}

/// Reject args cmd.exe would run as syntax when the program is a .bat/.cmd file.
pub fn check_batch_args(program: &str, args: &[String]) -> Result<(), String> {
    let p = program.to_ascii_lowercase();
    if !(p.ends_with(".bat") || p.ends_with(".cmd")) {
        return Ok(());
    }
    for (i, a) in args.iter().enumerate() {
        if let Some(ch) = a.chars().find(|c| {
            matches!(
                c,
                '"' | '&' | '|' | '<' | '>' | '^' | '%' | '\r' | '\n' | '\0'
            )
        }) {
            return Err(format!(
                "argument {} contains a character cmd.exe would run as syntax ({ch:?}); batch programs cannot take it safely",
                i + 1
            ));
        }
    }
    Ok(())
}

/// The name `check_batch_args` must judge: anything not provably .exe/.com is treated as a batch file.
pub fn guard_name(resolved: &str, windows: bool) -> String {
    if !windows {
        return resolved.to_string();
    }
    let lower = resolved.to_ascii_lowercase();
    if [".exe", ".com", ".cmd", ".bat"]
        .iter()
        .any(|e| lower.ends_with(e))
    {
        resolved.to_string()
    } else {
        format!("{resolved}.cmd")
    }
}

pub fn guard_program(resolved: &str) -> String {
    guard_name(resolved, cfg!(windows))
}

/// Resolve a bare program name to a full path via PATH and PATHEXT (Windows only).
pub fn resolve_program(program: &str) -> String {
    resolve_with_path(program, None)
}

/// Like `resolve_program`, searching `path_override` (the pane env PATH) when given.
pub fn resolve_with_path(program: &str, path_override: Option<&str>) -> String {
    if !cfg!(windows) {
        return program.to_string();
    }
    let path = match path_override {
        Some(p) => p.to_string(),
        None => std::env::var("PATH").unwrap_or_default(),
    };
    let pathext = std::env::var("PATHEXT").unwrap_or_default();
    let resolved = resolve_in(program, &path, &pathext, &|p| p.exists());
    unwrap_npm_shim(&resolved, &|p| p.exists())
}

const CODEX_EXE_REL: [&str; 9] = [
    "node_modules",
    "@openai",
    "codex",
    "node_modules",
    "@openai",
    "codex-win32-x64",
    "vendor",
    "x86_64-pc-windows-msvc",
    "bin",
];

/// Swap the codex npm shim (codex.cmd/.bat) for the real codex.exe beside it, when present.
// shortcut: only the codex npm shim is unwrapped, so its prompts pass as plain arguments; other npm shims stay on the batch-argument guard
pub fn unwrap_npm_shim(resolved: &str, exists: &dyn Fn(&std::path::Path) -> bool) -> String {
    let p = std::path::Path::new(resolved);
    let stem_ok = p
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("codex"));
    let ext_ok = p
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    let Some(dir) = p.parent() else {
        return resolved.to_string();
    };
    if !(stem_ok && ext_ok) {
        return resolved.to_string();
    }
    let mut exe = dir.to_path_buf();
    exe.extend(CODEX_EXE_REL);
    exe.push("codex.exe");
    if exists(&exe) {
        exe.to_string_lossy().into_owned()
    } else {
        resolved.to_string()
    }
}

/// The search behind `resolve_program`; touches the OS only through `exists`.
pub fn resolve_in(
    program: &str,
    path_var: &str,
    pathext: &str,
    exists: &dyn Fn(&std::path::Path) -> bool,
) -> String {
    let lower = program.to_ascii_lowercase();
    let has_ext = [".exe", ".com", ".bat", ".cmd"]
        .iter()
        .any(|e| lower.ends_with(e));
    let default_exts = ".COM;.EXE;.BAT;.CMD";
    if program.contains(['/', '\\', ':']) {
        if !has_ext {
            let src = if pathext.is_empty() {
                default_exts
            } else {
                pathext
            };
            for ext in src.split(';').filter(|e| !e.is_empty()) {
                let cand = format!("{program}{ext}");
                if exists(std::path::Path::new(&cand)) {
                    return cand;
                }
            }
        }
        return program.to_string();
    }
    let exts: Vec<&str> = if has_ext {
        vec![""]
    } else {
        let src = if pathext.is_empty() {
            default_exts
        } else {
            pathext
        };
        src.split(';').filter(|e| !e.is_empty()).collect()
    };
    for dir in path_var.split(';').filter(|d| !d.is_empty()) {
        for ext in &exts {
            let cand = std::path::Path::new(dir).join(format!("{program}{ext}"));
            if exists(&cand) {
                return cand.to_string_lossy().into_owned();
            }
        }
    }
    program.to_string()
}

#[cfg(test)]
mod unwrap_tests {
    use super::unwrap_npm_shim;
    use std::path::{Path, PathBuf};

    fn exe_of(dir: &str) -> PathBuf {
        let mut p = PathBuf::from(dir);
        p.extend(super::CODEX_EXE_REL);
        p.push("codex.exe");
        p
    }

    #[test]
    fn table() {
        let exe = exe_of("npm");
        let has = |p: &Path| p == exe;
        let none = |_: &Path| false;
        let want = exe.to_string_lossy().into_owned();
        let shim = Path::new("npm")
            .join("codex.cmd")
            .to_string_lossy()
            .into_owned();
        assert_eq!(unwrap_npm_shim(&shim, &has), want);
        assert_eq!(unwrap_npm_shim(&shim, &none), shim);
        let upper = Path::new("npm")
            .join("CODEX.CMD")
            .to_string_lossy()
            .into_owned();
        assert_eq!(unwrap_npm_shim(&upper, &has), want);
        let bat = Path::new("npm")
            .join("codex.bat")
            .to_string_lossy()
            .into_owned();
        assert_eq!(unwrap_npm_shim(&bat, &has), want);
        let other = Path::new("npm")
            .join("claude.cmd")
            .to_string_lossy()
            .into_owned();
        assert_eq!(unwrap_npm_shim(&other, &has), other);
        let direct = Path::new("npm")
            .join("codex.exe")
            .to_string_lossy()
            .into_owned();
        assert_eq!(unwrap_npm_shim(&direct, &has), direct);
        assert_eq!(unwrap_npm_shim("codex", &has), "codex");
    }
}

#[cfg(test)]
mod resolve_tests {
    use super::resolve_in;
    use std::path::Path;

    fn run(prog: &str, path: &str, ext: &str, have: &[&str]) -> String {
        resolve_in(prog, path, ext, &|p: &Path| {
            have.iter()
                .any(|h| Path::new(h) == Path::new(&p.to_string_lossy().to_lowercase()))
        })
    }

    #[test]
    fn table() {
        let ext = ".com;.exe;.cmd";
        let both = ["d1/codex.exe", "d1/codex.cmd"];
        assert_eq!(
            run("codex", "d1", ext, &both),
            Path::new("d1").join("codex.exe").to_string_lossy()
        );
        assert_eq!(
            run("codex", "d1", ext, &["d1/codex.cmd"]),
            Path::new("d1").join("codex.cmd").to_string_lossy()
        );
        assert_eq!(run("C:\\x\\codex", "d1", ext, &both), "C:\\x\\codex");
        assert_eq!(
            run("codex.cmd", "d1", ext, &["d1/codex.cmd"]),
            Path::new("d1").join("codex.cmd").to_string_lossy()
        );
        assert_eq!(run("CODEX.CMD", "d1", ext, &[]), "CODEX.CMD");
        assert_eq!(run("nope", "d1", ext, &both), "nope");
        assert_eq!(
            run("codex", ";;d1;", ext, &["d1/codex.cmd"]),
            Path::new("d1").join("codex.cmd").to_string_lossy()
        );
        assert_eq!(
            run("codex", "d1", "", &["d1/codex.bat"]),
            Path::new("d1").join("codex.BAT").to_string_lossy()
        );
    }
}

#[cfg(test)]
mod guard_tests {
    use super::{guard_name, resolve_in};
    use std::path::Path;

    #[test]
    fn guard_table() {
        for p in ["a.exe", "A.EXE", "a.com", "a.cmd", "a.BAT"] {
            assert_eq!(guard_name(p, true), p);
        }
        assert_eq!(guard_name("C:\\d\\shim", true), "C:\\d\\shim.cmd");
        assert_eq!(guard_name("a.ps1", true), "a.ps1.cmd");
        for p in ["a", "a.ps1", "a.exe"] {
            assert_eq!(guard_name(p, false), p);
        }
    }

    #[test]
    fn separator_path_tries_pathext() {
        let have = |p: &Path| p.to_string_lossy().eq_ignore_ascii_case("C:\\d\\shim.cmd");
        assert!(resolve_in("C:\\d\\shim", "", ".EXE;.CMD", &have)
            .eq_ignore_ascii_case("C:\\d\\shim.cmd"));
        assert_eq!(resolve_in("C:\\d\\shim", "", ".EXE", &have), "C:\\d\\shim");
        assert_eq!(
            resolve_in("C:\\d\\shim.exe", "", ".CMD", &have),
            "C:\\d\\shim.exe"
        );
    }
}

#[cfg(test)]
mod batch_args_tests {
    use super::check_batch_args;

    fn a(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn forbidden_chars_rejected_on_batch() {
        for ch in ['"', '&', '|', '<', '>', '^', '%', '\r', '\n', '\0'] {
            let args = vec!["ok".to_string(), format!("x{ch}y")];
            let e = check_batch_args("C:\\n\\codex.cmd", &args).unwrap_err();
            assert!(e.contains("argument 2"), "{e}");
            assert!(e.contains(&format!("{ch:?}")), "{e}");
        }
    }

    #[test]
    fn extension_case_and_bat() {
        assert!(check_batch_args("X.CMD", &a(&["a&b"])).is_err());
        assert!(check_batch_args("x.bat", &a(&["a|b"])).is_err());
    }

    #[test]
    fn exe_and_plain_args_ok() {
        assert!(check_batch_args("x.exe", &a(&["a&b", "\"q\""])).is_ok());
        assert!(check_batch_args("x.cmd", &a(&["hello world", "--flag-x", "héllo 日本"])).is_ok());
        assert!(check_batch_args("x.cmd", &[]).is_ok());
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;
    use std::time::Duration;

    /// Blocks between chunks like a real pty; EOF once the sender is dropped.
    struct Chunks(mpsc::Receiver<&'static [u8]>);

    impl Read for Chunks {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let chunk = self.0.recv().unwrap_or_default();
            buf[..chunk.len()].copy_from_slice(chunk);
            Ok(chunk.len())
        }
    }

    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Fixture {
        output: mpsc::Sender<&'static [u8]>,
        sent: Arc<Mutex<Vec<u8>>>,
        emulator: Arc<Mutex<Emulator>>,
        alive: Arc<AtomicBool>,
        changes: Arc<AtomicU64>,
    }

    fn start() -> Fixture {
        let (output, rx) = mpsc::channel();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let emulator = Arc::new(Mutex::new(Emulator::new(20, 2, 10)));
        let alive = Arc::new(AtomicBool::new(true));
        let changes = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&changes);
        spawn_reader(
            Box::new(Chunks(rx)),
            Arc::new(Mutex::new(Box::new(Sink(Arc::clone(&sent))))),
            Arc::clone(&emulator),
            Arc::default(),
            Arc::clone(&alive),
            move || {
                count.fetch_add(1, Ordering::SeqCst);
            },
        );
        Fixture {
            output,
            sent,
            emulator,
            alive,
            changes,
        }
    }

    fn wait(limit_ms: u64, done: impl Fn() -> bool) -> bool {
        let end = Instant::now() + Duration::from_millis(limit_ms);
        while Instant::now() < end {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        done()
    }

    fn first_line(f: &Fixture) -> String {
        f.emulator.lock().unwrap().snapshot(true).lines[0].clone()
    }

    #[test]
    fn split_query_is_answered_once() {
        let f = start();
        f.output.send(b"\x1b[6").unwrap();
        f.output.send(b"n").unwrap();
        assert!(wait(5000, || !f.sent.lock().unwrap().is_empty()));
        f.output.send(b"x").unwrap();
        assert!(wait(5000, || f.changes.load(Ordering::SeqCst) == 3));
        assert_eq!(*f.sent.lock().unwrap(), b"\x1b[1;1R");
    }

    #[test]
    fn unfinished_update_appears_while_the_reader_is_blocked_then_stays_silent() {
        let f = start();
        f.output.send(b"\x1b[?2026hheld\x1b[6n").unwrap();
        assert!(wait(500, || first_line(&f) == "held"));
        assert!(wait(5000, || *f.sent.lock().unwrap() == b"\x1b[1;5R"));
        // One change for the chunk, one for the flush, none after that.
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(f.changes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn eof_shows_held_output_and_ends_both_threads() {
        let f = start();
        f.output.send(b"\x1b[?2026hbye").unwrap();
        drop(f.output);
        assert!(wait(5000, || !f.alive.load(Ordering::SeqCst)));
        let left = f.emulator;
        assert_eq!(left.lock().unwrap().snapshot(true).lines[0], "bye");
        assert!(wait(5000, || Arc::strong_count(&left) == 1));
    }

    #[test]
    fn emulator_stays_locked_from_the_console_resize_to_its_own() {
        let gone = Err("resize pty: gone".to_string());
        for (cols, rows, console) in [
            (20, 6, Ok(())),
            (20, 1, Ok(())),
            (40, 2, Ok(())),
            (10, 2, Ok(())),
            (20, 2, Ok(())),
            (10, 6, gone),
        ] {
            let emulator = Mutex::new(Emulator::new(20, 2, 10));
            let mut locked = false;
            let got = resize_both(&emulator, cols, rows, || {
                locked = emulator.try_lock().is_err();
                console.clone()
            });
            assert!(locked, "{cols}x{rows}: the reader could run in between");
            assert_eq!(got, console);
            let snap = emulator.lock().unwrap().snapshot(true);
            let want = if got.is_ok() { (cols, rows) } else { (20, 2) };
            assert_eq!((snap.cols, snap.rows), want, "{cols}x{rows}");
        }
    }

    #[test]
    fn dropping_the_session_ends_its_threads() {
        let session = PtySession::spawn(PtyConfig::default()).unwrap();
        let emulator = Arc::clone(&session.emulator);
        drop(session);
        assert!(wait(10_000, || Arc::strong_count(&emulator) == 1));
    }
}
