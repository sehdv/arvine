use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command as Proc, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arvine::cli::{parse_args, Command};
use arvine_mux::edits::{Content, EditContext, EditList, EditStore};
use arvine_mux::ipc::IpcServer;
use arvine_mux::workspace::WorkspaceManager;
use tempfile::tempdir;

const GOOD: &str = r#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"ls -la"},"tool_response":{"stdout":"x"}}"#;

fn run_arvine(
    home: &Path,
    env: &[(&str, String)],
    args: &[&str],
    stdin: &[u8],
) -> (Output, Duration) {
    let mut cmd = Proc::new(env!("CARGO_BIN_EXE_arvine"));
    cmd.args(args)
        .env_remove("ARVINE_WORKSPACE")
        .env_remove("ARVINE_PANE")
        .env("ARVINE_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let t = Instant::now();
    let mut child = cmd.spawn().unwrap();
    let mut sin = child.stdin.take().unwrap();
    let data = stdin.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = sin.write_all(&data);
    });
    let out = child.wait_with_output().unwrap();
    let _ = writer.join();
    (out, t.elapsed())
}

fn ids(ws: u64, pane: u64) -> Vec<(&'static str, String)> {
    vec![
        ("ARVINE_WORKSPACE", ws.to_string()),
        ("ARVINE_PANE", pane.to_string()),
    ]
}

struct Fixture {
    home: tempfile::TempDir,
    manager: Arc<Mutex<WorkspaceManager>>,
    ws: u64,
    pane: u64,
    server: IpcServer,
}

async fn fixture() -> Fixture {
    let home = tempdir().unwrap();
    let mut mgr = WorkspaceManager::new();
    let (ws, pane) = mgr.create_workspace("w", PathBuf::from("."));
    let manager = Arc::new(Mutex::new(mgr));
    let server = IpcServer::start(home.path(), Arc::clone(&manager))
        .await
        .unwrap();
    Fixture {
        home,
        manager,
        ws,
        pane,
        server,
    }
}

fn barn(f: &Fixture) -> Vec<String> {
    let m = f.manager.lock().unwrap();
    m.barn_list(f.ws)
        .unwrap()
        .into_iter()
        .map(|e| format!("{} {}", e.key, e.value))
        .collect()
}

fn stderr_lines(o: &Output) -> usize {
    String::from_utf8_lossy(&o.stderr).lines().count()
}

#[test]
fn hook_parses_with_any_arguments() {
    let plain = Command::Hook { json: false };
    assert_eq!(parse_args(&["hook".to_string()]).unwrap(), plain);
    let args = ["hook".to_string(), "--whatever".to_string()];
    assert_eq!(parse_args(&args).unwrap(), plain);
}

#[test]
fn hook_json_flag_is_parsed() {
    let args = ["hook".to_string(), "--json".to_string()];
    assert_eq!(parse_args(&args).unwrap(), Command::Hook { json: true });
}

const AGY_PRE: &str = r#"{"conversationId":"73e2","cwd":"C:\\x","hookEventName":"PreToolUse","modelName":"gemini-4-neon-high","rootConversationId":"73e2","stepIdx":2,"toolCall":{"args":{"CommandLine":"echo arvine-probe","WaitMsBeforeAsync":5000,"toolSummary":"Echo arvine-probe"},"id":"call_12698742865729411551","name":"run_command"}}"#;
const AGY_POST: &str = r#"{"conversationId":"73e2","cwd":"C:\\x","hookEventName":"PostToolUse","modelName":"gemini-4-neon-high","rootConversationId":"73e2","stepIdx":2,"toolCall":{"args":{"CommandLine":"echo arvine-probe","WaitMsBeforeAsync":5000,"toolSummary":"Echo arvine-probe"},"id":"call_12698742865729411551","name":"run_command"},"error":"","result":"Command exited with code 0.\n\nCommand output:\n...arvine-probe\r\n"}"#;

