//! A paste of several lines, from the pane's own mode to the lines a real program reads.
#![allow(warnings, clippy::all)]

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use arvine::paste::paste_bytes;
use arvine_pty::{PtyConfig, PtySession};

fn spawn(program: &str, args: &[&str]) -> PtySession {
    PtySession::spawn(PtyConfig {
        program: Some(program.to_string()),
        args: args.iter().map(|a| a.to_string()).collect(),
        cwd: std::env::temp_dir(),
        cols: 100,
        rows: 40,
        env: BTreeMap::from([("ZV".to_string(), "value".to_string())]),
        ..Default::default()
    })
    .expect("the program starts")
}

/// A shell that asks for no bracketed paste. Only a line that ran prints `got-value-`.
fn line_shell() -> PtySession {
    #[cfg(windows)]
    let session = spawn("cmd.exe", &["/D", "/K", "echo ready-%ZV%"]);
    #[cfg(not(windows))]
    let session = spawn(
        "sh",
        &[
            "-c",
            "echo ready-$ZV; while IFS= read -r line; do eval \"$line\"; done",
        ],
    );
    wait(&session, "the shell is ready", |s| {
        screen(s).contains("ready-value")
    });
    session
}

/// A program that turns bracketed paste on and stays.
fn bracketed_program() -> PtySession {
    #[cfg(windows)]
    let session = spawn(
        "node",
        &[
            "-e",
            "process.stdout.write('\\x1b[?2004h'); setTimeout(() => {}, 60000);",
        ],
    );
    #[cfg(not(windows))]
    let session = spawn("sh", &["-c", "printf '\\033[?2004h'; sleep 60"]);
    wait(&session, "bracketed paste is on", |s| s.bracketed_paste());
    session
}

fn screen(session: &PtySession) -> String {
    session.snapshot().lines.join("\n")
}

fn wait(session: &PtySession, what: &str, done: impl Fn(&PtySession) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(session) {
        assert!(
            Instant::now() < deadline,
            "never saw: {what}\n{}",
            screen(session)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn command(name: &str) -> String {
    if cfg!(windows) {
        format!("echo got-%ZV%-{name}.")
    } else {
        format!("echo got-$ZV-{name}.")
    }
}

/// The lines the shell ran, in order.
fn ran(session: &PtySession) -> Vec<String> {
    screen(session)
        .lines()
        .filter_map(|l| l.trim_end().strip_prefix("got-value-").map(str::to_string))
        .collect()
}

#[test]
fn keeps_each_pasted_line_one_line_in_a_real_shell() {
    let styles = [
        ("lf", ["\n", "\n", "\n", "\n"]),
        ("crlf", ["\r\n", "\r\n", "\r\n", "\r\n"]),
        ("cr", ["\r", "\r", "\r", "\r"]),
        ("mixed", ["\r\n", "\n", "\r", "\r\n"]),
        ("blank", ["\n\n", "\r\n\r\n", "\r\r", "\n"]),
    ];
    let mut cases = 0;
    for (style, breaks) in styles {
        let session = line_shell();
        assert!(!session.bracketed_paste(), "{style}");
        let mut text = String::new();
        let mut want = Vec::new();
        for (i, br) in breaks.iter().enumerate() {
            text.push_str(&command(&format!("{style}{i}")));
            text.push_str(br);
            want.push(format!("{style}{i}."));
        }
        session
            .write_input(&paste_bytes(&text, session.bracketed_paste()))
            .expect("the paste is written");
        wait(&session, style, |s| {
            ran(s).last().map(String::as_str) == want.last().map(String::as_str)
        });
        assert_eq!(ran(&session), want, "{style}: {text:?}");
        cases += 1;
    }
    assert_eq!(cases, 5);
}

#[test]
fn keeps_the_right_form_for_each_pane_of_a_broadcast() {
    let plain = line_shell();
    let bracketed = bracketed_program();
    let mut cases = 0;
    for (text, enter) in [
        ("a\nb", "a\rb"),
        ("a\r\nb", "a\rb"),
        ("a\rb", "a\rb"),
        ("a\r\n\n\rb\n", "a\r\r\rb\r"),
        (
            "\u{e9}\r\n\t\u{1f980} \\n \\r\\n",
            "\u{e9}\r\t\u{1f980} \\n \\r\\n",
        ),
        ("one line", "one line"),
        ("", ""),
    ] {
        // The same clipboard text for every pane, in both orders.
        for panes in [[&plain, &bracketed], [&bracketed, &plain]] {
            for pane in panes {
                let want = if std::ptr::eq(pane, &bracketed) {
                    format!("\x1b[200~{text}\x1b[201~")
                } else {
                    enter.to_string()
                };
                let sent = paste_bytes(text, pane.bracketed_paste());
                assert_eq!(sent, want.as_bytes(), "{text:?}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 28);
}
