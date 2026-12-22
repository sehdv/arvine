use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arvine::mcp::{
    handle_line_with, parse_entry, parse_flags, plan_run, split_words, McpOptions, Tier,
};
use arvine_mux::approval::{Approvals, Decision};
use arvine_mux::ipc::IpcServer;
use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{PaneId, WorkspaceManager};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};

fn e(s: &str) -> arvine::mcp::AllowEntry {
    parse_entry(s).unwrap()
}

// ---- parser ----

#[test]
fn split_words_handles_quotes() {
    let w = |s: &str| split_words(s).unwrap();
    assert_eq!(w("a  b"), ["a", "b"]);
    assert_eq!(w("claude --model 'a b'"), ["claude", "--model", "a b"]);
    assert_eq!(w(r#"x "it's" ''"#), ["x", "it's", ""]);
    assert_eq!(w("x $HOME *"), ["x", "$HOME", "*"]);
    assert!(split_words("x 'oops").is_err());
    assert!(split_words("").unwrap().is_empty());
}

#[test]
fn entry_rules() {
    assert_eq!(e("claude --model haiku").name(), "claude");
    assert!(!e("claude").has_prompt());
    assert!(e("claude -p {prompt}").has_prompt());
    assert!(parse_entry("").is_err());
    assert!(parse_entry("{prompt}").is_err());
    assert!(parse_entry("claude x{prompt}").is_err());
    assert!(parse_entry("claude --p={prompt}").is_err());
    assert!(parse_entry("claude {prompt} {prompt}").is_err());
}

#[test]
fn flags_with_allow() {
    let o = parse_flags(&[
        "--tools",
        "launch",
        "--allow",
        "claude -p {prompt}",
        "--allow",
        "codex",
    ])
    .unwrap();
    assert_eq!(o.allow.len(), 2);
    assert_eq!(o.tools, Tier::Launch);
    assert!(parse_flags(&["--tools", "all", "--allow", "claude"]).is_ok());
    // launch with no entries is allowed
    assert!(parse_flags(&["--tools", "launch"])
        .unwrap()
        .allow
        .is_empty());
    // entries need the launch tier
    assert!(parse_flags(&["--allow", "claude"]).is_err());
    assert!(parse_flags(&["--tools", "layout", "--allow", "claude"]).is_err());
    // duplicate names
    assert!(parse_flags(&[
        "--tools",
        "launch",
        "--allow",
        "claude",
        "--allow",
        "claude -x"
    ])
    .is_err());
    // a bad entry
    assert!(parse_flags(&["--tools", "launch", "--allow", "claude x{prompt}"]).is_err());
}

// ---- argv construction ----

#[test]
fn plan_uses_prefix_and_one_prompt_argument() {
    let allow = [e("claude --model haiku -p {prompt}"), e("codex")];
    let p = plan_run(
        &allow,
        "claude",
        Some("do it; rm -rf / && echo 'x' \"y\" $(z)"),
    )
    .unwrap();
    assert_eq!(p.program, "claude");
    assert_eq!(
        p.args,
        [
            "--model",
            "haiku",
            "-p",
            "do it; rm -rf / && echo 'x' \"y\" $(z)"
        ]
    );
    assert_eq!(p.entry, "claude --model haiku -p {prompt}");
    assert!(p.command.starts_with("claude --model haiku -p "));
    let p = plan_run(&allow, "codex", None).unwrap();
    assert!(p.args.is_empty());
    assert_eq!(p.command, "codex");
}

#[test]
fn plan_refusals() {
    let allow = [e("claude -p {prompt}"), e("codex")];
    let err = plan_run(&allow, "bash", None).unwrap_err();
    assert!(
        err.contains("not allowed") && err.contains("claude, codex"),
        "{err}"
    );
    assert!(plan_run(&allow, "claude --model x", Some("p")).is_err());
    assert!(plan_run(&allow, "codex", Some("p"))
        .unwrap_err()
        .contains("no prompt"));
    assert!(plan_run(&allow, "claude", None)
        .unwrap_err()
        .contains("needs a prompt"));
    let big = "a".repeat(8193);
    assert!(plan_run(&allow, "claude", Some(&big)).is_err());
    assert!(plan_run(&allow, "claude", Some(&"a".repeat(8192))).is_ok());
}

#[test]
fn plan_shows_a_cut_prompt_and_redacts_it() {
    let allow = [e("claude {prompt}")];
    let long = "word ".repeat(100);
    let p = plan_run(&allow, "claude", Some(&long)).unwrap();
    assert_eq!(p.args[0], long);
    assert!(
        p.command.len() < 150 && p.command.ends_with("...\""),
        "{}",
        p.command
    );
    let p = plan_run(&allow, "claude", Some(&format!("key {}", fake_key()))).unwrap();
    assert!(!p.args[0].contains("abcdefghijklmnop"), "{:?}", p.args);
    assert!(!p.command.contains("abcdefghijklmnop"));
}

// ---- tools/list ----

async fn rpc(home: &std::path::Path, o: &McpOptions, method: &str, params: Value) -> Value {
    let req = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    let s = handle_line_with(home, &req.to_string(), o).await.unwrap();
    serde_json::from_str(&s).unwrap()
}

fn opts(entries: &[&str]) -> McpOptions {
    McpOptions {
        tools: Tier::Launch,
        allow: entries.iter().map(|s| e(s)).collect(),
        ..McpOptions::default()
    }
}

async fn names(o: &McpOptions) -> Vec<String> {
    let h = tempdir().unwrap();
    let v = rpc(h.path(), o, "tools/list", json!({})).await;
    v["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn launch_tools_listed_only_with_entries() {
    let none = names(&opts(&[])).await;
    assert!(none.contains(&"pane_close".to_string()));
    assert!(!none.contains(&"pane_run".to_string()) && !none.contains(&"pane_send".to_string()));
    let some = names(&opts(&["claude"])).await;
    assert!(some.contains(&"pane_run".to_string()) && some.contains(&"pane_send".to_string()));
    assert_eq!(some.len(), none.len() + 2);
    // layout tier never lists them
    let mut o = opts(&[]);
    o.tools = Tier::Layout;
    assert!(!names(&o).await.contains(&"pane_run".to_string()));
}

#[tokio::test]
async fn descriptions_name_the_human_gate_and_the_allowlist() {
    let h = tempdir().unwrap();
    let v = rpc(
        h.path(),
        &opts(&["claude", "codex --x"]),
        "tools/list",
        json!({}),
    )
    .await;
    let tools = v["result"]["tools"].as_array().unwrap();
    let d = tools.iter().find(|t| t["name"] == "pane_run").unwrap()["description"]
        .as_str()
        .unwrap()
        .to_lowercase();
    assert!(
        d.contains("human") && d.contains("gui") && d.contains("allowlist"),
        "{d}"
    );
    assert!(d.contains("claude, codex"), "{d}");
}

#[tokio::test]
async fn pane_run_without_entries_is_unknown() {
    let h = tempdir().unwrap();
    let v = rpc(
        h.path(),
        &opts(&[]),
        "tools/call",
        json!({"name":"pane_run","arguments":{"program":"x"}}),
    )
    .await;
    assert_eq!(v["error"]["code"], -32602);
}

// ---- against a real IPC server ----

#[derive(Default)]
struct FakeIo {
    sent: Mutex<Vec<(PaneId, String, bool)>>,
    fail_first: Mutex<usize>,
}

impl PaneIo for FakeIo {
    fn send(&self, pane: PaneId, text: &str, enter: bool) -> Result<(), String> {
        let mut n = self.fail_first.lock().unwrap();
        if *n > 0 {
            *n -= 1;
            return Err("pane has no terminal".into());
        }
        self.sent
            .lock()
            .unwrap()
            .push((pane, text.to_string(), enter));
        Ok(())
    }
    fn tail(&self, _: PaneId, _: usize) -> Result<PaneTail, String> {
        Err("none".into())
    }
}

struct Rig {
    home: TempDir,
    mgr: Arc<Mutex<WorkspaceManager>>,
    io: Arc<FakeIo>,
    ws: u64,
    p1: u64,
    _server: IpcServer,
}

async fn rig(answer: Option<Decision>) -> Rig {
    let home = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws, p1) = mgr
        .lock()
        .unwrap()
        .create_workspace("w", PathBuf::from("."));
    let io = Arc::new(FakeIo::default());
    let approvals = Approvals::new();
    if let Some(d) = answer {
        let a = approvals.clone();
        std::thread::spawn(move || loop {
            for r in a.pending() {
                a.answer(r.id, d);
            }
            std::thread::sleep(Duration::from_millis(5));
        });
    }
    let dynio: Arc<dyn PaneIo> = io.clone();
    let _server = IpcServer::start_with_approvals(
        home.path(),
        mgr.clone(),
        Some(dynio),
        answer.map(|_| approvals),
    )
    .await
    .unwrap();
    Rig {
        home,
        mgr,
        io,
        ws,
        p1,
        _server,
    }
}

/// The identity comes from the environment, so these tests run one at a time.
static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn tool(r: &Rig, o: &McpOptions, pane: u64, name: &str, args: Value) -> (bool, String) {
    let _g = ENV.lock().await;
    std::env::set_var("ARVINE_WORKSPACE", r.ws.to_string());
    std::env::set_var("ARVINE_PANE", pane.to_string());
    let v = rpc(
        r.home.path(),
        o,
        "tools/call",
        json!({"name":name,"arguments":args}),
    )
    .await;
    let res = &v["result"];
    assert!(res.is_object(), "{v}");
    (
        res["isError"].as_bool().unwrap(),
        res["content"][0]["text"].as_str().unwrap().to_string(),
    )
}

fn panes(r: &Rig) -> usize {
    r.mgr.lock().unwrap().workspace(r.ws).unwrap().panes.len()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approved_launch_creates_a_pane() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let o = opts(&["claude --model haiku -p {prompt}"]);
    let (err, t) = tool(
        &r,
        &o,
        r.p1,
        "pane_run",
        json!({"program":"claude","prompt":"hi there; ls"}),
    )
    .await;
    assert!(!err, "{t}");
    assert!(
        t.starts_with("launched claude in pane ") && t.contains(&format!("(workspace {})", r.ws)),
        "{t}"
    );
    assert_eq!(panes(&r), 2);
    let mgr = r.mgr.lock().unwrap();
    let spec = mgr
        .workspace(r.ws)
        .unwrap()
        .panes
        .values()
        .find_map(|p| p.launch.clone());
    let spec = spec.expect("a launch spec");
    assert_eq!(spec.program, "claude");
    assert_eq!(spec.args, ["--model", "haiku", "-p", "hi there; ls"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn denied_launch_is_an_error_and_makes_no_pane() {
    let r = rig(Some(Decision::Deny)).await;
    let (err, t) = tool(
        &r,
        &opts(&["codex"]),
        r.p1,
        "pane_run",
        json!({"program":"codex"}),
    )
    .await;
    assert!(err, "{t}");
    assert_eq!(panes(&r), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_approver_fails_closed() {
    let r = rig(None).await;
    let (err, t) = tool(
        &r,
        &opts(&["codex"]),
        r.p1,
        "pane_run",
        json!({"program":"codex"}),
    )
    .await;
    assert!(err, "{t}");
    assert_eq!(panes(&r), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_program_never_reaches_the_gui() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let o = opts(&["codex"]);
    for args in [
        json!({"program":"bash"}),
        json!({"program":"codex","prompt":"x"}),
    ] {
        let (err, t) = tool(&r, &o, r.p1, "pane_run", args).await;
        assert!(err, "{t}");
    }
    assert_eq!(panes(&r), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_reaches_only_descendants_and_redacts() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let o = opts(&["codex"]);
    let (_, t) = tool(&r, &o, r.p1, "pane_run", json!({"program":"codex"})).await;
    let child: u64 = t
        .split("pane ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    // the caller itself is not its own descendant
    let (err, t) = tool(&r, &o, r.p1, "pane_send", json!({"pane": r.p1, "text":"x"})).await;
    assert!(err, "{t}");
    assert!(r.io.sent.lock().unwrap().is_empty());
    // a descendant works; secrets are redacted before the wire
    let (err, t) = tool(
        &r,
        &o,
        r.p1,
        "pane_send",
        json!({"pane": child, "text": format!("token {}", fake_key()), "enter": true}),
    )
    .await;
    assert!(!err, "{t}");
    assert!(
        t.starts_with("sent ") && t.ends_with(&format!("bytes to pane {child}")),
        "{t}"
    );
    let sent = r.io.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].2 && sent[0].1.starts_with("\x1b[200~") && !sent[0].1.contains("abcdefghijklmnop"),
        "{sent:?}"
    );
    // too large
    let (err, _) = tool(
        &r,
        &o,
        r.p1,
        "pane_send",
        json!({"pane": child, "text": "a".repeat(8193)}),
    )
    .await;
    assert!(err);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_retries_while_the_terminal_starts() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let o = opts(&["codex"]);
    let (_, t) = tool(&r, &o, r.p1, "pane_run", json!({"program":"codex"})).await;
    let child: u64 = t
        .split("pane ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    *r.io.fail_first.lock().unwrap() = 2;
    let (err, t) = tool(
        &r,
        &o,
        r.p1,
        "pane_send",
        json!({"pane": child, "text":"hi"}),
    )
    .await;
    assert!(!err, "{t}");
    assert_eq!(r.io.sent.lock().unwrap().len(), 1);
}

/// Built at runtime so the repo secret scan does not flag the fixture.
fn fake_key() -> String {
    format!("sk-ant-{}-abcdefghijklmnopqrstuvwxyz0123456789", "api03")
}

/// A prompt fills one argv slot, but one starting with '-' is read as an option by the program,
/// which adds arguments the allowlist entry never fixed.
#[test]
fn prompt_that_looks_like_an_option_is_rejected() {
    let allow = vec![e("codex exec {prompt}"), e("claude -p {prompt}")];
    for (prog, p) in [
        ("codex", "--dangerously-bypass-approvals-and-sandbox"),
        ("codex", "-c"),
        ("claude", "--dangerously-skip-permissions"),
        ("claude", "-"),
    ] {
        assert!(
            plan_run(&allow, prog, Some(p)).is_err(),
            "{prog} accepted option-like prompt {p:?}"
        );
    }
}

#[test]
fn prompt_with_inner_dash_is_still_one_argument() {
    let allow = vec![e("codex exec {prompt}")];
    let p = plan_run(&allow, "codex", Some("fix the - flag in a-b")).unwrap();
    assert_eq!(
        p.args.last().map(String::as_str),
        Some("fix the - flag in a-b")
    );
}
