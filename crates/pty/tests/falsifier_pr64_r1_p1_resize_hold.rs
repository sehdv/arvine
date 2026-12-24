#![allow(warnings, clippy::all)]
//! Regression tests: the reader must not run between the console's resize and the emulator's.
//! A stand-in conpty.dll, which portable-pty prefers over the system's own, forwards every call to
//! the system console and pauses after each resize, so that the gap between the two resizes is
//! wide open on every run instead of once in many.
#![cfg(windows)]

use arvine_pty::{PtyConfig, PtySession};
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

const STAND_IN: &str = r#"
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

type Handle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Coord {
    x: i16,
    y: i16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleA(name: *const u8) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
}

static PAUSE_MS: AtomicU32 = AtomicU32::new(0);
static RESIZED: AtomicU32 = AtomicU32::new(0);

unsafe fn real<T: Copy>(name: &[u8]) -> T {
    let f = GetProcAddress(GetModuleHandleA(b"kernel32.dll\0".as_ptr()), name.as_ptr());
    assert!(!f.is_null());
    std::mem::transmute_copy(&f)
}

#[no_mangle]
pub unsafe extern "system" fn CreatePseudoConsole(
    size: Coord,
    input: Handle,
    output: Handle,
    flags: u32,
    hpc: *mut Handle,
) -> i32 {
    let f: unsafe extern "system" fn(Coord, Handle, Handle, u32, *mut Handle) -> i32 =
        real(b"CreatePseudoConsole\0");
    f(size, input, output, flags, hpc)
}

#[no_mangle]
pub unsafe extern "system" fn ResizePseudoConsole(hpc: Handle, size: Coord) -> i32 {
    let f: unsafe extern "system" fn(Handle, Coord) -> i32 = real(b"ResizePseudoConsole\0");
    let result = f(hpc, size);
    if result == 0 {
        RESIZED.fetch_add(1, Ordering::SeqCst);
        let ms = PAUSE_MS.load(Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(ms.into()));
    }
    result
}

#[no_mangle]
pub unsafe extern "system" fn ClosePseudoConsole(hpc: Handle) {
    let f: unsafe extern "system" fn(Handle) = real(b"ClosePseudoConsole\0");
    f(hpc)
}

#[no_mangle]
pub extern "system" fn falsifier_pause(ms: u32) {
    PAUSE_MS.store(ms, Ordering::SeqCst)
}

#[no_mangle]
pub extern "system" fn falsifier_resized() -> u32 {
    RESIZED.load(Ordering::SeqCst)
}
"#;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

struct StandIn {
    pause: unsafe extern "system" fn(u32),
    resized: unsafe extern "system" fn() -> u32,
}

impl StandIn {
    fn pause(&self, ms: u32) {
        unsafe { (self.pause)(ms) }
    }

    /// Resizes the system console has accepted so far.
    fn resized(&self) -> u32 {
        unsafe { (self.resized)() }
    }
}

/// Builds and loads the stand-in, before this process opens its first console. One test at a time:
/// the pause and the count are shared.
fn stand_in() -> (MutexGuard<'static, ()>, &'static StandIn) {
    static ONE: Mutex<()> = Mutex::new(());
    static LOADED: OnceLock<StandIn> = OnceLock::new();
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let loaded = LOADED.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("slow-console-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (source, dll) = (dir.join("slow.rs"), dir.join("conpty.dll"));
        std::fs::write(&source, STAND_IN).unwrap();
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let status = std::process::Command::new(rustc)
            .args(["--edition", "2021", "--crate-type", "cdylib"])
            .args(["--crate-name", "conpty", "-o"])
            .arg(&dll)
            .arg(&source)
            .status()
            .expect("run rustc");
        assert!(status.success(), "the stand-in console did not build");
        let wide: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        assert!(!module.is_null(), "could not load {dll:?}");
        let find = |name: &[u8]| {
            let f = unsafe { GetProcAddress(module, name.as_ptr()) };
            assert!(!f.is_null());
            f
        };
        unsafe {
            StandIn {
                pause: std::mem::transmute::<*const c_void, unsafe extern "system" fn(u32)>(find(
                    b"falsifier_pause\0",
                )),
                resized: std::mem::transmute::<*const c_void, unsafe extern "system" fn() -> u32>(
                    find(b"falsifier_resized\0"),
                ),
            }
        }
    });
    (one, loaded)
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for(session: &PtySession, needle: &str) {
    wait_until(needle, || {
        session.tail(usize::MAX).concat().contains(needle)
    });
}

