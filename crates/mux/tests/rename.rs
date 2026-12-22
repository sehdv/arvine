use std::sync::{Arc, Mutex};
use std::time::Duration;

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcServer};
use arvine_mux::workspace::{clean_workspace_name, WorkspaceManager, MAX_WORKSPACE_NAME_CHARS};
use tempfile::tempdir;
use tokio::time::timeout;

#[test]
fn rename_changes_the_name_and_bumps_the_revision() {
    let mut m = WorkspaceManager::new();
    let (ws, _) = m.create_workspace("old", std::env::temp_dir());
    let rev = m.revision();
    assert_eq!(m.rename_workspace(ws, "  fresh  ").unwrap(), "fresh");
    assert_eq!(m.workspace(ws).unwrap().name, "fresh");
    assert_eq!(m.revision(), rev + 1);
}

#[test]
fn rename_to_same_name_is_a_quiet_ok() {
    let mut m = WorkspaceManager::new();
    let (ws, _) = m.create_workspace("same", std::env::temp_dir());
    let rev = m.revision();
    assert!(m.rename_workspace(ws, "same").is_ok());
    assert_eq!(m.revision(), rev);
}

#[test]
fn bad_id_and_blank_names_are_rejected_without_a_bump() {
    let mut m = WorkspaceManager::new();
    let (ws, _) = m.create_workspace("keep", std::env::temp_dir());
    let rev = m.revision();
    assert!(m.rename_workspace(ws + 7, "x").is_err());
    for blank in ["", "   ", "\t\n"] {
        assert!(m.rename_workspace(ws, blank).is_err(), "{blank:?}");
    }
    assert_eq!(m.workspace(ws).unwrap().name, "keep");
    assert_eq!(m.revision(), rev);
}

#[test]
fn long_names_are_capped_on_char_boundaries() {
    let long = "é".repeat(MAX_WORKSPACE_NAME_CHARS + 10);
    let clean = clean_workspace_name(&long).unwrap();
    assert_eq!(clean.chars().count(), MAX_WORKSPACE_NAME_CHARS);
    let padded = format!("{}   tail", "a".repeat(MAX_WORKSPACE_NAME_CHARS - 1));
    assert_eq!(
        clean_workspace_name(&padded).unwrap().len(),
        MAX_WORKSPACE_NAME_CHARS - 1
    );
}

#[tokio::test]
async fn rename_fires_the_wake_signal() {
    let mut m = WorkspaceManager::new();
    let (ws, _) = m.create_workspace("a", std::env::temp_dir());
    let wake = m.wake();
    // Drain the wake left by create_workspace.
    let _ = timeout(Duration::from_millis(100), wake.notified()).await;
    assert!(timeout(Duration::from_millis(150), wake.notified())
        .await
        .is_err());
    m.rename_workspace(ws, "b").unwrap();
    assert!(timeout(Duration::from_secs(5), wake.notified())
        .await
        .is_ok());
}

#[tokio::test]
async fn ipc_rename_round_trip_and_errors() {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let ws = mgr
        .lock()
        .unwrap()
        .create_workspace("a", dir.path().to_path_buf())
        .0;
    let _server = IpcServer::start(dir.path(), mgr.clone()).await.unwrap();
    let client = IpcClient::from_home(dir.path()).unwrap();
    client
        .send(&IpcCommand::RenameWorkspace {
            workspace_id: ws,
            name: "renamed".into(),
        })
        .await
        .unwrap();
    assert_eq!(mgr.lock().unwrap().workspace(ws).unwrap().name, "renamed");
    assert!(client
        .send(&IpcCommand::RenameWorkspace {
            workspace_id: ws,
            name: " ".into(),
        })
        .await
        .is_err());
    assert!(client
        .send(&IpcCommand::RenameWorkspace {
            workspace_id: ws + 5,
            name: "x".into(),
        })
        .await
        .is_err());
}
