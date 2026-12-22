#[cfg(windows)]
use std::io::Write;
use std::path::Path;
#[cfg(windows)]
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use arvine::mcp::{handle_line_with, McpOptions, Tier};
use serde_json::{json, Value};

const MAX_OUT: usize = 32768;

fn request(name: &str, args: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
           "params": {"name": name, "arguments": args}})
    .to_string()
}

async fn call(name: &str, args: Value) -> Value {
    let o = McpOptions {
        tools: Tier::All,
        ..McpOptions::default()
    };
    let line = request(name, &args);
    let r = handle_line_with(Path::new("."), &line, &o).await.unwrap();
    serde_json::from_str(&r).unwrap()
}

fn text(v: &Value) -> &str {
    v["result"]["content"][0]["text"].as_str().unwrap()
}

/// A command running the script for this platform's shell in `cwd`.
fn shell(cwd: &Path, windows: &str, unix: &str) -> Value {
    let (program, args) = if cfg!(windows) {
        ("cmd", vec!["/d", "/c", windows])
    } else {
        ("sh", vec!["-c", unix])
    };
    json!({"program": program, "args": args, "cwd": cwd.to_str().unwrap()})
}

fn big_file(dir: &Path, bytes: usize) {
    let line = "the quick brown fox jumps over it\n";
    std::fs::write(dir.join("big"), line.repeat(bytes / line.len())).unwrap();
}

// The output cap cuts the end of the text, where stderr, the exit code and every notice are.

#[tokio::test]
async fn long_stdout_does_not_hide_stderr_and_the_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    big_file(dir.path(), 2 * MAX_OUT);
    let cmd = shell(
        dir.path(),
        "type big& echo boom 1>&2& exit 3",
        "cat big; echo boom >&2; exit 3",
    );
    let r = call("run", cmd).await;
    let t = text(&r);
    assert!(t.len() <= MAX_OUT);
    let end = &t[t.len() - 60..];
    assert!(t.contains("[exit 3]"), "exit code lost, text ends {end:?}");
    assert!(t.contains("boom"), "stderr lost, text ends {end:?}");
}

#[tokio::test]
async fn every_cut_result_says_so_and_keeps_its_status() {
    let dir = tempfile::tempdir().unwrap();
    big_file(dir.path(), 2 * MAX_OUT);
    let cwd = dir.path().to_str().unwrap();
    let mut slow = shell(
        dir.path(),
        "type big& ping -n 30 127.0.0.1 >nul",
        "cat big; exec sleep 30",
    );
    slow["timeout_ms"] = json!(1500);
    let fails = shell(dir.path(), "type big& exit 3", "cat big; exit 3");
    let passes = shell(dir.path(), "type big", "cat big");
    let cat = json!({"program": "cat", "args": ["big"], "cwd": cwd});
    let rg = json!({"program": "rg", "args": ["fox"], "cwd": cwd});
    let cases = [
        ("exit", fails, "[exit 3]"),
        ("timeout", slow, "[timed out]"),
        ("success", passes, "truncated"),
        ("cat", cat, "truncated"),
        ("rg", rg, "truncated"),
    ];
    let mut lost = Vec::new();
    for (label, cmd, status) in &cases {
        let r = call("run", cmd.clone()).await;
        let t = text(&r);
        assert!(t.len() <= MAX_OUT, "{label}");
        if !t.contains(status) || !t.contains("truncated") {
            lost.push(format!("run {label}"));
        }
    }
    let all: Vec<&Value> = cases.iter().map(|c| &c.1).collect();
    let r = call("run_batch", json!({ "commands": all })).await;
    let t = text(&r);
    assert!(t.len() <= MAX_OUT);
    for (i, (label, _, status)) in cases.iter().enumerate() {
        let from = t.find(&format!("## {} ", i + 1)).unwrap();
        let to = t.find(&format!("## {} ", i + 2)).unwrap_or(t.len());
        let part = &t[from..to];
        if !part.contains(status) || !part.contains("truncated") {
            lost.push(format!("run_batch {label}"));
        }
    }
    assert!(
        lost.is_empty(),
        "cut without its status or notice: {lost:?}"
    );
}

// Redaction cost grows with the square of the word count, after the timeout has stopped counting.

/// The reply, or None when it is not there `limit` after the call. The thread is left behind on
/// None, because the blocking work cannot be stopped.
fn call_within(limit: Duration, name: &'static str, args: Value) -> Option<Value> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _ = tx.send(rt.block_on(call(name, args)));
    });
    rx.recv_timeout(limit).ok()
}

