//! Ctrl+C reaches a pane's programs even when this process itself ignores it. A file of its
//! own: the flag belongs to the process, and it must be set before the first spawn.
#![cfg(windows)]

use std::time::{Duration, Instant};

use arvine_pty::busy::Running;
use arvine_pty::{PtyConfig, PtySession};
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

fn wait(secs: u64, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    done()
}

fn shows(s: &PtySession, text: &str) -> bool {
    s.snapshot().lines.iter().any(|l| l.contains(text))
}

#[test]
fn ctrl_c_ends_a_command_though_the_starter_ignores_it() {
    // SAFETY: no handler pointer is passed; only this process's ignore flag changes.
    let set = unsafe { SetConsoleCtrlHandler(None, 1) };
    assert_ne!(set, 0, "could not start ignoring ctrl-c");
    // A second pane too: the first spawn must leave the flag cleared for every later child.
    for pane in 0..2 {
        let s = PtySession::spawn(PtyConfig::default()).unwrap();
        let busy = || s.runs_command(&Running::now());
        assert!(wait(5, || !busy()), "pane {pane}: new shell stays busy");

        s.write_input(b"ping -n 30 127.0.0.1\r").unwrap();
        // A reply proves that ping is past its start and would take the signal.
        assert!(
            wait(10, || shows(&s, "TTL=") && busy()),
            "pane {pane}: ping not running"
        );
        s.write_input(b"\x03").unwrap();
        assert!(wait(10, || !busy()), "pane {pane}: still busy after ctrl-c");

        // The shell itself lives on. The caret keeps the typed line from matching.
        s.write_input(b"echo a^live\r").unwrap();
        assert!(
            wait(5, || shows(&s, "alive")),
            "pane {pane}: shell gone after ctrl-c"
        );
        assert!(s.exit_code().is_none(), "pane {pane}: shell exited");
    }
}
