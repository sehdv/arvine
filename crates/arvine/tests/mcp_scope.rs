use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arvine_mux::ipc::IpcServer;
use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceManager};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct FakeIo;

impl PaneIo for FakeIo {
    fn send(&self, _: PaneId, _: &str, _: bool) -> Result<(), String> {
        Err("no".into())
    }
    fn tail(&self, _: PaneId, _: usize) -> Result<PaneTail, String> {
        Ok(PaneTail {
            lines: vec![],
            alive: true,
            exit_code: None,
        })
    }
}

struct Fx {
    home: TempDir,
    ws: u64,
    p1: u64,
    p2: u64,
    ws2: u64,
    q1: u64,
    _server: IpcServer,
}

async fn fx() -> Fx {
    let home = tempdir().unwrap();
    let mut m = WorkspaceManager::new();
    let (ws, p1) = m.create_workspace("mine", PathBuf::from("."));
    let p2 = m.split_pane(ws, p1, SplitAxis::Vertical).unwrap();
    let (ws2, q1) = m.create_workspace("other", PathBuf::from("."));
    let mgr = Arc::new(Mutex::new(m));
    let io: Arc<dyn PaneIo> = Arc::new(FakeIo);
    let server = IpcServer::start_with_io(home.path(), mgr, io)
        .await
        .unwrap();
    Fx {
        home,
        ws,
        p1,
        p2,
        ws2,
        q1,
        _server: server,
    }
}

struct Mcp {
    _child: Child,
    stdin: ChildStdin,
    out: tokio::io::Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Mcp {
    /// Spawns `arvine mcp --tools layout <extra>` as pane `pane` of workspace `ws` (None = env unset).
    async fn start_with(f: &Fx, ws: Option<u64>, pane: Option<u64>, extra: &[&str]) -> Mcp {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_arvine"));
        cmd.args(["mcp", "--tools", "layout"])
            .args(extra)
            .env("ARVINE_HOME", f.home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        match ws {
            Some(w) => cmd.env("ARVINE_WORKSPACE", w.to_string()),
            None => cmd.env_remove("ARVINE_WORKSPACE"),
        };
        match pane {
            Some(p) => cmd.env("ARVINE_PANE", p.to_string()),
            None => cmd.env_remove("ARVINE_PANE"),
        };
        let mut child = cmd.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut m = Mcp {
            _child: child,
            stdin,
            out,
            next: 1,
        };
        let init = json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}});
        let v = m.call("initialize", init).await;
        assert_eq!(v["result"]["serverInfo"]["name"], "arvine");
        m
    }

    async fn start(f: &Fx, ws: Option<u64>, pane: Option<u64>) -> Mcp {
        Mcp::start_with(f, ws, pane, &[]).await
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        let req = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        self.stdin
            .write_all(req.to_string().as_bytes())
            .await
            .unwrap();
        self.stdin.write_all(b"\n").await.unwrap();
        self.stdin.flush().await.unwrap();
        let l = tokio::time::timeout(Duration::from_secs(20), self.out.next_line())
            .await
            .expect("timely reply")
            .unwrap()
            .expect("a line");
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["id"], id);
        v
    }

    /// Returns (isError, text) of a tools/call result.
    async fn tool(&mut self, name: &str, args: Value) -> (bool, String) {
        let v = self
            .call("tools/call", json!({"name":name,"arguments":args}))
            .await;
        let r = &v["result"];
        assert!(r.is_object(), "{v}");
        (
            r["isError"].as_bool().unwrap(),
            r["content"][0]["text"].as_str().unwrap().to_string(),
        )
    }

    async fn ok(&mut self, name: &str, args: Value) -> String {
        let (err, t) = self.tool(name, args).await;
        assert!(!err, "{name}: {t}");
        t
    }

    /// Splits and returns the new pane id parsed from "split workspace W -> pane P".
    async fn split(&mut self) -> u64 {
        let t = self.ok("pane_split", json!({})).await;
        t.rsplit(' ').next().unwrap().trim().parse().expect(&t)
    }

    async fn pane_ids(&mut self, ws: u64) -> BTreeSet<u64> {
        let t = self.ok("ws_list", json!({})).await;
        let all: Vec<Value> = serde_json::from_str(&t).unwrap();
        let w = all.into_iter().find(|w| w["id"] == ws).expect("workspace");
        match &w["panes"] {
            Value::Object(m) => m.keys().map(|k| k.parse().unwrap()).collect(),
            Value::Array(a) => a.iter().map(|p| p["id"].as_u64().unwrap()).collect(),
            other => panic!("panes is neither object nor array: {other}"),
        }
    }
}

