use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::process::Command as ProcessCommand;

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::workspace::WorkspaceManager;
use tempfile::tempdir;

fn ev(id: &str, summary: &str) -> String {
    format!(r#"{{"tool":"Bash","summary":"{summary}","outcome":"ok","at_ms":1,"id":"{id}"}}"#)
}

async fn post(client: &IpcClient, ws: u64, pane: u64, value: String) {
    let resp = client
        .send(&IpcCommand::FeedPost {
            workspace_id: ws,
            pane_id: pane,
            value,
        })
        .await
        .unwrap();
    assert!(matches!(resp, IpcResponse::BarnEntry { .. }), "{resp:?}");
}

async fn arvine(
    home: &Path,
    args: &[&str],
    env: &[(&str, String)],
    unset: &[&str],
) -> std::process::Output {
    let mut cmd = ProcessCommand::new(env!("CARGO_BIN_EXE_arvine"));
    cmd.args(args).env("ARVINE_HOME", home);
    for (k, v) in env {
        cmd.env(k, v);
    }
    for k in unset {
        cmd.env_remove(k);
    }
    cmd.output().await.unwrap()
}

fn ls_json(out: &std::process::Output) -> serde_json::Value {
    assert!(
        out.status.success(),
        "barn ls failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn barn_cli_cross_workspace_ignores_caller_pane_env_and_keeps_hook_author() {
    let home = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws1, p1, ws2, p2) = {
        let mut guard = mgr.lock().unwrap();
        let (w1, pane1) = guard.create_workspace("alpha", PathBuf::from("."));
        let (w2, pane2) = guard.create_workspace("beta", PathBuf::from("."));
        (w1, pane1, w2, pane2)
    };
    let server = IpcServer::start(home.path(), mgr.clone()).await.unwrap();
    let client = IpcClient::from_home(home.path()).unwrap();
    post(&client, ws1, p1, ev("a1", "alpha work")).await;
    post(&client, ws2, p2, ev("b1", "beta work")).await;
    post(&client, ws2, p2, ev("b2", "beta more")).await;

    let (w1s, p1s, w2s) = (ws1.to_string(), p1.to_string(), ws2.to_string());
    let caller = [
        ("ARVINE_WORKSPACE", w1s.clone()),
        ("ARVINE_PANE", p1s.clone()),
    ];

    // 1. Env-only ls lists the caller's workspace, with the hook's author pane.
    let out = arvine(home.path(), &["barn", "ls", "--json"], &caller, &[]).await;
    let v = ls_json(&out);
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["author_pane"], p1);

    // 2. Cross-workspace --workspace from inside ws1/p1 succeeds and shows only ws2.
    let out = arvine(
        home.path(),
        &["barn", "ls", "--workspace", &w2s, "--json"],
        &caller,
        &[],
    )
    .await;
    let v = ls_json(&out);
    assert_eq!(v.as_array().unwrap().len(), 2);
    assert!(v.as_array().unwrap().iter().all(|e| e["author_pane"] == p2));

    // 3. Explicit --workspace with an orphan ARVINE_PANE (no ARVINE_WORKSPACE) still works.
    let orphan = [("ARVINE_PANE", p1s.clone())];
    let out = arvine(
        home.path(),
        &["barn", "ls", "--workspace", &w2s, "--json"],
        &orphan,
        &["ARVINE_WORKSPACE"],
    )
    .await;
    assert_eq!(ls_json(&out).as_array().unwrap().len(), 2);

    // 4. Cross-workspace rm removes one ws2 entry and leaves ws1 untouched.
    let key = ls_json(
        &arvine(
            home.path(),
            &["barn", "ls", "--workspace", &w2s, "--json"],
            &caller,
            &[],
        )
        .await,
    )[0]["key"]
        .as_str()
        .unwrap()
        .to_string();
    let out = arvine(
        home.path(),
        &["barn", "rm", "--workspace", &w2s, &key],
        &caller,
        &[],
    )
    .await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(mgr.lock().unwrap().barn_list(ws2).unwrap().len(), 1);
    assert_eq!(mgr.lock().unwrap().barn_list(ws1).unwrap().len(), 1);

    // 5. Cross-workspace clear empties ws2 only.
    let out = arvine(
        home.path(),
        &["barn", "clear", "--workspace", &w2s],
        &caller,
        &[],
    )
    .await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(mgr.lock().unwrap().barn_list(ws2).unwrap().is_empty());
    assert_eq!(mgr.lock().unwrap().barn_list(ws1).unwrap().len(), 1);

    server.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn barn_cli_end_to_end_roundtrips_flag_like_hook_values() {
    let home = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws1, p1) = {
        let mut guard = mgr.lock().unwrap();
        guard.create_workspace("alpha", PathBuf::from("."))
    };
    let server = IpcServer::start(home.path(), mgr.clone()).await.unwrap();
    let client = IpcClient::from_home(home.path()).unwrap();
    post(
        &client,
        ws1,
        p1,
        ev("c1", "cargo test --workspace --all-targets"),
    )
    .await;

    let out = arvine(
        home.path(),
        &["barn", "ls", "--workspace", &ws1.to_string(), "--json"],
        &[],
        &["ARVINE_WORKSPACE", "ARVINE_PANE"],
    )
    .await;
    let v = ls_json(&out);
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert!(v[0]["value"]
        .as_str()
        .unwrap()
        .contains("cargo test --workspace --all-targets"));

    server.shutdown();
}