#[test]
fn a_megabyte_of_plain_words_comes_back_soon_after_the_timeout() {
    let dir = tempfile::tempdir().unwrap();
    big_file(dir.path(), 1 << 20);
    let mut cmd = shell(dir.path(), "type big", "cat big");
    cmd["timeout_ms"] = json!(2000);
    let r = call_within(Duration::from_secs(30), "run", cmd);
    assert!(r.is_some(), "no reply 30 s after a call with a 2 s timeout");
}

#[test]
fn no_shape_of_captured_output_stalls_the_server() {
    let shapes = [
        ("words", "a bc def\n".repeat(110_000)),
        ("dots", ".".repeat(1_000_000)),
        ("dashes", "-".repeat(1_000_000)),
        ("one long word", "x".repeat(1_000_000)),
        ("lines", "0123456789 ok\n".repeat(70_000)),
    ];
    let mut stalled = Vec::new();
    for (label, content) in shapes {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("big"), content).unwrap();
        let mut cmd = shell(dir.path(), "type big", "cat big");
        cmd["timeout_ms"] = json!(2000);
        if call_within(Duration::from_secs(30), "run", cmd).is_none() {
            stalled.push(label);
        }
    }
    assert!(stalled.is_empty(), "no reply within 30 s: {stalled:?}");
}

// On Windows most CLIs installed by npm are `.cmd` files, which pane_run finds and run does not.

/// Sends the calls to the real server with `dir` first on PATH.
#[cfg(windows)]
fn serve_with_path(dir: &Path, calls: &[String]) -> Vec<Value> {
    let path = std::env::var("PATH").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_arvine"))
        .args(["mcp", "--tools", "all"])
        .env("ARVINE_HOME", dir)
        .env("PATH", format!("{};{path}", dir.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for (id, c) in calls.iter().enumerate() {
        let mut c: Value = serde_json::from_str(c).unwrap();
        c["id"] = json!(id);
        writeln!(stdin, "{c}").unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let mut replies: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // The server replies as calls finish, not in the order they were sent.
    replies.sort_by_key(|r| r["id"].as_u64());
    replies
}

#[cfg(windows)]
#[test]
fn run_starts_a_cmd_shim_from_path_by_its_bare_name() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("fzshim.cmd"), "@echo shim-ran\r\n").unwrap();
    let r = serve_with_path(dir.path(), &[request("run", &json!({"program": "fzshim"}))]);
    assert!(text(&r[0]).contains("shim-ran"), "{}", r[0]);
}

#[cfg(windows)]
#[test]
fn run_and_run_batch_find_every_program_kind_that_pane_run_finds() {
    let dir = tempfile::tempdir().unwrap();
    for (name, says) in [("fzone.cmd", "one-ran"), ("fztwo.bat", "two-ran")] {
        std::fs::write(dir.path().join(name), format!("@echo {says} %1\r\n")).unwrap();
        let bare = name.split('.').next().unwrap();
        let found = arvine_pty::resolve_with_path(bare, dir.path().to_str());
        assert!(Path::new(&found).exists(), "pane_run finds {bare}");
    }
    let one = json!({"program": "fzone", "args": ["arg"]});
    let two = json!({"program": "fztwo", "args": ["arg"]});
    let r = serve_with_path(
        dir.path(),
        &[
            request("run", &one),
            request("run", &two),
            request("run_batch", &json!({"commands": [one, two]})),
        ],
    );
    assert!(text(&r[0]).contains("one-ran arg"), "{}", r[0]);
    assert!(text(&r[1]).contains("two-ran arg"), "{}", r[1]);
    let t = text(&r[2]);
    assert!(
        t.contains("one-ran arg") && t.contains("two-ran arg"),
        "{t}"
    );
}

// Long output is cut before it is redacted, so a value can lose the name or mark that hides it.

/// The `run` reply for `cat` of a file with this content.
async fn shown_by_cat(content: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("f"), content).unwrap();
    let cwd = dir.path().to_str().unwrap();
    let r = call("run", json!({"program": "cat", "args": ["f"], "cwd": cwd})).await;
    text(&r).to_string()
}

