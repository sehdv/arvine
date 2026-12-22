use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use arvine_mux::osc::{OscEvent, OscParser};
use arvine_mux::wake::Wake;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CellStyle {
    fg: CellColor,
    bg: CellColor,
    bold: bool,
    italic: bool,
    underline: bool,
    dim: bool,
    inverse: bool,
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
    pub scrollback_offset: usize,
    pub alive: bool,
}

pub struct PtySession {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    parser: Arc<Mutex<vt100::Parser>>,
    events: Arc<Mutex<Vec<OscEvent>>>,
    alive: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    max_scrollback: usize,
    exit: Mutex<Option<i32>>,
}

impl PtySession {
    pub fn spawn(config: PtyConfig) -> Result<Self, String> {
        let nz_rows =
            NonZeroU16::new(config.rows).ok_or_else(|| "pty rows must be >= 1".to_string())?;
        let nz_cols =
            NonZeroU16::new(config.cols).ok_or_else(|| "pty cols must be >= 1".to_string())?;
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: config.rows,
                cols: config.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("open pty: {e}"))?;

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
        let mut cmd = CommandBuilder::new(&program);
        for arg in &config.args {
            cmd.arg(arg);
        }
        cmd.cwd(&config.cwd);
        for (k, v) in &config.env {
            cmd.env(k, v);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("spawn pty command '{program}': {e}"))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("clone pty reader: {e}"))?;
        let writer = Arc::new(Mutex::new(
            pair.master
                .take_writer()
                .map_err(|e| format!("take pty writer: {e}"))?,
        ));

        let max_scrollback = config.scrollback_lines;
        let parser = Arc::new(Mutex::new(vt100::Parser::new(
            nz_rows,
            nz_cols,
            max_scrollback,
        )));
        let events = Arc::new(Mutex::new(Vec::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let generation = Arc::new(AtomicU64::new(1));

        let parser_bg = Arc::clone(&parser);
        let events_bg = Arc::clone(&events);
        let alive_bg = Arc::clone(&alive);
        let writer_bg = Arc::clone(&writer);
        let gen_bg = Arc::clone(&generation);
        let wake_bg = config.wake.clone();
        let ping = move || {
            if let Some(w) = &wake_bg {
                w.notify();
            }
        };

        std::thread::spawn(move || {
            let mut osc = OscParser::new();
            let mut buf = vec![0u8; 65536];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        alive_bg.store(false, Ordering::SeqCst);
                        gen_bg.fetch_add(1, Ordering::Release);
                        ping();
                        break;
                    }
                    Ok(n) => {
                        let chunk = &buf[..n];
                        let parsed = osc.feed(chunk);
                        if !parsed.is_empty() {
                            let mut q = events_bg.lock().unwrap_or_else(|e| e.into_inner());
                            q.extend(parsed);
                        }
                        let (row, col) = {
                            let mut vt = parser_bg.lock().unwrap_or_else(|e| e.into_inner());
                            vt.process(chunk);
                            vt.screen().cursor_position()
                        };
                        gen_bg.fetch_add(1, Ordering::Release);
                        ping();
                        // Answer CSI 6 n (Device Status Report) so Windows ConPTY & shells don't stall.
                        if chunk.windows(4).any(|w| w == b"\x1b[6n") {
                            let reply = format!("\x1b[{};{}R", row + 1, col + 1);
                            let mut w = writer_bg.lock().unwrap_or_else(|e| e.into_inner());
                            let _ = w.write_all(reply.as_bytes());
                            let _ = w.flush();
                        }
                    }
                }
            }
        });

        Ok(Self {
            master: Mutex::new(pair.master),
            writer,
            child: Mutex::new(child),
            parser,
            events,
            alive,
            generation,
            max_scrollback,
            exit: Mutex::new(None),
        })
    }

    /// Monotonic dirty counter incremented whenever PTY output, resize, scrollback,
    /// or liveness changes. Allows UI loops to skip repaints with ~0% idle CPU.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn write_input(&self, bytes: &[u8]) -> Result<(), String> {
        let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        w.write_all(bytes).map_err(|e| format!("write pty: {e}"))?;
        w.flush().map_err(|e| format!("flush pty: {e}"))?;
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let nz_rows = NonZeroU16::new(rows).ok_or_else(|| "pty rows must be >= 1".to_string())?;
        let nz_cols = NonZeroU16::new(cols).ok_or_else(|| "pty cols must be >= 1".to_string())?;
        let master = self.master.lock().unwrap_or_else(|e| e.into_inner());
        master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("resize pty: {e}"))?;
        let mut vt = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        vt.screen_mut().set_size(nz_rows, nz_cols);
        self.generation.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub fn scroll_up(&self, lines: usize) -> usize {
        let mut vt = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        let next = vt
            .screen()
            .scrollback()
            .saturating_add(lines)
            .min(self.max_scrollback);
        vt.screen_mut().set_scrollback(next);
        let actual = vt.screen().scrollback();
        self.generation.fetch_add(1, Ordering::Release);
        actual
    }

    pub fn scroll_down(&self, lines: usize) -> usize {
        let mut vt = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        let next = vt.screen().scrollback().saturating_sub(lines);
        vt.screen_mut().set_scrollback(next);
        let actual = vt.screen().scrollback();
        self.generation.fetch_add(1, Ordering::Release);
        actual
    }

    pub fn scroll_to_bottom(&self) {
        let mut vt = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        if vt.screen().scrollback() != 0 {
            vt.screen_mut().set_scrollback(0);
            self.generation.fetch_add(1, Ordering::Release);
        }
    }

    /// True while a full-screen app (alternate screen) is running.
    pub fn in_alternate_screen(&self) -> bool {
        let vt = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        vt.screen().alternate_screen()
    }

    /// True while the app has enabled bracketed paste mode (DECSET 2004).
    pub fn bracketed_paste(&self) -> bool {
        let vt = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        vt.screen().bracketed_paste()
    }

    pub fn scrollback_offset(&self) -> usize {
        let vt = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        vt.screen().scrollback()
    }

    pub fn snapshot(&self) -> ScreenSnapshot {
        let vt = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        let screen = vt.screen();
        let (nz_rows, nz_cols) = screen.size();
        let rows = nz_rows.get();
        let cols = nz_cols.get();
        let (cursor_row, cursor_col) = screen.cursor_position();
        let lines: Vec<String> = screen.rows(0, cols).collect();
        let styled_lines = extract_styled_lines(screen);
        let scrollback_offset = screen.scrollback();
        let wrapped = (0..rows).map(|r| screen.row_wrapped(r)).collect();
        ScreenSnapshot {
            wrapped,
            cols,
            rows,
            lines,
            styled_lines,
            cursor_row,
            cursor_col,
            scrollback_offset,
            alive: self.alive.load(Ordering::SeqCst),
        }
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

    /// Last `max_lines` lines of history plus screen, oldest first, trailing blanks
    /// dropped. Restores the scroll offset and does not bump `generation`.
    pub fn tail(&self, max_lines: usize) -> Vec<String> {
        if max_lines == 0 {
            return Vec::new();
        }
        let mut vt = self.parser.lock().unwrap_or_else(|e| e.into_inner());
        let orig = vt.screen().scrollback();
        let (nz_rows, nz_cols) = vt.screen().size();
        let (rows, cols) = (nz_rows.get() as usize, nz_cols.get());
        let mut out: Vec<String> = Vec::new();
        if !vt.screen().alternate_screen() {
            vt.screen_mut().set_scrollback(usize::MAX);
            let mut off = vt.screen().scrollback();
            while off > 0 {
                vt.screen_mut().set_scrollback(off);
                // At offset `off` only the first `off` visible rows are history.
                out.extend(vt.screen().rows(0, cols).take(off.min(rows)));
                off = off.saturating_sub(rows);
            }
            vt.screen_mut().set_scrollback(0);
        }
        let live_off = if vt.screen().alternate_screen() {
            orig
        } else {
            0
        };
        vt.screen_mut().set_scrollback(live_off);
        out.extend(vt.screen().rows(0, cols));
        vt.screen_mut().set_scrollback(orig);
        while out.last().is_some_and(|l| l.trim().is_empty()) {
            out.pop();
        }
        let skip = out.len().saturating_sub(max_lines);
        out.split_off(skip)
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.kill();
    }
}

