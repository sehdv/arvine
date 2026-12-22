use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arvine::mcp::{handle_line, TOOLS};
use arvine_mux::ipc::IpcServer;
use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceManager};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const SECRET: &str = "sk-abcdefghijklmnop1234";

// ---- in-process helpers (handle_line) ----

async fn line(home: &Path, req: Value) -> Option<Value> {
    handle_line(home, &req.to_string())
        .await
        .map(|s| serde_json::from_str(&s).expect("response is json"))
}

async fn rpc(home: &Path, method: &str, params: Value) -> Value {
    line(
        home,
        json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}),
    )
    .await
    .expect("a response")
}

fn empty_home() -> TempDir {
    tempdir().unwrap()
}

#[tokio::test]
async fn initialize_echoes_known_version_and_falls_back() {
    let h = empty_home();
    for (asked, want) in [
        ("2025-06-18", "2025-06-18"),
        ("2025-03-26", "2025-03-26"),
        ("2025-11-25", "2025-11-25"),
        ("1999-01-01", "2025-11-25"),
    ] {
        let v = rpc(
            h.path(),
            "initialize",
            json!({"protocolVersion": asked, "capabilities": {}, "clientInfo": {"name":"t","version":"1"}}),
        )
        .await;
        assert_eq!(v["id"], 1);
        assert_eq!(v["result"]["protocolVersion"], want, "{asked}");
        assert_eq!(v["result"]["serverInfo"]["name"], "arvine");
        assert!(v["result"]["capabilities"]["tools"].is_object());
    }
}

#[tokio::test]
async fn initialized_notification_gets_no_reply() {
    let h = empty_home();
    let r = line(
        h.path(),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )
    .await;
    assert!(r.is_none());
}

#[tokio::test]
async fn null_id_request_is_invalid_request() {
    let h = empty_home();
    let v = line(h.path(), json!({"jsonrpc":"2.0","id":null,"method":"ping"}))
        .await
        .expect("a response");
    assert_eq!(v["error"]["code"], -32600);
    assert!(v["id"].is_null());
}

#[tokio::test]
async fn message_with_id_but_no_method_is_invalid_request() {
    let h = empty_home();
    let v = line(h.path(), json!({"jsonrpc":"2.0","id":7}))
        .await
        .expect("a response");
    assert_eq!(v["error"]["code"], -32600);
    assert_eq!(v["id"], 7);
}

#[tokio::test]
async fn ping_returns_empty_result() {
    let v = rpc(empty_home().path(), "ping", json!({})).await;
    assert_eq!(v["result"], json!({}));
}

#[tokio::test]
async fn tools_list_is_the_fixed_safe_set() {
    let v = rpc(empty_home().path(), "tools/list", json!({})).await;
    let tools = v["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), TOOLS.len());
    let names: BTreeSet<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    let want: BTreeSet<&str> = TOOLS.iter().copied().collect();
    assert_eq!(names, want);
    for n in &names {
        for bad in ["send_keys", "run", "pane_run"] {
            assert!(!n.contains(bad), "{n}");
        }
    }
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        assert!(t["description"].is_string());
    }
}

#[tokio::test]
async fn unknown_method_and_bad_json() {
    let h = empty_home();
    let v = rpc(h.path(), "nope/nothing", json!({})).await;
    assert_eq!(v["error"]["code"], -32601);
    let s = handle_line(h.path(), "{not json").await.unwrap();
    let v: Value = serde_json::from_str(&s).unwrap();
    assert_eq!(v["error"]["code"], -32700);
    assert!(v["id"].is_null());
}

#[tokio::test]
async fn bad_tool_calls_are_invalid_params_and_server_survives() {
    let h = empty_home();
    let v = rpc(
        h.path(),
        "tools/call",
        json!({"name":"rm_rf","arguments":{}}),
    )
    .await;
    assert_eq!(v["error"]["code"], -32602);
    let v = rpc(h.path(), "tools/list", json!({})).await;
    assert_eq!(v["result"]["tools"].as_array().unwrap().len(), TOOLS.len());
    for params in [
        json!({"name":"mail_send","arguments":{"to":"all","body":"x"}}),
        json!({"name":"board_set","arguments":{"topic":"k","text":"t"}}),
        json!({"name":"pane_tail","arguments":"text"}),
        json!({"name":"pane_tail","arguments":{}}),
    ] {
        let v = rpc(h.path(), "tools/call", params.clone()).await;
        assert_eq!(v["error"]["code"], -32602, "{params}");
    }
}