#[tokio::test]
async fn a_long_list_of_secrets_stays_hidden_when_the_output_is_cut() {
    let list = format!(
        "{{\n  \"api_keys\": [\n{}    \"last\"\n  ]\n}}\n",
        "    \"orchid-lantern-mosaic-harbor\",\n".repeat(1500)
    );
    assert!(!arvine_feed::redact(&list).contains("orchid"));
    let t = shown_by_cat(&list).await;
    let from = t.find("orchid").unwrap_or(t.len());
    assert!(from == t.len(), "secrets shown from byte {from}");
}

#[tokio::test]
async fn no_cut_point_reveals_what_redaction_hides() {
    let shapes = [
        (
            "array",
            "\"api_keys\": [\n  \"orchidlantern\",\n  \"orchidlantern\"\n]\n",
        ),
        (
            "object",
            "\"credentials\": {\n  \"a\": \"orchidlantern\",\n  \"b\": \"orchidlantern\"\n}\n",
        ),
        (
            "quoted lines",
            "password=\"one\ntwo orchidlantern\nthree\"\n",
        ),
        ("value on the next line", "password:\n  orchidlantern\n"),
        (
            "url on one long line",
            "db://bob:orchidlantern@db.example/x ",
        ),
    ];
    let mut leaks = Vec::new();
    for (label, unit) in shapes {
        // both cuts, near half the reply limit from each end, land inside the repeated part
        let pad = "plain text that fills the reply up to its limit\n".repeat(330);
        let body = if label.starts_with("url") {
            unit.repeat(1400)
        } else {
            format!("{pad}{}", unit.repeat(300))
        };
        assert!(!arvine_feed::redact(&body).contains("orchid"), "{label}");
        for shift in 0..unit.len() {
            let x = "x".repeat(shift);
            let t = shown_by_cat(&format!("{x} {body}{x}\n{pad}")).await;
            if t.contains("orchid") {
                leaks.push(format!("{label}, shifted by {shift}"));
                break;
            }
        }
    }
    assert!(leaks.is_empty(), "shown after a cut: {leaks:?}");
}

// The server reads one request at a time, so a long run (up to 10 minutes) blocks everything else.

/// Sends `long`, then the others, to the real server. The ids answered within `limit`.
fn answered_during(long: &str, others: &[Value], limit: Duration) -> Vec<u64> {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    let home = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_arvine"))
        .args(["mcp", "--tools", "all"])
        .env("ARVINE_HOME", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in stdout.lines().map_while(Result::ok) {
            let v: Value = serde_json::from_str(&line).unwrap();
            let _ = tx.send(v["id"].as_u64().unwrap_or(0));
        }
    });
    let ready = json!({"jsonrpc": "2.0", "id": 100, "method": "ping"});
    writeln!(stdin, "{ready}").unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(30)), Ok(100), "starts");
    writeln!(stdin, "{long}").unwrap();
    for o in others {
        writeln!(stdin, "{o}").unwrap();
    }
    let end = std::time::Instant::now() + limit;
    let mut ids = Vec::new();
    while let Ok(id) = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
        ids.push(id);
    }
    drop(stdin);
    // The program ends by itself; waiting for the server leaves nothing behind.
    child.wait().unwrap();
    ids
}

/// Runs for about 12 seconds.
fn long_command() -> Value {
    shell(Path::new("."), "ping -n 13 127.0.0.1 >nul", "exec sleep 12")
}

#[test]
fn ping_is_answered_while_a_run_is_in_progress() {
    let ping = json!({"jsonrpc": "2.0", "id": 2, "method": "ping"});
    let ids = answered_during(
        &request("run", &long_command()),
        &[ping],
        Duration::from_secs(6),
    );
    assert_eq!(ids, [2], "ping blocked behind the running program");
}

#[test]
fn nothing_waits_for_a_run_or_run_batch_or_a_cancelled_one() {
    let long = long_command();
    let calls = [
        request("run", &long),
        request("run_batch", &json!({"commands": [long, {"program": "ls"}]})),
    ];
    let mut blocked = Vec::new();
    for call in &calls {
        for cancel in [false, true] {
            let mut others = vec![
                json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}),
                json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
                json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
                       "params": {"name": "run", "arguments": {"program": "ls"}}}),
            ];
            if cancel {
                let gone = json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                                  "params": {"requestId": 1}});
                others.insert(0, gone);
            }
            let ids = answered_during(call, &others, Duration::from_secs(6));
            for id in [2, 3, 4].iter().filter(|id| !ids.contains(id)) {
                blocked.push(format!("request {id}, cancelled {cancel}, after {call}"));
            }
        }
    }
    assert!(blocked.is_empty(), "no answer: {blocked:#?}");
}