/// Pure helper for deterministic ANSI-to-styled-span tests.
pub fn render_ansi_spans(bytes: &[u8], cols: u16, rows: u16) -> Vec<Vec<StyledSpan>> {
    let nz_rows = NonZeroU16::new(rows.max(1)).unwrap_or(NonZeroU16::MIN);
    let nz_cols = NonZeroU16::new(cols.max(1)).unwrap_or(NonZeroU16::MIN);
    let mut parser = vt100::Parser::new(nz_rows, nz_cols, 0);
    parser.process(bytes);
    extract_styled_lines(parser.screen())
}

fn extract_styled_lines(screen: &vt100::Screen) -> Vec<Vec<StyledSpan>> {
    let (nz_rows, nz_cols) = screen.size();
    let rows = nz_rows.get();
    let cols = nz_cols.get();
    let mut out = Vec::with_capacity(usize::from(rows));

    for row in 0..rows {
        let mut spans: Vec<StyledSpan> = Vec::new();
        let mut cur_style: Option<CellStyle> = None;
        let mut cur_text = String::new();

        // Find last non-default cell so we don't emit trailing empty default spaces.
        let mut last_col: Option<u16> = None;
        for col in (0..cols).rev() {
            if let Some(cell) = screen.cell(row, col) {
                let has_content = cell.has_contents()
                    || cell.bgcolor() != vt100::Color::Default
                    || cell.inverse();
                if has_content {
                    last_col = Some(col);
                    break;
                }
            }
        }

        if let Some(end_col) = last_col {
            for col in 0..=end_col {
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let style = CellStyle {
                    fg: vt_color_to_cell(cell.fgcolor()),
                    bg: vt_color_to_cell(cell.bgcolor()),
                    bold: cell.bold(),
                    italic: cell.italic(),
                    underline: cell.underline(),
                    dim: cell.dim(),
                    inverse: cell.inverse(),
                };
                let glyph = if cell.has_contents() {
                    cell.contents()
                } else {
                    " "
                };

                if cur_style == Some(style) {
                    cur_text.push_str(glyph);
                } else {
                    if let Some(prev) = cur_style.take() {
                        if !cur_text.is_empty() {
                            spans.push(StyledSpan {
                                text: std::mem::take(&mut cur_text),
                                fg: prev.fg,
                                bg: prev.bg,
                                bold: prev.bold,
                                italic: prev.italic,
                                underline: prev.underline,
                                dim: prev.dim,
                                inverse: prev.inverse,
                            });
                        }
                    }
                    cur_style = Some(style);
                    cur_text.push_str(glyph);
                }
            }
            if let Some(prev) = cur_style {
                if !cur_text.is_empty() {
                    spans.push(StyledSpan {
                        text: cur_text,
                        fg: prev.fg,
                        bg: prev.bg,
                        bold: prev.bold,
                        italic: prev.italic,
                        underline: prev.underline,
                        dim: prev.dim,
                        inverse: prev.inverse,
                    });
                }
            }
        }
        out.push(spans);
    }
    out
}

fn vt_color_to_cell(color: vt100::Color) -> CellColor {
    match color {
        vt100::Color::Default => CellColor::Default,
        vt100::Color::Rgb(r, g, b) => CellColor::Rgb(r, g, b),
        vt100::Color::Idx(idx @ 0..16) => CellColor::Ansi(idx),
        vt100::Color::Idx(idx) => {
            let (r, g, b) = xterm256_to_rgb(idx);
            CellColor::Rgb(r, g, b)
        }
    }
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