#[tokio::test]
async fn arvine_not_running_is_a_quick_one_line_tool_error() {
    let h = empty_home();
    let t = Instant::now();
    let v = rpc(
        h.path(),
        "tools/call",
        json!({"name":"pane_tail","arguments":{"pane":1}}),
    )
    .await;
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    assert_eq!(v["result"]["isError"], true, "{v}");
    let text = v["result"]["content"][0]["text"].as_str().unwrap();
    assert!(!text.is_empty() && !text.contains('\n'), "{text:?}");
}

// ---- spawned binary against a headless mux ----

struct FakeIo;

impl PaneIo for FakeIo {
    fn send(&self, _: PaneId, _: &str, _: bool) -> Result<(), String> {
        Err("no".into())
    }
    fn tail(&self, _: PaneId, _: usize) -> Result<PaneTail, String> {
        Ok(PaneTail {
            lines: vec!["plain line".into(), format!("export TOKEN={SECRET}")],
            alive: true,
            exit_code: None,
        })
    }
}

struct Fx {
    home: TempDir,
    _mgr: Arc<Mutex<WorkspaceManager>>,
    ws: u64,
    p1: u64,
    p2: u64,
    _server: IpcServer,
}

async fn fx() -> Fx {
    let home = tempdir().unwrap();
    let mut m = WorkspaceManager::new();
    let (ws, p1) = m.create_workspace("w", PathBuf::from("."));
    let p2 = m.split_pane(ws, p1, SplitAxis::Vertical).unwrap();
    let mgr = Arc::new(Mutex::new(m));
    let io: Arc<dyn PaneIo> = Arc::new(FakeIo);
    let server = IpcServer::start_with_io(home.path(), Arc::clone(&mgr), io)
        .await
        .unwrap();
    Fx {
        home,
        _mgr: mgr,
        ws,
        p1,
        p2,
        _server: server,
    }
}

struct Mcp {
    child: Child,
    stdin: ChildStdin,
    out: tokio::io::Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Mcp {
    async fn start(f: &Fx, pane: Option<u64>) -> Mcp {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_arvine"));
        cmd.arg("mcp")
            .env("ARVINE_HOME", f.home.path())
            .env("ARVINE_WORKSPACE", f.ws.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        match pane {
            Some(p) => cmd.env("ARVINE_PANE", p.to_string()),
            None => cmd.env_remove("ARVINE_PANE"),
        };
        let mut child = cmd.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut m = Mcp {
            child,
            stdin,
            out,
            next: 1,
        };
        let v = m
            .call("initialize", json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}))
            .await;
        assert_eq!(v["result"]["serverInfo"]["name"], "arvine");
        m.raw(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string())
            .await;
        m
    }

    async fn raw(&mut self, s: &str) {
        self.stdin.write_all(s.as_bytes()).await.unwrap();
        self.stdin.write_all(b"\n").await.unwrap();
        self.stdin.flush().await.unwrap();
    }

    async fn read(&mut self) -> Value {
        let l = tokio::time::timeout(Duration::from_secs(10), self.out.next_line())
            .await
            .expect("timely reply")
            .unwrap()
            .expect("a line");
        serde_json::from_str(&l).unwrap()
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.raw(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string())
            .await;
        let v = self.read().await;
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

    async fn finish(mut self) {
        drop(self.stdin);
        let _ = tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pane_tail_end_to_end() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.p1)).await;

    // pane_tail output is redacted
    let (err, t) = a.tool("pane_tail", json!({"pane": f.p2, "lines": 5})).await;
    assert!(!err, "{t}");
    assert!(t.contains("plain line"), "{t}");
    assert!(!t.contains(SECRET) && t.contains("[redacted]"), "{t}");

    a.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn huge_request_line_does_not_kill_the_server() {
    let h = empty_home();
    let junk = "x".repeat(1 << 20);
    assert!(handle_line(h.path(), &junk).await.is_some());
    let v = rpc(h.path(), "ping", json!({})).await;
    assert_eq!(v["result"], json!({}));

    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.p1)).await;
    a.raw(&junk).await;
    let v = a.read().await;
    assert!(v["error"].is_object(), "{v}");
    let v = a.call("ping", json!({})).await;
    assert_eq!(v["result"], json!({}));
    a.finish().await;
}
