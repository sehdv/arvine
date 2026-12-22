use std::sync::{Arc, Mutex};

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};
use tempfile::{tempdir, TempDir};

async fn rig() -> (
    TempDir,
    Arc<Mutex<WorkspaceManager>>,
    IpcServer,
    IpcClient,
    WorkspaceId,
    PaneId,
) {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws, p1) = mgr
        .lock()
        .unwrap()
        .create_workspace("w", dir.path().to_path_buf());
    let server = IpcServer::start(dir.path(), mgr.clone()).await.unwrap();
    let client = IpcClient::from_home(dir.path()).unwrap();
    (dir, mgr, server, client, ws, p1)
}

fn wake(mgr: &Arc<Mutex<WorkspaceManager>>, ws: WorkspaceId, pane: PaneId) -> bool {
    let m = mgr.lock().unwrap();
    m.workspaces()
        .iter()
        .find(|w| w.id == ws)
        .and_then(|w| w.panes.get(&pane))
        .map(|p| p.wake_on_mail)
        .unwrap()
}

#[tokio::test]
async fn pane_wake_toggles_without_pane_io() {
    let (_d, mgr, _s, client, ws, p1) = rig().await;
    for (w, on) in [(Some(ws), true), (None, false), (None, true)] {
        let resp = client
            .send(&IpcCommand::PaneWake {
                workspace_id: w,
                pane_id: p1,
                on,
            })
            .await
            .unwrap();
        assert!(matches!(resp, IpcResponse::Ok));
        assert_eq!(wake(&mgr, ws, p1), on);
    }
}

#[tokio::test]
async fn pane_wake_rejects_unknown_targets() {
    let (_d, mgr, _s, client, ws, p1) = rig().await;
    let bad = |w, pane| IpcCommand::PaneWake {
        workspace_id: w,
        pane_id: pane,
        on: true,
    };
    let err = client.send(&bad(Some(ws), 999)).await.unwrap_err();
    assert!(err.contains("not found"), "{err}");
    assert!(client.send(&bad(Some(9999), p1)).await.is_err());
    assert!(!wake(&mgr, ws, p1));
}
