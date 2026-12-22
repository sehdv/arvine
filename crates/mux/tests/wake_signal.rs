use std::time::Duration;

use arvine_mux::wake::Wake;
use arvine_mux::workspace::WorkspaceManager;
use tokio::time::timeout;

const SHORT: Duration = Duration::from_millis(150);
const LONG: Duration = Duration::from_secs(5);

#[tokio::test]
async fn silent_when_nothing_happens() {
    let mgr = WorkspaceManager::new();
    assert!(timeout(SHORT, mgr.wake().notified()).await.is_err());
}

#[tokio::test]
async fn fires_on_mux_change_and_not_on_reads() {
    let mut mgr = WorkspaceManager::new();
    let wake = mgr.wake();
    let _ = mgr.workspaces();
    assert!(timeout(SHORT, wake.notified()).await.is_err());
    mgr.create_workspace("a", std::env::temp_dir());
    assert!(timeout(LONG, wake.notified()).await.is_ok());
}

#[tokio::test]
async fn burst_coalesces_into_one_wake() {
    let wake = Wake::new();
    for _ in 0..100 {
        wake.notify();
    }
    assert!(timeout(LONG, wake.notified()).await.is_ok());
    assert!(timeout(SHORT, wake.notified()).await.is_err());
}

#[tokio::test]
async fn notify_from_another_thread_wakes_waiter() {
    let wake = Wake::new();
    let w = wake.clone();
    std::thread::spawn(move || w.notify());
    assert!(timeout(LONG, wake.notified()).await.is_ok());
}
