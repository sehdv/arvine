use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use arvine_mux::osc::OscEvent;
use arvine_pty::{render_ansi_spans, CellColor, PtyConfig, PtySession};
use tempfile::tempdir;

#[test]
fn pty_session_injects_env_and_captures_terminal_output() {
    let dir = tempdir().unwrap();
    let mut env = BTreeMap::new();
    env.insert("ARVINE_HOME".to_string(), "/tmp/arvine-home".to_string());
    env.insert("ARVINE_PANE".to_string(), "p7".to_string());

    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe".to_string(),
        vec![
            "/C".to_string(),
            "echo HOME=%ARVINE_HOME% PANE=%ARVINE_PANE%".to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "sh".to_string(),
        vec![
            "-c".to_string(),
            "echo HOME=$ARVINE_HOME PANE=$ARVINE_PANE".to_string(),
        ],
    );

    let session = PtySession::spawn(PtyConfig {
        program: Some(program),
        args,
        cwd: dir.path().to_path_buf(),
        cols: 120,
        rows: 30,
        env,
        ..Default::default()
    })
    .unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = String::new();
    while Instant::now() < deadline {
        let snap = session.snapshot();
        seen = snap.lines.join("\n");
        if seen.contains("HOME=/tmp/arvine-home") && seen.contains("PANE=p7") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        seen.contains("HOME=/tmp/arvine-home") && seen.contains("PANE=p7"),
        "expected injected env in PTY output, got:\n{seen}"
    );
}