fn one_line(t: &str) -> bool {
    !t.is_empty() && !t.contains('\n')
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pane_close_of_a_pane_the_caller_split_succeeds() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    let n = a.split().await;
    assert!(a.pane_ids(f.ws).await.contains(&n));
    a.ok("pane_close", json!({"pane": n})).await;
    assert_eq!(a.pane_ids(f.ws).await, BTreeSet::from([f.p1, f.p2]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pane_close_of_a_pane_not_launched_by_the_caller_is_refused() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    let mut b = Mcp::start(&f, Some(f.ws), Some(f.p2)).await;
    let by_b = b.split().await;
    // the human pane and a pane made by another caller pane
    for target in [f.p2, by_b, f.p1] {
        let (err, t) = a.tool("pane_close", json!({"pane": target})).await;
        assert!(err && one_line(&t), "{target}: {t:?}");
        assert!(t.contains("was not launched by pane"), "{t}");
    }
    assert_eq!(a.pane_ids(f.ws).await, BTreeSet::from([f.p1, f.p2, by_b]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pane_close_of_another_workspaces_pane_changes_nothing() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    let (err, t) = a.tool("pane_close", json!({"pane": f.q1})).await;
    assert!(err && one_line(&t), "{t:?}");
    assert_eq!(a.pane_ids(f.ws2).await, BTreeSet::from([f.q1]));
    assert_eq!(a.pane_ids(f.ws).await, BTreeSet::from([f.p1, f.p2]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_panes_flag_limits_agent_panes() {
    let f = fx().await;
    let mut a = Mcp::start_with(&f, Some(f.ws), Some(f.p1), &["--max-panes", "2"]).await;
    a.split().await;
    a.split().await;
    let (err, t) = a.tool("pane_split", json!({})).await;
    assert!(err && one_line(&t), "{t:?}");
    assert!(t.contains("agent pane limit reached (2)"), "{t}");
    assert_eq!(a.pane_ids(f.ws).await.len(), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_depth_flag_limits_spawn_depth() {
    let f = fx().await;
    let mut a = Mcp::start_with(&f, Some(f.ws), Some(f.p1), &["--max-depth", "1"]).await;
    let n = a.split().await;
    let mut child = Mcp::start_with(&f, Some(f.ws), Some(n), &["--max-depth", "1"]).await;
    let (err, t) = child.tool("pane_split", json!({})).await;
    assert!(err && one_line(&t), "{t:?}");
    assert!(t.contains("agent spawn depth limit reached (1)"), "{t}");
    assert_eq!(a.pane_ids(f.ws).await.len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn defaults_allow_eight_agent_panes_then_refuse() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    for _ in 0..8 {
        a.split().await;
    }
    let (err, t) = a.tool("pane_split", json!({})).await;
    assert!(err && one_line(&t), "{t:?}");
    assert!(t.contains("agent pane limit reached (8)"), "{t}");
    assert_eq!(a.pane_ids(f.ws).await.len(), 10);
}

#[tokio::test]
async fn bad_limit_flags_exit_nonzero_with_usage_on_stderr_only() {
    for args in [
        vec!["--max-panes", "0"],
        vec!["--max-panes", "abc"],
        vec!["--max-depth", "0"],
        vec!["--max-depth", "-1"],
        vec!["--max-panes"],
        vec!["--max-panes", "2", "--max-panes", "3"],
        vec!["--max-depth", "2", "--max-depth", "3"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_arvine"))
            .args(["mcp", "--tools", "layout"])
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .await
            .unwrap();
        assert!(!out.status.success(), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}: {:?}", out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("usage: arvine mcp"), "{args:?}: {err}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn layout_tier_lists_exactly_the_five_layout_tools_beyond_read() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    let v = a.call("tools/list", json!({})).await;
    let got: BTreeSet<String> = v["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    for n in [
        "ws_new",
        "pane_split",
        "pane_focus",
        "ws_rename",
        "pane_close",
    ] {
        assert!(got.contains(n), "{n} missing: {got:?}");
    }
    // 8 base tools + ws_list + pane_list + 5 layout names
    assert_eq!(got.len(), 15, "{got:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pane_close_with_unset_identity_names_the_variable() {
    let f = fx().await;
    for (ws, pane, var) in [
        (None, Some(f.p1), "ARVINE_WORKSPACE"),
        (Some(f.ws), None, "ARVINE_PANE"),
    ] {
        let mut a = Mcp::start(&f, ws, pane).await;
        let (err, t) = a.tool("pane_close", json!({"pane": f.p2})).await;
        assert!(err && one_line(&t) && t.contains(var), "{var}: {t:?}");
    }
    let mut ok = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    assert_eq!(ok.pane_ids(f.ws).await, BTreeSet::from([f.p1, f.p2]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn human_cli_close_of_an_agent_pane_still_works() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    let n = a.split().await;
    let out = Command::new(env!("CARGO_BIN_EXE_arvine"))
        .args(["close", &f.ws.to_string(), &n.to_string()])
        .env("ARVINE_HOME", f.home.path())
        .output()
        .await
        .unwrap();
    assert!(out.status.success(), "{:?}", out);
    assert_eq!(a.pane_ids(f.ws).await, BTreeSet::from([f.p1, f.p2]));
}
