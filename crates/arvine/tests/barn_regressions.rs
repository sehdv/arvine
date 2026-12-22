use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_posts_land_per_workspace_with_hook_author_and_flag_like_values() {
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
    post(
        &client,
        ws1,
        p1,
        ev("a1", "cargo test --workspace --all-targets"),
    )
    .await;
    post(&client, ws2, p2, ev("b1", "beta work")).await;
    post(&client, ws2, p2, ev("b2", "beta more")).await;

    let m = mgr.lock().unwrap();
    let a = m.barn_list(ws1).unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].author_pane, Some(p1));
    assert!(a[0].value.contains("cargo test --workspace --all-targets"));
    let b = m.barn_list(ws2).unwrap();
    assert_eq!(b.len(), 2);
    assert!(b.iter().all(|e| e.author_pane == Some(p2)));
    drop(m);

    let mut m = mgr.lock().unwrap();
    let key = m.barn_list(ws2).unwrap()[0].key.clone();
    assert!(m.barn_delete(ws2, &key).unwrap());
    assert_eq!(m.barn_list(ws2).unwrap().len(), 1);
    assert_eq!(m.barn_clear(ws2).unwrap(), 1);
    assert_eq!(m.barn_list(ws1).unwrap().len(), 1);
    drop(m);

    server.shutdown();
}