#[test]
fn pty_session_surfaces_osc_notifications_and_validates_resize() {
    let dir = tempdir().unwrap();
    #[cfg(windows)]
    let (program, args) = (
        "node".to_string(),
        vec![
            "-e".to_string(),
            "process.stdout.write('\\x1b]9;Agent ready\\x07'); setTimeout(() => {}, 300);"
                .to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "sh".to_string(),
        vec![
            "-c".to_string(),
            "printf '\\033]9;Agent ready\\007'; sleep 0.3".to_string(),
        ],
    );

    let session = PtySession::spawn(PtyConfig {
        program: Some(program),
        args,
        cwd: dir.path().to_path_buf(),
        cols: 80,
        rows: 24,
        env: BTreeMap::new(),
        ..Default::default()
    })
    .unwrap();

    // Zero dimensions must be rejected cleanly.
    assert!(session.resize(0, 24).is_err());
    assert!(session.resize(80, 0).is_err());
    session.resize(100, 32).unwrap();
    let resized = session.snapshot();
    assert_eq!(resized.cols, 100);
    assert_eq!(resized.rows, 32);

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut found = false;
    while Instant::now() < deadline {
        for ev in session.drain_events() {
            if matches!(
                ev,
                OscEvent::Notification { ref body, .. } if body == "Agent ready"
            ) {
                found = true;
                break;
            }
        }
        if found {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(found, "expected OSC 9 notification event from PTY child");
}

#[test]
fn ansi_span_extractor_coalesces_runs_and_decodes_16_256_and_truecolor() {
    // Bold truecolor RGB + 256-color + plain text in one row.
    let raw = b"\x1b[1;38;2;255;128;64mHELLO\x1b[0m \x1b[38;5;46mOK\x1b[0m";
    let lines = render_ansi_spans(raw, 40, 4);
    assert_eq!(lines.len(), 4);
    let row0 = &lines[0];
    // Expect coalesced runs: "HELLO" (bold RGB(255,128,64)), " " (default), "OK" (256-color green).
    assert!(row0.len() >= 3, "got spans: {row0:?}");
    assert_eq!(row0[0].text, "HELLO");
    assert!(row0[0].bold);
    assert_eq!(row0[0].fg, CellColor::Rgb(255, 128, 64));
    assert_eq!(row0[1].text, " ");
    assert_eq!(row0[1].fg, CellColor::Default);
    assert_eq!(row0[2].text, "OK");
    assert_eq!(row0[2].fg, CellColor::Rgb(0, 255, 0));
}

#[test]
fn pty_session_tracks_dirty_generation_and_bounded_scrollback() {
    let dir = tempdir().unwrap();
    #[cfg(windows)]
    let (program, args) = (
        "node".to_string(),
        vec![
            "-e".to_string(),
            "for (let i = 0; i < 60; i++) console.log('LINE_' + i); setTimeout(() => {}, 400);"
                .to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "sh".to_string(),
        vec![
            "-c".to_string(),
            "for i in $(seq 0 59); do echo LINE_$i; done; sleep 0.4".to_string(),
        ],
    );

    let session = PtySession::spawn(PtyConfig {
        program: Some(program),
        args,
        cwd: dir.path().to_path_buf(),
        cols: 80,
        rows: 10,
        env: BTreeMap::new(),
        ..Default::default()
    })
    .unwrap();

    let gen0 = session.generation();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if session.snapshot().lines.join("\n").contains("LINE_59") {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let gen1 = session.generation();
    assert!(gen1 > gen0, "generation must advance when PTY emits output");

    let offset = session.scroll_up(15);
    assert!(offset > 0, "scroll_up must move into scrollback buffer");
    assert_eq!(session.snapshot().scrollback_offset, offset);
    assert!(session.generation() > gen1);

    let after_down = session.scroll_down(5);
    assert!(after_down < offset);

    session.scroll_to_bottom();
    assert_eq!(session.scrollback_offset(), 0);
}

#[tokio::test]
async fn pty_output_wakes_signal_and_idle_pty_stays_silent() {
    use arvine_mux::wake::Wake;
    let wake = Wake::new();
    let dir = tempdir().unwrap();
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe".to_string(),
        vec!["/C".to_string(), "echo hi".to_string()],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "sh".to_string(),
        vec!["-c".to_string(), "echo hi".to_string()],
    );
    let _session = PtySession::spawn(PtyConfig {
        program: Some(program),
        args,
        cwd: dir.path().to_path_buf(),
        wake: Some(wake.clone()),
        ..Default::default()
    })
    .unwrap();
    let first = tokio::time::timeout(Duration::from_secs(10), wake.notified()).await;
    assert!(first.is_ok(), "pty output must fire the wake signal");
    // Drain trailing wakes from exit, then it must go quiet.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let _ = tokio::time::timeout(Duration::from_millis(50), wake.notified()).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(300), wake.notified())
            .await
            .is_err()
    );
}

#[test]
fn pty_session_tracks_bracketed_paste_mode_toggles() {
    let dir = tempdir().unwrap();
    #[cfg(windows)]
    let (program, args) = (
        "node".to_string(),
        vec![
            "-e".to_string(),
            "process.stdout.write('\\x1b[?2004h'); setTimeout(() => process.stdout.write('\\x1b[?2004l'), 1500); setTimeout(() => {}, 4000);"
                .to_string(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "sh".to_string(),
        vec![
            "-c".to_string(),
            "printf '\\033[?2004h'; sleep 1.5; printf '\\033[?2004l'; sleep 4".to_string(),
        ],
    );

    let session = PtySession::spawn(PtyConfig {
        program: Some(program),
        args,
        cwd: dir.path().to_path_buf(),
        cols: 80,
        rows: 24,
        env: BTreeMap::new(),
        ..Default::default()
    })
    .unwrap();

    let wait_for = |want: bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if session.bracketed_paste() == want {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    };
    assert!(wait_for(true), "expected bracketed paste to turn on");
    assert!(wait_for(false), "expected bracketed paste to turn off");
}

#[cfg(windows)]
fn sh(script: &str) -> (String, Vec<String>) {
    (
        "cmd.exe".to_string(),
        vec!["/C".to_string(), script.to_string()],
    )
}
#[cfg(not(windows))]
fn sh(script: &str) -> (String, Vec<String>) {
    ("sh".to_string(), vec!["-c".to_string(), script.to_string()])
}

fn spawn_sh(script: &str, rows: u16) -> PtySession {
    let (program, args) = sh(script);
    PtySession::spawn(PtyConfig {
        program: Some(program),
        args,
        cwd: tempdir().unwrap().keep(),
        cols: 80,
        rows,
        scrollback_lines: 1000,
        ..Default::default()
    })
    .unwrap()
}

fn wait_for(session: &PtySession, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if session.tail(2000).iter().any(|l| l.contains(needle)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("never saw {needle}");
}

#[test]
fn pty_exit_code_reports_status_after_exit_only() {
    #[cfg(windows)]
    let running = spawn_sh("ping -n 6 127.0.0.1 >nul", 10);
    #[cfg(not(windows))]
    let running = spawn_sh("sleep 5", 10);
    assert_eq!(running.exit_code(), None);
    drop(running);

    let done = spawn_sh("exit 2", 10);
    let deadline = Instant::now() + Duration::from_secs(5);
    while done.exit_code().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(done.exit_code(), Some(2));
    assert_eq!(done.exit_code(), Some(2));
}

#[cfg(windows)]
const COUNT_100: &str = "for /L %i in (1,1,100) do @echo line%i";
#[cfg(not(windows))]
const COUNT_100: &str = "i=1; while [ $i -le 100 ]; do echo line$i; i=$((i+1)); done";

#[test]
fn pty_tail_returns_last_lines_in_order() {
    let s = spawn_sh(COUNT_100, 10);
    wait_for(&s, "line100");
    let last: Vec<String> = (96..=100).map(|n| format!("line{n}")).collect();
    assert_eq!(s.tail(5), last);
    assert!(s.tail(0).is_empty());
    let all = s.tail(500);
    assert!(all.len() <= 102, "got {}", all.len());
    assert!(all.iter().any(|l| l == "line1"));
}

#[test]
fn pty_tail_keeps_scroll_offset_and_generation() {
    let s = spawn_sh(COUNT_100, 10);
    wait_for(&s, "line100");
    assert_eq!(s.scroll_up(3), 3);
    let generation = s.generation();
    let t = s.tail(5);
    assert_eq!(t.last().map(String::as_str), Some("line100"));
    assert_eq!(s.scrollback_offset(), 3);
    assert_eq!(s.generation(), generation);
}

#[test]
fn pty_session_reports_a_hidden_cursor_after_resize() {
    #[cfg(windows)]
    let (program, script) = (
        "node",
        [
            "-e",
            "process.stdout.write('\\x1b[?25lhidden'); setTimeout(() => {}, 4000);",
        ],
    );
    #[cfg(not(windows))]
    let (program, script) = ("sh", ["-c", "printf '\\033[?25lhidden'; sleep 4"]);
    let s = PtySession::spawn(PtyConfig {
        program: Some(program.to_string()),
        args: script.map(String::from).to_vec(),
        ..Default::default()
    })
    .unwrap();
    wait_for(&s, "hidden");
    s.resize(60, 20).unwrap();
    assert!(!s.snapshot().cursor_visible);
}