#[tokio::test(flavor = "multi_thread")]
async fn json_flag_prints_only_an_empty_object_and_exits_zero() {
    let f = fixture().await;
    let (out, _) = run_arvine(
        f.home.path(),
        &ids(f.ws, f.pane),
        &["hook", "--json"],
        AGY_PRE.as_bytes(),
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "{}");
    // Also on bad input and with no Arvine running.
    let (bad, _) = run_arvine(
        f.home.path(),
        &ids(f.ws, f.pane),
        &["hook", "--json"],
        b"nope",
    );
    assert_eq!(bad.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&bad.stdout).trim(), "{}");
    let other = tempdir().unwrap();
    let (none, _) = run_arvine(other.path(), &ids(1, 1), &["hook", "--json"], b"");
    assert_eq!(none.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&none.stdout).trim(), "{}");
    let (plain, _) = run_arvine(f.home.path(), &[], &["hook", "--json"], b"x");
    assert_eq!(String::from_utf8_lossy(&plain.stdout).trim(), "{}");
}

#[tokio::test(flavor = "multi_thread")]
async fn agy_pre_then_post_collapse_into_one_ok_row() {
    let f = fixture().await;
    for payload in [AGY_PRE, AGY_POST] {
        let (out, _) = run_arvine(
            f.home.path(),
            &ids(f.ws, f.pane),
            &["hook", "--json"],
            payload.as_bytes(),
        );
        assert_eq!(out.status.code(), Some(0));
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let rows = barn(&f);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].contains("run_command") && rows[0].contains("echo arvine-probe"));
    assert!(rows[0].contains(r#""outcome":"ok""#), "{rows:?}");
    assert!(
        !rows[0].contains("Command output"),
        "result text must not be posted"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn good_input_is_posted_to_the_barn() {
    let f = fixture().await;
    let (out, _) = run_arvine(
        f.home.path(),
        &ids(f.ws, f.pane),
        &["hook"],
        GOOD.as_bytes(),
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty(), "hook must not write stdout");
    assert!(out.stderr.is_empty());
    let text = barn(&f).join("\n");
    assert!(text.contains("ls -la"), "{text}");
    assert!(text.contains("\"outcome\":\"ok\""), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_input_posts_nothing_one_stderr_line_exit_zero() {
    let f = fixture().await;
    for bad in ["not json at all", "{}", "", "{\"tool_name\":"] {
        let (out, _) = run_arvine(f.home.path(), &ids(f.ws, f.pane), &["hook"], bad.as_bytes());
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stdout.is_empty());
        assert_eq!(
            stderr_lines(&out),
            1,
            "{:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(barn(&f).is_empty());
}

#[test]
fn no_ipc_json_returns_fast_with_exit_zero() {
    let home = tempdir().unwrap();
    let (out, took) = run_arvine(home.path(), &ids(1, 1), &["hook"], GOOD.as_bytes());
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
    assert!(stderr_lines(&out) <= 1);
    assert!(took < Duration::from_secs(4), "{took:?}");
}

#[test]
fn stale_ipc_json_returns_fast_with_exit_zero() {
    let home = tempdir().unwrap();
    let dead = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    std::fs::write(
        home.path().join("ipc.json"),
        format!(r#"{{"addr":"{dead}","key":"k"}}"#),
    )
    .unwrap();
    let (out, took) = run_arvine(home.path(), &ids(1, 1), &["hook"], GOOD.as_bytes());
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
    assert!(stderr_lines(&out) <= 1);
    assert!(took < Duration::from_secs(4), "{took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_key_posts_nothing_and_exits_zero() {
    let f = fixture().await;
    std::fs::write(
        f.home.path().join("ipc.json"),
        format!(r#"{{"addr":"{}","key":"wrong"}}"#, f.server.addr()),
    )
    .unwrap();
    let (out, _) = run_arvine(
        f.home.path(),
        &ids(f.ws, f.pane),
        &["hook"],
        GOOD.as_bytes(),
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stderr_lines(&out), 1);
    assert!(barn(&f).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_env_or_unknown_pane_is_harmless() {
    let f = fixture().await;
    let (out, _) = run_arvine(f.home.path(), &[], &["hook"], GOOD.as_bytes());
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
    let only_ws = vec![("ARVINE_WORKSPACE", f.ws.to_string())];
    let (out, _) = run_arvine(f.home.path(), &only_ws, &["hook"], GOOD.as_bytes());
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let (out, _) = run_arvine(f.home.path(), &ids(f.ws, 999), &["hook"], GOOD.as_bytes());
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stderr_lines(&out), 1);
    assert!(barn(&f).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn oversized_stdin_is_cut_and_never_hangs() {
    let f = fixture().await;
    let big = format!(
        r#"{{"tool_name":"Bash","tool_input":{{"command":"{}"}}}}"#,
        "a".repeat(arvine::hook::MAX_STDIN_BYTES as usize)
    );
    let (out, took) = run_arvine(f.home.path(), &ids(f.ws, f.pane), &["hook"], big.as_bytes());
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
    assert_eq!(stderr_lines(&out), 1);
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(barn(&f).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn secrets_never_reach_the_barn_or_stderr() {
    let f = fixture().await;
    let secret = ["abc123", "SECRETvalue"].concat();
    let cmd = format!(r#"curl -H \"Authorization: Bearer {secret}\" https://example.test"#);
    let good = format!(
        r#"{{"tool_name":"Bash","tool_input":{{"command":"{cmd}"}},"tool_response":{{}}}}"#
    );
    let (out, _) = run_arvine(
        f.home.path(),
        &ids(f.ws, f.pane),
        &["hook"],
        good.as_bytes(),
    );
    assert_eq!(out.status.code(), Some(0));
    let text = barn(&f).join("\n");
    assert!(text.contains("[redacted]"), "{text}");
    assert!(!text.contains(&secret));
    let bad = format!("password={secret} not json");
    let (out, _) = run_arvine(f.home.path(), &ids(f.ws, f.pane), &["hook"], bad.as_bytes());
    assert!(!String::from_utf8_lossy(&out.stderr).contains(&secret));
    assert!(!String::from_utf8_lossy(&out.stdout).contains(&secret));
    assert!(barn(&f).iter().all(|l| !l.contains(&secret)));
}

fn store(home: &Path) -> EditStore {
    EditStore::new(home, Duration::from_secs(5))
}

fn pending(home: &Path) -> EditList {
    store(home).list().unwrap()
}

fn edit_input(event: &str, tool: &str, key: &str, path: &Path, cwd: &Path) -> Vec<u8> {
    serde_json::json!({
        "hook_event_name": event,
        "tool_name": tool,
        "tool_input": { key: path },
        "cwd": cwd,
    })
    .to_string()
    .into_bytes()
}

/// Runs the hook as pane 7 of workspace 3, without a server.
fn hook(home: &Path, input: &[u8]) -> Output {
    let (out, _) = run_arvine(home, &ids(3, 7), &["hook"], input);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
    out
}

/// Pre, write `after` to the file, Post; returns the one pending baseline and proposal.
fn captured(tool: &str, key: &str, before: Option<&[u8]>, after: &[u8]) -> (Content, Content) {
    let (home, repo) = (tempdir().unwrap(), tempdir().unwrap());
    let path = repo.path().join("a.txt");
    if let Some(bytes) = before {
        std::fs::write(&path, bytes).unwrap();
    }
    hook(
        home.path(),
        &edit_input("PreToolUse", tool, key, &path, repo.path()),
    );
    std::fs::write(&path, after).unwrap();
    hook(
        home.path(),
        &edit_input("PostToolUse", tool, key, &path, repo.path()),
    );
    let list = pending(home.path());
    assert_eq!(list.pending.len(), 1);
    let entry = &list.pending[0];
    let context = EditContext {
        agent: "claude".to_string(),
        workspace: 3,
        pane: 7,
    };
    assert_eq!(entry.context, context);
    assert!(entry.agent_version_known());
    let contents = store(home.path()).contents(&entry.id).unwrap();
    (contents.baseline, contents.proposed.unwrap())
}

#[test]
fn each_edit_tool_is_captured_byte_exact_without_arvine_running() {
    let (old, new): (&[u8], &[u8]) = (b"old\r\n\xff\r\n", b"new\r\n");
    let want = (Content::Bytes(old.to_vec()), Content::Bytes(new.to_vec()));
    for tool in ["Edit", "Write", "MultiEdit"] {
        assert_eq!(captured(tool, "file_path", Some(old), new), want, "{tool}");
    }
    assert_eq!(
        captured("NotebookEdit", "notebook_path", Some(old), new),
        want
    );
}

#[test]
fn a_new_file_has_an_absent_baseline() {
    let (baseline, _) = captured("Write", "file_path", None, b"x");
    assert_eq!(baseline, Content::Absent);
}

#[test]
fn a_one_mib_write_is_captured() {
    let (home, repo) = (tempdir().unwrap(), tempdir().unwrap());
    let path = repo.path().join("big.txt");
    let body = "a".repeat(1024 * 1024);
    let input = |event: &str| {
        serde_json::json!({
            "hook_event_name": event,
            "tool_name": "Write",
            "tool_input": { "file_path": path, "content": body },
        })
        .to_string()
    };
    hook(home.path(), input("PreToolUse").as_bytes());
    std::fs::write(&path, &body).unwrap();
    hook(home.path(), input("PostToolUse").as_bytes());
    assert_eq!(pending(home.path()).pending.len(), 1);
}

#[test]
fn a_refused_edit_leaves_nothing_to_review() {
    let (home, repo) = (tempdir().unwrap(), tempdir().unwrap());
    let path = repo.path().join("a.txt");
    std::fs::write(&path, "x").unwrap();
    let input = edit_input("PreToolUse", "Edit", "file_path", &path, repo.path());
    hook(home.path(), &input);
    assert!(home.path().join("review").is_dir());
    assert!(pending(home.path()).pending.is_empty());
}

#[test]
fn a_relative_path_needs_an_absolute_cwd() {
    let (home, repo) = (tempdir().unwrap(), tempdir().unwrap());
    let path = Path::new("a.txt");
    let skipped = edit_input("PreToolUse", "Edit", "file_path", path, Path::new("."));
    let out = hook(home.path(), &skipped);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.starts_with("arvine hook: edit not recorded: "), "{err}");
    assert_eq!(stderr_lines(&out), 1);
    assert!(!home.path().join("review").exists());
    for event in ["PreToolUse", "PostToolUse"] {
        hook(
            home.path(),
            &edit_input(event, "Write", "file_path", path, repo.path()),
        );
        std::fs::write(repo.path().join(path), "x").unwrap();
    }
    assert_eq!(pending(home.path()).pending.len(), 1);
}

#[test]
fn other_tools_events_and_missing_pane_never_touch_the_store() {
    let (home, repo) = (tempdir().unwrap(), tempdir().unwrap());
    let path = repo.path().join("a.txt");
    for tool in ["Bash", "Read"] {
        for event in ["PreToolUse", "PostToolUse"] {
            hook(
                home.path(),
                &edit_input(event, tool, "file_path", &path, repo.path()),
            );
        }
    }
    let other = edit_input("Notification", "Edit", "file_path", &path, repo.path());
    hook(home.path(), &other);
    let edit = edit_input("PreToolUse", "Edit", "file_path", &path, repo.path());
    let only_ws = [("ARVINE_WORKSPACE", "3".to_string())];
    run_arvine(home.path(), &only_ws, &["hook"], &edit);
    assert!(!home.path().join("review").exists());
}

#[test]
fn a_held_lock_is_reported_on_one_line_and_never_blocks() {
    let (home, repo) = (tempdir().unwrap(), tempdir().unwrap());
    let review = home.path().join("review");
    std::fs::create_dir_all(&review).unwrap();
    let lock = std::fs::File::create(review.join("lock")).unwrap();
    lock.lock().unwrap();
    let path = repo.path().join("a.txt");
    let input = edit_input("PreToolUse", "Edit", "file_path", &path, repo.path());
    let started = Instant::now();
    let out = hook(home.path(), &input);
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        "arvine hook: edit not recorded: the review store is busy"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_is_both_posted_and_captured() {
    let f = fixture().await;
    let repo = tempdir().unwrap();
    let path = repo.path().join("a.txt");
    for event in ["PreToolUse", "PostToolUse"] {
        let input = edit_input(event, "Edit", "file_path", &path, repo.path());
        let (out, _) = run_arvine(f.home.path(), &ids(f.ws, f.pane), &["hook"], &input);
        assert!(out.stderr.is_empty());
        std::fs::write(&path, "x").unwrap();
    }
    assert!(!barn(&f).is_empty());
    assert_eq!(pending(f.home.path()).pending.len(), 1);
}