fn node(js: String, cols: u16, rows: u16, scrollback_lines: usize) -> PtySession {
    PtySession::spawn(PtyConfig {
        program: Some("node".to_string()),
        args: vec!["-e".to_string(), js],
        cols,
        rows,
        scrollback_lines,
        ..Default::default()
    })
    .unwrap()
}

/// Says "ready", then only answers input with "again".
fn quiet(cols: u16, rows: u16) -> PtySession {
    let js = "process.stdin.setRawMode(true);\
              process.stdin.on('data',()=>process.stdout.write('again'));\
              process.stdout.write('ready');setTimeout(()=>process.exit(),120000)";
    let session = node(js.to_string(), cols, rows, 1000);
    wait_for(&session, "ready");
    session
}

/// Every size change, as seen by a second thread that reads as soon as the console has the new
/// size: it may only ever see the new size.
#[test]
fn keeps_the_old_size_out_of_sight_once_the_console_has_the_new_one() {
    let (_one, console) = stand_in();
    console.pause(150);
    let session = Arc::new(quiet(80, 24));
    let sizes = [
        (80, 10),
        (80, 24),
        (40, 24),
        (120, 24),
        (40, 6),
        (132, 50),
        (10, 3),
        (80, 24),
        (80, 23),
        (79, 23),
        (79, 23),
        (80, 24),
    ];
    let mut checked = 0;
    for (cols, rows) in sizes {
        let before = console.resized();
        let other = Arc::clone(&session);
        let resize = std::thread::spawn(move || other.resize(cols, rows));
        wait_until("the stand-in console to be resized", || {
            console.resized() > before
        });
        let seen = session.snapshot();
        assert_eq!(
            (seen.cols, seen.rows, seen.lines.len()),
            (cols, rows, usize::from(rows)),
            "read between the two resizes to {cols}x{rows}"
        );
        assert_eq!(resize.join().unwrap(), Ok(()), "{cols}x{rows}");
        checked += 1;
    }
    assert_eq!(checked, 12);
}

const BATCH: usize = 25;

fn line(i: usize) -> String {
    format!("<{i:03}{}{i:03}>", "x".repeat(50))
}

/// Prints a batch of lines at the first size and after each resize; returns the lines that are not
/// in the history exactly once.
fn broken_lines(console: &StandIn, sizes: &[(u16, u16)]) -> Vec<usize> {
    let js = format!(
        "let k=0;const n=()=>String(k).padStart(3,'0');\
         const p=()=>{{for(let i=0;i<{BATCH};i++){{\
         console.log('<'+n()+'x'.repeat(50)+n()+'>');k++}}process.stdout.write('E'+k+'E')}};\
         process.stdin.setRawMode(true);\
         process.stdin.on('data',()=>{{process.stdout.write('\\r\\n');p()}});p();\
         setTimeout(()=>process.exit(),120000)"
    );
    let session = node(js, sizes[0].0, sizes[0].1, 4000);
    wait_for(&session, &format!("E{BATCH}E"));
    for (i, (cols, rows)) in sizes.iter().enumerate().skip(1) {
        let before = console.resized();
        session.resize(*cols, *rows).unwrap();
        assert_eq!(
            console.resized(),
            before + 1,
            "the stand-in was not the console"
        );
        session.write_input(b"g").unwrap();
        wait_for(&session, &format!("E{}E", BATCH * (i + 1)));
    }
    let all = session.tail(usize::MAX).concat();
    (0..BATCH * sizes.len())
        .filter(|i| all.matches(&line(*i)).count() != 1)
        .collect()
}

/// The repaint the console sends for a new size arrives while the resize is still under way.
#[test]
fn keeps_every_line_when_the_console_is_slow_to_resize() {
    let (_one, console) = stand_in();
    console.pause(300);
    let cases: [&[(u16, u16)]; 9] = [
        &[(80, 10), (40, 10)],
        &[(80, 10), (40, 10), (80, 10)],
        &[(80, 10), (80, 20)],
        &[(40, 10), (80, 20)],
        &[(80, 12), (80, 6)],
        &[(80, 12), (80, 6), (80, 12)],
        &[(100, 30), (60, 8)],
        &[(60, 8), (100, 30), (60, 8)],
        &[(80, 12), (80, 11), (80, 10)],
    ];
    let failed: Vec<_> = cases
        .iter()
        .map(|sizes| (sizes, broken_lines(console, sizes)))
        .filter(|(_, broken)| !broken.is_empty())
        .collect();
    assert!(failed.is_empty(), "lost or doubled lines: {failed:?}");
}

