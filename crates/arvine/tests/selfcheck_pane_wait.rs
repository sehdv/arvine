//! `arvine pane wait`: parser, waiting loop on a fake clock, and one run against a real IPC server.

use std::cell::{Cell, RefCell};
use std::future::{pending, ready};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arvine::cli::{parse_args, run_ipc_command, Command};
use arvine::pane_wait::{wait, Condition, Look, PaneWait};
use arvine_mux::ipc::IpcServer;
use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceManager};

fn parse(words: &str) -> Result<Command, String> {
    let args: Vec<String> = words.split(' ').map(str::to_string).collect();
    parse_args(&args)
}

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s)
}

#[test]
fn pane_wait_parses_every_condition() {
    let text = |t: &str| Condition::Text(t.to_string());
    let quiet = |s| Condition::Quiet(secs(s));
    let default = Some(secs(600.0));
    for (words, workspace_id, condition, timeout) in [
        ("--ended 4", None, Condition::Ended, default),
        ("4 --ended", None, Condition::Ended, default),
        (
            "--workspace 2 --ended 4",
            Some(2),
            Condition::Ended,
            default,
        ),
        ("--text done 4", None, text("done"), default),
        ("--text --ended 4", None, text("--ended"), default),
        ("--quiet 2 4", None, quiet(2.0), default),
        ("--quiet 0.5 4", None, quiet(0.5), default),
        ("--quiet 0 4", None, quiet(0.0), default),
        ("--timeout 0 --ended 4", None, Condition::Ended, None),
        (
            "--ended --timeout 1.5 4",
            None,
            Condition::Ended,
            Some(secs(1.5)),
        ),
        (
            "--ended --timeout 31536000 4",
            None,
            Condition::Ended,
            Some(secs(31536000.0)),
        ),
        // Too small to measure, but not 0: it must not turn into "no timeout".
        (
            "--ended --timeout 1e-12 4",
            None,
            Condition::Ended,
            Some(Duration::ZERO),
        ),
    ] {
        let want = PaneWait {
            workspace_id,
            pane_id: 4,
            condition,
            timeout,
        };
        assert_eq!(
            parse(&format!("pane wait {words}")),
            Ok(Command::PaneWait(want)),
            "{words}"
        );
    }
}

#[test]
fn pane_wait_rejects_bad_input_without_a_panic() {
    let mut bad: Vec<String> = [
        "",
        "4",
        "--ended",
        "--ended 4 5",
        "--ended x",
        "--ended -1",
        "--ended --text a 4",
        "--ended --quiet 1 4",
        "--text a --quiet 1 4",
        "--ended --ended 4",
        "--text a --text b 4",
        "--timeout 1 --timeout 2 --ended 4",
        "--workspace 1 --workspace 1 --ended 4",
        "--workspace x --ended 4",
        "--bogus --ended 4",
        "--lines 5 --ended 4",
        "--ended --workspace",
        "--ended --timeout",
        "4 --text",
        "4 --quiet",
    ]
    .map(str::to_string)
    .to_vec();
    for number in [
        "-1", "nan", "inf", "-inf", "1e19", "1e400", "31536001", "x", "1s",
    ] {
        bad.push(format!("--quiet {number} 4"));
        bad.push(format!("--ended --timeout {number} 4"));
    }
    for words in bad {
        assert!(parse(&format!("pane wait {words}")).is_err(), "{words:?}");
    }
    let empty = ["pane", "wait", "--text", "", "4"].map(str::to_string);
    assert!(parse_args(&empty).is_err());
}

#[test]
fn pane_wait_is_named_in_usage_and_readme_and_leaves_tail_alone() {
    assert!(parse("bogus").unwrap_err().contains("arvine pane wait"));
    assert!(include_str!("../../../README.md").contains("arvine pane wait"));
    assert!(matches!(parse("pane tail 4"), Ok(Command::PaneTail { .. })));
}

