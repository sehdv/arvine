use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arvine::mcp::{handle_line_with, McpOptions, Tier, LAYOUT_TOOLS, READ_TOOLS, TOOLS};
use arvine_mux::ipc::IpcServer;
use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceManager};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

// ---- in-process protocol checks ----

async fn rpc(home: &Path, tier: Tier, method: &str, params: Value) -> Value {
    let req = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    let s = handle_line_with(
        home,
        &req.to_string(),
        &McpOptions {
            tools: tier,
            ..McpOptions::default()
        },
    )
    .await
    .expect("a response");
    serde_json::from_str(&s).expect("response is json")
}

async fn listed(tier: Tier) -> BTreeSet<String> {
    let h = tempdir().unwrap();
    let v = rpc(h.path(), tier, "tools/list", json!({})).await;
    v["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}

fn names(parts: &[&[&str]]) -> BTreeSet<String> {
    parts
        .iter()
        .flat_map(|p| p.iter())
        .map(|s| s.to_string())
        .collect()
}

#[tokio::test]
async fn tier_tool_lists_are_exact() {
    let base = names(&[&TOOLS]);
    assert_eq!(base, names(&[&["pane_tail"]]));
    assert_eq!(listed(Tier::default()).await, base);
    assert_eq!(listed(Tier::Base).await, base);
    assert_eq!(
        listed(Tier::Read).await,
        names(&[&TOOLS, &["ws_list", "pane_list"]])
    );
    assert_eq!(
        listed(Tier::Layout).await,
        names(&[
            &TOOLS,
            &["ws_list", "pane_list"],
            &[
                "ws_new",
                "pane_split",
                "pane_focus",
                "ws_rename",
                "pane_close"
            ]
        ])
    );
    assert_eq!(READ_TOOLS, ["ws_list", "pane_list"]);
    assert_eq!(
        LAYOUT_TOOLS,
        [
            "ws_new",
            "pane_split",
            "pane_focus",
            "ws_rename",
            "pane_close"
        ]
    );
}

#[tokio::test]
async fn layout_tool_on_base_tier_is_unknown_and_server_survives() {
    let h = tempdir().unwrap();
    for (tier, tool) in [
        (Tier::Base, "ws_new"),
        (Tier::Base, "pane_split"),
        (Tier::Base, "pane_focus"),
        (Tier::Base, "ws_rename"),
        (Tier::Base, "pane_close"),
        (Tier::Base, "ws_list"),
        (Tier::Read, "ws_rename"),
    ] {
        let v = rpc(
            h.path(),
            tier,
            "tools/call",
            json!({"name":tool,"arguments":{"name":"x","pane":1}}),
        )
        .await;
        assert_eq!(v["error"]["code"], -32602, "{tool}: {v}");
        let v = rpc(h.path(), tier, "ping", json!({})).await;
        assert_eq!(v["result"], json!({}));
    }
}

// ---- flag handling of the binary ----

#[tokio::test]
async fn unsupported_tiers_exit_nonzero_with_text_on_stderr_only() {
    for tier in ["bogus"] {
        let out = Command::new(env!("CARGO_BIN_EXE_arvine"))
            .args(["mcp", "--tools", tier])
            .stdin(Stdio::null())
            .output()
            .await
            .unwrap();
        assert!(!out.status.success(), "{tier}");
        assert!(out.stdout.is_empty(), "{tier}: {:?}", out.stdout);
        assert!(!out.stderr.is_empty(), "{tier}");
    }
}

// ---- spawned binary against a headless mux ----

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
    /// Spawns `arvine mcp --tools layout` as pane `pane` of workspace `ws` (None = env unset).
    async fn start(f: &Fx, ws: Option<u64>, pane: Option<u64>) -> Mcp {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_arvine"));
        cmd.args(["mcp", "--tools", "layout"])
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

    async fn workspaces(&mut self) -> Vec<Value> {
        let t = self.ok("ws_list", json!({})).await;
        serde_json::from_str::<Value>(&t)
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    }

    async fn ws(&mut self, id: u64) -> Value {
        let all = self.workspaces().await;
        all.into_iter()
            .find(|w| w["id"] == id)
            .unwrap_or_else(|| panic!("workspace {id} missing"))
    }
}

fn pane_ids(panes: &Value) -> BTreeSet<u64> {
    match panes {
        Value::Object(m) => m.keys().map(|k| k.parse().unwrap()).collect(),
        Value::Array(a) => a.iter().map(|p| p["id"].as_u64().unwrap()).collect(),
        other => panic!("panes is neither object nor array: {other}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_list_equals_cli_ls_json() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    let t = a.ok("ws_list", json!({})).await;
    let cli = Command::new(env!("CARGO_BIN_EXE_arvine"))
        .args(["ls", "--json"])
        .env("ARVINE_HOME", f.home.path())
        .output()
        .await
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(t.trim(), String::from_utf8(cli.stdout).unwrap().trim());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pane_list_returns_only_the_callers_workspace() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    let t = a.ok("pane_list", json!({})).await;
    let v: Value = serde_json::from_str(&t).unwrap();
    assert_eq!(pane_ids(&v), BTreeSet::from([f.p1, f.p2]));
    let mut b = Mcp::start(&f, Some(f.ws2), Some(f.q1)).await;
    let v: Value = serde_json::from_str(&b.ok("pane_list", json!({})).await).unwrap();
    assert_eq!(pane_ids(&v), BTreeSet::from([f.q1]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_new_split_focus_rename_end_to_end() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;

    let before = a.workspaces().await.len();
    a.ok("ws_new", json!({"name":"fresh","cwd":"."})).await;
    let all = a.workspaces().await;
    assert_eq!(all.len(), before + 1);
    assert!(all.iter().any(|w| w["name"] == "fresh"));

    let panes = pane_ids(&a.ws(f.ws).await["panes"]).len();
    a.ok("pane_split", json!({"axis":"down"})).await;
    a.ok("pane_split", json!({})).await;
    assert_eq!(pane_ids(&a.ws(f.ws).await["panes"]).len(), panes + 2);

    a.ok("pane_focus", json!({"pane": f.p1})).await;
    assert_eq!(a.ws(f.ws).await["active_pane"], f.p1);
    a.ok("pane_focus", json!({"pane": f.p2})).await;
    assert_eq!(a.ws(f.ws).await["active_pane"], f.p2);

    a.ok("ws_rename", json!({"name":"renamed"})).await;
    assert_eq!(a.ws(f.ws).await["name"], "renamed");
    assert_eq!(a.ws(f.ws2).await["name"], "other");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_new_with_worktree_creates_a_git_worktree() {
    let tmp = tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        vec!["init", "-q"],
        vec![
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    ] {
        let st = std::process::Command::new("git")
            .args(&args)
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(st.success(), "{args:?}");
    }
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    a.ok(
        "ws_new",
        json!({"name":"wt","cwd":repo.to_str().unwrap(),"worktree":"mcp-live"}),
    )
    .await;
    let all = a.workspaces().await;
    let w = all
        .iter()
        .find(|w| w["name"] == "wt")
        .expect("new workspace");
    let branch = w["worktree_branch"].as_str().expect("worktree_branch");
    assert!(branch.starts_with("arvine/"), "{branch}");
    let dir = PathBuf::from(w["cwd"].as_str().unwrap());
    assert!(dir.is_dir(), "{dir:?}");
    // cleanup: drop the worktree registration, then the temp dir removes the rest
    let _ = std::process::Command::new("git")
        .args(["worktree", "remove", "--force"])
        .arg(&dir)
        .current_dir(&repo)
        .status();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn identity_comes_from_env_not_arguments() {
    let f = fx().await;
    let mut anon = Mcp::start(&f, None, None).await;
    for (tool, args) in [
        ("pane_split", json!({})),
        ("ws_rename", json!({"name":"x"})),
    ] {
        let (err, t) = anon.tool(tool, args).await;
        assert!(
            err && t.contains("ARVINE_WORKSPACE") && !t.contains('\n'),
            "{tool}: {t}"
        );
    }
    let (err, t) = anon.tool("pane_list", json!({})).await;
    assert!(err && t.contains("ARVINE_WORKSPACE"), "{t}");

    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    a.ok(
        "ws_rename",
        json!({"name":"mine2","workspace_id":f.ws2,"workspace":f.ws2}),
    )
    .await;
    assert_eq!(a.ws(f.ws).await["name"], "mine2");
    assert_eq!(a.ws(f.ws2).await["name"], "other");
    let n2 = pane_ids(&a.ws(f.ws2).await["panes"]).len();
    a.ok("pane_split", json!({"workspace_id":f.ws2,"pane":f.q1}))
        .await;
    assert_eq!(pane_ids(&a.ws(f.ws2).await["panes"]).len(), n2);
    assert_eq!(pane_ids(&a.ws(f.ws).await["panes"]).len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pane_focus_of_a_missing_pane_is_a_one_line_error() {
    let f = fx().await;
    let mut a = Mcp::start(&f, Some(f.ws), Some(f.p1)).await;
    let (err, t) = a.tool("pane_focus", json!({"pane": 99999})).await;
    assert!(err && !t.is_empty() && !t.contains('\n'), "{t:?}");
    let (err, _) = a.tool("pane_focus", json!({"pane": f.p1})).await;
    assert!(!err);
}

/// A relative ws_new cwd is checked against the MCP server's own directory, so the
/// workspace must be created there too, not left relative for the GUI to resolve
/// against its own directory. Every cwd the mux receives must be absolute.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_new_relative_cwd_resolves_against_the_mcp_servers_dir() {
    let f = fx().await;
    let base = tempdir().unwrap();
    std::fs::create_dir(base.path().join("sub")).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_arvine"));
    cmd.args(["mcp", "--tools", "layout"])
        .current_dir(base.path())
        .env("ARVINE_HOME", f.home.path())
        .env("ARVINE_WORKSPACE", f.ws.to_string())
        .env("ARVINE_PANE", f.p1.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().unwrap();
    let stdin = child.stdin.take().unwrap();
    let out = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut a = Mcp {
        _child: child,
        stdin,
        out,
        next: 1,
    };
    for (name, rel) in [
        ("rel-sub", "sub"),
        ("rel-dot", "."),
        ("rel-dotdot", "sub/.."),
    ] {
        a.ok("ws_new", json!({"name": name, "cwd": rel})).await;
        let all = a.workspaces().await;
        let w = all.iter().find(|w| w["name"] == name).expect(name);
        let got = PathBuf::from(w["cwd"].as_str().unwrap());
        assert!(got.is_absolute(), "{name}: mux got relative cwd {got:?}");
        assert_eq!(
            got.canonicalize().unwrap(),
            base.path().join(rel).canonicalize().unwrap(),
            "{name}"
        );
    }
}