/// A console size holds signed 16-bit numbers, so the system refuses anything above 32767.
#[test]
fn keeps_the_emulator_size_when_the_console_refuses() {
    let (_one, console) = stand_in();
    console.pause(0);
    let session = quiet(80, 24);
    // Let the console's start-up output end, so that a change after this is the resize's.
    let mut last = (session.generation(), Instant::now());
    let end = Instant::now() + Duration::from_secs(30);
    while last.1.elapsed() < Duration::from_secs(1) {
        assert!(Instant::now() < end, "output never settled");
        std::thread::sleep(Duration::from_millis(20));
        if session.generation() != last.0 {
            last = (session.generation(), Instant::now());
        }
    }
    let (history, lines) = (session.tail(usize::MAX), session.snapshot().lines);
    let refused = [
        (32768, 24),
        (40000, 10),
        (65535, 24),
        (80, 32768),
        (80, 65535),
        (32768, 32768),
        (65535, 65535),
    ];
    for (cols, rows) in refused {
        let generation = session.generation();
        let error = session.resize(cols, rows).unwrap_err();
        assert!(error.starts_with("resize pty: "), "{cols}x{rows}: {error}");
        let now = session.snapshot();
        assert_eq!((now.cols, now.rows), (80, 24), "{cols}x{rows}");
        assert_eq!(now.lines, lines, "{cols}x{rows}");
        assert_eq!(session.tail(usize::MAX), history, "{cols}x{rows}");
        assert_eq!(session.generation(), generation, "{cols}x{rows}");
    }
    for (cols, rows, what) in [(0, 24, "cols"), (80, 0, "rows"), (0, 0, "rows")] {
        let want = Err(format!("pty {what} must be >= 1"));
        assert_eq!(session.resize(cols, rows), want, "{cols}x{rows}");
        let now = session.snapshot();
        assert_eq!((now.cols, now.rows), (80, 24), "{cols}x{rows}");
    }
    // The session is not stuck: the next resize and the next output arrive.
    assert_eq!(session.resize(100, 30), Ok(()));
    let now = session.snapshot();
    assert_eq!((now.cols, now.rows), (100, 30));
    session.write_input(b"g").unwrap();
    wait_for(&session, "again");
}

#[test]
fn keeps_input_going_to_the_program_while_the_console_resizes() {
    let (_one, console) = stand_in();
    console.pause(4000);
    let session = Arc::new(quiet(80, 24));
    let before = console.resized();
    let other = Arc::clone(&session);
    let resize = std::thread::spawn(move || other.resize(60, 20));
    wait_until("the stand-in console to be resized", || {
        console.resized() > before
    });
    let start = Instant::now();
    session.write_input(b"g").unwrap();
    let took = start.elapsed();
    assert!(took < Duration::from_secs(2), "input waited {took:?}");
    assert_eq!(resize.join().unwrap(), Ok(()));
    wait_for(&session, "again");
}

/// Fewer resizes than the console's signal pipe holds, so none may block, whatever the reader does.
#[test]
fn keeps_resizes_returning_while_output_floods() {
    let (_one, console) = stand_in();
    console.pause(0);
    let js = "let k=0;const p=()=>{let s='';for(let i=0;i<50;i++)s+='flood '+(k++)+' '+'y'.repeat(60)+'\\r\\n';\
              process.stdout.write(s,()=>setImmediate(p))};p();setTimeout(()=>process.exit(),120000)";
    let session = Arc::new(node(js.to_string(), 80, 24, 500));
    wait_until("a long history of flood", || {
        let kept = session.tail(usize::MAX);
        kept.len() >= 200 && kept.concat().contains("flood ")
    });
    let (done, finished) = mpsc::channel();
    let other = Arc::clone(&session);
    let before = console.resized();
    std::thread::spawn(move || {
        for i in 0..300u16 {
            other.resize(40 + i % 60, 8 + i % 20).unwrap();
        }
        done.send(()).unwrap();
    });
    finished
        .recv_timeout(Duration::from_secs(120))
        .expect("a resize never returned");
    assert_eq!(console.resized() - before, 300);
    let generation = session.generation();
    wait_until("output after the resizes", || {
        session.generation() > generation
    });
    let now = session.snapshot();
    assert_eq!((now.cols, now.rows), (40 + 299 % 60, 8 + 299 % 20));
    assert!(now.alive);
}