fn alive(line: &str) -> Result<Look, String> {
    Ok(Look {
        lines: line.split('|').map(str::to_string).collect(),
        alive: true,
        exit_code: None,
    })
}

fn ended(line: &str, exit_code: Option<i32>) -> Result<Look, String> {
    alive(line).map(|look| Look {
        alive: false,
        exit_code,
        ..look
    })
}

/// Runs the loop on a fake clock. The answers come in order, the last one repeats.
/// Returns the result, the time of each question and the time at the end, in ms.
fn run(
    condition: Condition,
    timeout: Option<f64>,
    answers: &[Result<Look, String>],
) -> (Result<String, String>, Vec<u64>, u64) {
    let clock = Cell::new(0u64);
    let asked = RefCell::new(Vec::new());
    let w = PaneWait {
        workspace_id: None,
        pane_id: 7,
        condition,
        timeout: timeout.map(secs),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let out = rt.block_on(wait(
        &w,
        || {
            let n = asked.borrow().len();
            assert!(n < 10_000, "the loop never ends");
            asked.borrow_mut().push(clock.get());
            ready(answers[n.min(answers.len() - 1)].clone())
        },
        || Duration::from_millis(clock.get()),
        |d| {
            clock.set(clock.get() + d.as_millis() as u64);
            ready(())
        },
    ));
    (out, asked.into_inner(), clock.get())
}

#[test]
fn pane_wait_ended_prints_the_exit_code() {
    for (code, printed) in [
        (Some(0), "0"),
        (Some(1), "1"),
        (Some(127), "127"),
        (None, "?"),
    ] {
        let answers = [alive("a"), alive("a"), ended("a", code)];
        let (out, asked, _) = run(Condition::Ended, Some(600.0), &answers);
        assert_eq!(out, Ok(printed.to_string()));
        assert_eq!(asked, [0, 250, 500]);
    }
}

#[test]
fn pane_wait_text_finds_the_newest_line_that_contains_it() {
    let text = || Condition::Text("ok".to_string());
    for (answers, printed, questions) in [
        (vec![alive("is ok")], "is ok", 1),
        (vec![alive("no"), alive("ok 1|ok 2|no")], "ok 2", 2),
        (
            vec![alive("OK|o k"), alive("o|k"), alive("token")],
            "token",
            3,
        ),
        (vec![ended("ok", Some(1))], "ok", 1),
        // The last output can arrive after the program ended.
        (vec![ended("no", Some(0)), ended("ok", Some(0))], "ok", 2),
    ] {
        let (out, asked, _) = run(text(), Some(600.0), &answers);
        assert_eq!(out, Ok(printed.to_string()));
        assert_eq!(asked.len(), questions, "{printed}");
    }
}

#[test]
fn pane_wait_text_fails_when_the_pane_ends_without_it() {
    for timeout in [None, Some(600.0), Some(0.25), Some(0.0)] {
        let answers = [alive("no"), ended("no", Some(0))];
        let (out, asked, _) = run(Condition::Text("ok".to_string()), timeout, &answers);
        if timeout == Some(0.0) {
            assert!(out.is_err());
        } else {
            assert_eq!(out, Err("pane 7 has ended".to_string()), "{timeout:?}");
            assert_eq!(asked.len(), 3, "{timeout:?}");
        }
    }
}

#[test]
fn pane_wait_quiet_counts_from_the_last_change() {
    let quiet = |s| Condition::Quiet(secs(s));
    for (seconds, answers, done_at) in [
        (0.0, vec![alive("a")], 0),
        (1.0, vec![alive("a")], 1000),
        (0.6, vec![alive("a")], 750),
        (1.0, vec![alive("a"), alive("a"), alive("b")], 1500),
        // A change back to earlier lines is a change too, as is a new line.
        (
            0.5,
            vec![alive("a"), alive("b"), alive("a"), alive("a|c")],
            1250,
        ),
        (100.0, vec![alive("a"), ended("b", Some(3))], 250),
        (100.0, vec![ended("a", None)], 0),
    ] {
        let (out, _, at) = run(quiet(seconds), Some(600.0), &answers);
        assert_eq!(out, Ok(String::new()));
        assert_eq!(at, done_at, "{seconds} {answers:?}");
    }
}

#[test]
fn pane_wait_timeout_names_what_was_waited_for() {
    for (condition, words) in [
        (Condition::Ended, "to end"),
        (Condition::Text("ready>".to_string()), "ready>"),
        (Condition::Quiet(secs(5.0)), "quiet"),
    ] {
        let (out, asked, at) = run(condition, Some(1.1), &[alive("a")]);
        let message = out.unwrap_err();
        assert!(message.contains("timed out"), "{message}");
        assert!(message.contains("pane 7"), "{message}");
        assert!(message.contains(words), "{message}");
        assert_eq!(asked, [0, 250, 500, 750, 1000, 1100]);
        assert_eq!(at, 1100);
    }
}

#[test]
fn pane_wait_succeeds_at_the_deadline_and_without_one() {
    let late = [alive("a"), alive("a"), ended("a", Some(0))];
    let (out, _, at) = run(Condition::Ended, Some(0.5), &late);
    assert_eq!((out, at), (Ok("0".to_string()), 500));
    let (out, _, _) = run(Condition::Quiet(secs(1.0)), Some(1.0), &[alive("a")]);
    assert_eq!(out, Ok(String::new()));
    let mut very_late = vec![alive("a"); 5000];
    very_late.push(ended("a", Some(0)));
    let (out, _, at) = run(Condition::Ended, None, &very_late);
    assert_eq!((out, at), (Ok("0".to_string()), 1_250_000));
}

#[test]
fn pane_wait_passes_on_an_error_at_once() {
    for condition in [
        Condition::Ended,
        Condition::Text("a".to_string()),
        Condition::Quiet(secs(9.0)),
    ] {
        let answers = [
            alive("b"),
            Err("pane 7 not found in workspace 1".to_string()),
        ];
        let (out, asked, at) = run(condition, Some(600.0), &answers);
        assert_eq!(out, Err("pane 7 not found in workspace 1".to_string()));
        assert_eq!((asked.len(), at), (2, 250));
    }
}

#[tokio::test]
async fn pane_wait_times_out_on_a_question_that_is_never_answered() {
    let w = PaneWait {
        workspace_id: None,
        pane_id: 7,
        condition: Condition::Ended,
        timeout: Some(secs(0.05)),
    };
    let start = std::time::Instant::now();
    let out = wait(
        &w,
        pending::<Result<Look, String>>,
        move || start.elapsed(),
        tokio::time::sleep,
    );
    let out = tokio::time::timeout(secs(10.0), out).await.expect("hangs");
    assert!(out.unwrap_err().contains("timed out"));
}

/// A pane that has ended with code 5 after printing its number.
struct FakeIo;

impl PaneIo for FakeIo {
    fn send(&self, _pane: PaneId, _text: &str, _enter: bool) -> Result<(), String> {
        Ok(())
    }

    fn tail(&self, pane: PaneId, _max_lines: usize) -> Result<PaneTail, String> {
        Ok(PaneTail {
            lines: vec![format!("this is pane {pane}")],
            alive: false,
            exit_code: Some(5),
        })
    }
}

#[tokio::test]
async fn pane_wait_finds_the_panes_workspace_over_ipc() {
    let home = tempfile::tempdir().unwrap();
    let mut mgr = WorkspaceManager::new();
    let (_, first) = mgr.create_workspace("one", home.path().to_path_buf());
    let second = mgr.split_pane(1, first, SplitAxis::Horizontal).unwrap();
    // The active workspace is now another one than the pane's.
    let (_, third) = mgr.create_workspace("two", home.path().to_path_buf());
    let _server =
        IpcServer::start_with_io(home.path(), Arc::new(Mutex::new(mgr)), Arc::new(FakeIo))
            .await
            .unwrap();

    let ask = |words: String| {
        let home = home.path().to_path_buf();
        async move { run_ipc_command(&home, &parse(&words).unwrap()).await }
    };
    assert_eq!(
        ask(format!("pane wait --ended {second}")).await,
        Ok("5".to_string())
    );
    assert_eq!(
        ask(format!("pane wait --text pane {second}")).await,
        Ok(format!("this is pane {second}"))
    );
    // Found in whichever workspace holds it, not only in the first one.
    assert_eq!(
        ask(format!("pane wait --ended {third}")).await,
        Ok("5".to_string())
    );
    for words in [
        "pane wait --ended 999".to_string(),
        format!("pane wait --workspace 99 --ended {second}"),
    ] {
        let out = ask(words.clone()).await.unwrap_err();
        assert!(out.contains("not found"), "{words}: {out}");
    }
}

// Attack tests.

fn permutations(groups: &[Vec<&'static str>]) -> Vec<Vec<&'static str>> {
    if groups.is_empty() {
        return vec![Vec::new()];
    }
    let mut out = Vec::new();
    for i in 0..groups.len() {
        let mut rest = groups.to_vec();
        let first = rest.remove(i);
        for tail in permutations(&rest) {
            out.push(first.iter().copied().chain(tail).collect());
        }
    }
    out
}

#[test]
fn pane_wait_parses_the_flags_in_every_order() {
    let conditions = [
        (vec!["--ended"], Condition::Ended),
        (
            vec!["--text", "a b \u{e9}"],
            Condition::Text("a b \u{e9}".into()),
        ),
        (vec!["--quiet", "0.25"], Condition::Quiet(secs(0.25))),
    ];
    let mut cases = 0;
    for (words, condition) in conditions {
        for with_workspace in [false, true] {
            for with_timeout in [false, true] {
                let mut groups = vec![words.clone(), vec!["12"]];
                if with_workspace {
                    groups.push(vec!["--workspace", "3"]);
                }
                if with_timeout {
                    groups.push(vec!["--timeout", "9"]);
                }
                let want = Ok(Command::PaneWait(PaneWait {
                    workspace_id: with_workspace.then_some(3),
                    pane_id: 12,
                    condition: condition.clone(),
                    timeout: Some(secs(if with_timeout { 9.0 } else { 600.0 })),
                }));
                for order in permutations(&groups) {
                    let args: Vec<String> = ["pane", "wait"]
                        .iter()
                        .chain(&order)
                        .map(|w| w.to_string())
                        .collect();
                    assert_eq!(parse_args(&args), want, "{args:?}");
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 3 * (2 + 6 + 6 + 24));
}

#[test]
fn pane_wait_reads_numbers_at_their_edges() {
    for bad in [
        "-0.5",
        "-1e-400",
        "-1e-12",
        "-0",
        "NaN",
        "Infinity",
        "31536000.01",
    ] {
        for flags in [format!("--timeout {bad} --ended"), format!("--quiet {bad}")] {
            assert!(parse(&format!("pane wait {flags} 4")).is_err(), "{flags}");
        }
    }
    let timeout = |word: &str| match parse(&format!("pane wait --ended --timeout {word} 4")) {
        Ok(Command::PaneWait(w)) => w.timeout,
        other => panic!("{word}: {other:?}"),
    };
    for zero in ["0", "0.0", "0.", ".0", "00", "0e5"] {
        assert_eq!(timeout(zero), None, "{zero}");
    }
    // Not 0 as written, so it must not wait for ever.
    for tiny in ["1e-12", "1e-400", "0.0000000000001"] {
        assert_eq!(timeout(tiny), Some(Duration::ZERO), "{tiny}");
    }
}

/// Quiet against a model: the lines change before question `i` when bit `i` is set, in a line
/// that is not the last one.
#[test]
fn pane_wait_quiet_agrees_with_a_model_of_the_changes() {
    let mut cases = 0;
    for pattern in 0u32..64 {
        for quiet in [0, 250, 251, 500, 1000] {
            for timeout in [None, Some(100), Some(500), Some(900), Some(2000)] {
                let mut version = 0;
                let answers: Vec<_> = (0..40)
                    .map(|i| {
                        version += u32::from(i < 6 && pattern & (1 << i) != 0);
                        alive(&format!("{version}|prompt>"))
                    })
                    .collect();
                let (mut at, mut since, mut question) = (0u64, 0u64, 0usize);
                let want = loop {
                    if question > 0 && question < 6 && pattern & (1 << question) != 0 {
                        since = at;
                    }
                    if at - since >= quiet {
                        break Some(at);
                    }
                    if timeout.is_some_and(|t| at >= t) {
                        break None;
                    }
                    at = timeout.map_or(at + 250, |t: u64| t.min(at + 250));
                    question += 1;
                };
                let (out, _, end) = run(
                    Condition::Quiet(Duration::from_millis(quiet)),
                    timeout.map(|t| t as f64 / 1000.0),
                    &answers,
                );
                let case = format!("pattern {pattern} quiet {quiet} timeout {timeout:?}");
                match want {
                    Some(done) => assert_eq!((out, end), (Ok(String::new()), done), "{case}"),
                    None => assert!(out.is_err() && Some(end) == timeout, "{case}: {end}"),
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 64 * 5 * 5);
}

#[test]
fn pane_wait_text_looks_at_every_row() {
    let needle = "r\u{e9}sum\u{e9} $ (1/2)";
    let mut cases = 0;
    for rows in [1usize, 2, 7, 200] {
        for at in [0, rows / 2, rows - 1] {
            for (row, matches) in [
                (needle.to_string(), true),
                (format!("> {needle} done"), true),
                (needle.to_uppercase(), false),
                (needle.replace('\u{e9}', "e"), false),
                (needle[..needle.len() - 1].to_string(), false),
            ] {
                let mut lines = vec![String::new(); rows];
                lines[at] = row.clone();
                let answer = Ok(Look {
                    lines,
                    alive: false,
                    exit_code: Some(0),
                });
                let (out, _, _) = run(Condition::Text(needle.into()), Some(5.0), &[answer]);
                let want = if matches {
                    Ok(row)
                } else {
                    Err("pane 7 has ended".to_string())
                };
                assert_eq!(out, want, "{rows} rows, row {at}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 60);
}

/// What happens to the window after question number `n`.
type Then = Box<dyn Fn(usize, &mut WorkspaceManager) + Send + Sync>;

/// A pane that runs until its third question, and records how many lines each one asks for.
struct Changing {
    mgr: Arc<Mutex<WorkspaceManager>>,
    asked: Arc<Mutex<Vec<usize>>>,
    then: Then,
}

impl PaneIo for Changing {
    fn send(&self, _pane: PaneId, _text: &str, _enter: bool) -> Result<(), String> {
        Ok(())
    }

    fn tail(&self, _pane: PaneId, max_lines: usize) -> Result<PaneTail, String> {
        let mut asked = self.asked.lock().unwrap();
        asked.push(max_lines);
        (self.then)(asked.len(), &mut self.mgr.lock().unwrap());
        let alive = asked.len() < 3;
        Ok(PaneTail {
            lines: vec!["working".into()],
            alive,
            exit_code: (!alive).then_some(3),
        })
    }
}

#[tokio::test]
async fn pane_wait_follows_a_moved_pane_and_fails_on_a_closed_one() {
    use arvine_mux::workspace::MoveTarget;
    // Workspaces 1 (panes 1, 2) and 2 (pane 3). The wait is on pane 2.
    let cases: [(&str, Then, Option<&str>); 6] = [
        (
            "moved",
            Box::new(|n, m| {
                if n == 1 {
                    m.move_pane(1, 2, MoveTarget::Workspace(2)).unwrap();
                }
            }),
            Some("3"),
        ),
        (
            "moved and back",
            Box::new(|n, m| {
                if n < 3 {
                    let (from, to) = if n == 1 { (1, 2) } else { (2, 1) };
                    m.move_pane(from, 2, MoveTarget::Workspace(to)).unwrap();
                }
            }),
            Some("3"),
        ),
        (
            "moved twice",
            Box::new(|n, m| {
                if n == 1 {
                    m.move_pane(1, 2, MoveTarget::Workspace(2)).unwrap();
                } else if n == 2 {
                    m.move_pane(2, 2, MoveTarget::New { name: None }).unwrap();
                }
            }),
            Some("3"),
        ),
        (
            "tab switched",
            Box::new(|n, m| {
                if n == 1 {
                    m.create_workspace("three", std::path::PathBuf::from("."));
                }
            }),
            Some("3"),
        ),
        (
            "pane closed",
            Box::new(|n, m| {
                if n == 1 {
                    m.close_pane(1, 2).unwrap();
                }
            }),
            None,
        ),
        (
            "workspace closed",
            Box::new(|n, m| {
                if n == 1 {
                    m.close_workspace(1).unwrap();
                }
            }),
            None,
        ),
    ];
    for (name, then, printed) in cases {
        let home = tempfile::tempdir().unwrap();
        let mut mgr = WorkspaceManager::new();
        let (one, first) = mgr.create_workspace("one", home.path().to_path_buf());
        let pane = mgr.split_pane(one, first, SplitAxis::Horizontal).unwrap();
        mgr.create_workspace("two", home.path().to_path_buf());
        assert_eq!((one, pane), (1, 2));
        let mgr = Arc::new(Mutex::new(mgr));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let io = Changing {
            mgr: mgr.clone(),
            asked: asked.clone(),
            then,
        };
        let _server = IpcServer::start_with_io(home.path(), mgr, Arc::new(io))
            .await
            .unwrap();
        let command = parse("pane wait --ended 2").unwrap();
        let out = tokio::time::timeout(secs(60.0), run_ipc_command(home.path(), &command))
            .await
            .expect(name);
        let asked = asked.lock().unwrap().clone();
        match printed {
            Some(code) => {
                assert_eq!(out, Ok(code.to_string()), "{name}");
                assert_eq!(asked, [200, 200, 200], "{name}");
            }
            None => {
                let message = out.unwrap_err();
                assert!(message.contains("not found"), "{name}: {message}");
                assert_eq!(asked.len(), 1, "{name}");
            }
        }
    }
}

#[tokio::test]
async fn pane_wait_reports_a_window_that_is_gone_or_hung() {
    let home = tempfile::tempdir().unwrap();
    let ask = |words: &'static str| {
        let home = home.path().to_path_buf();
        async move {
            let command = parse(words).unwrap();
            let out = run_ipc_command(&home, &command);
            tokio::time::timeout(secs(60.0), out)
                .await
                .expect("hangs")
                .unwrap_err()
        }
    };
    // No window ever ran.
    assert!(ask("pane wait --ended 2").await.contains("ipc.json"));

    let write_info = |addr: std::net::SocketAddr| {
        let info = format!(r#"{{"addr":"{addr}","key":"k"}}"#);
        std::fs::write(home.path().join("ipc.json"), info).unwrap();
    };
    // A window that takes the connection and never answers.
    let hung = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = hung.local_addr().unwrap();
    write_info(addr);
    let message = ask("pane wait --timeout 0.3 --ended 2").await;
    assert!(message.contains("timed out"), "{message}");
    // A window that is gone: the error comes at once, not at the 600 s timeout.
    drop(hung);
    let message = ask("pane wait --ended 2").await;
    assert!(message.contains("connect ipc"), "{message}");
}
