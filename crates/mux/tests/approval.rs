use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use arvine_mux::approval::{Approvals, Decision};

const T: Duration = Duration::from_secs(5);

async fn wait_pending(a: &Approvals, n: usize) {
    for _ in 0..200 {
        if a.pending().len() == n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("pending never reached {n}");
}

fn spawn_req(
    a: &Arc<Approvals>,
    entry: &'static str,
    cmd: &'static str,
) -> tokio::task::JoinHandle<Decision> {
    let a = a.clone();
    tokio::spawn(async move { a.request(1, 2, entry, cmd, T).await })
}

#[tokio::test]
async fn queue_is_oldest_first() {
    let a = Approvals::new();
    let h1 = spawn_req(&a, "claude", "claude one");
    wait_pending(&a, 1).await;
    let h2 = spawn_req(&a, "codex", "codex two");
    wait_pending(&a, 2).await;
    let p = a.pending();
    assert_eq!(p[0].command, "claude one");
    assert_eq!(p[1].entry, "codex");
    assert_eq!((p[0].workspace, p[0].pane), (1, 2));
    a.answer(p[0].id, Decision::Deny);
    a.answer(p[1].id, Decision::AllowOnce);
    assert_eq!(h1.await.unwrap(), Decision::Deny);
    assert_eq!(h2.await.unwrap(), Decision::AllowOnce);
    assert!(a.pending().is_empty());
}

#[tokio::test]
async fn allow_once_does_not_grant() {
    let a = Approvals::new();
    let h = spawn_req(&a, "claude", "claude");
    wait_pending(&a, 1).await;
    a.answer(a.pending()[0].id, Decision::AllowOnce);
    assert_eq!(h.await.unwrap(), Decision::AllowOnce);
    let h = spawn_req(&a, "claude", "claude");
    wait_pending(&a, 1).await;
    a.answer(a.pending()[0].id, Decision::Deny);
    assert_eq!(h.await.unwrap(), Decision::Deny);
}

#[tokio::test]
async fn allow_session_grants_and_skips_queue() {
    let a = Approvals::new();
    let h = spawn_req(&a, "claude", "claude");
    wait_pending(&a, 1).await;
    a.answer(a.pending()[0].id, Decision::AllowSession);
    assert_eq!(h.await.unwrap(), Decision::AllowSession);
    let d = a
        .request(1, 2, "claude", "claude again", Duration::from_millis(50))
        .await;
    assert_eq!(d, Decision::AllowSession);
    assert!(a.pending().is_empty());
    // another entry is not granted
    let d = a
        .request(1, 2, "codex", "codex", Duration::from_millis(30))
        .await;
    assert_eq!(d, Decision::Deny);
}

#[tokio::test]
async fn session_answer_resolves_same_entry_only() {
    let a = Approvals::new();
    let h1 = spawn_req(&a, "claude", "claude a");
    wait_pending(&a, 1).await;
    let h2 = spawn_req(&a, "claude", "claude b");
    wait_pending(&a, 2).await;
    let h3 = spawn_req(&a, "codex", "codex");
    wait_pending(&a, 3).await;
    a.answer(a.pending()[0].id, Decision::AllowSession);
    assert_eq!(h1.await.unwrap(), Decision::AllowSession);
    assert_eq!(h2.await.unwrap(), Decision::AllowSession);
    assert_eq!(a.pending().len(), 1);
    assert_eq!(a.pending()[0].entry, "codex");
    a.answer(a.pending()[0].id, Decision::Deny);
    assert_eq!(h3.await.unwrap(), Decision::Deny);
}

#[tokio::test]
async fn timeout_denies_and_empties_queue() {
    let a = Approvals::new();
    let d = a
        .request(1, 2, "claude", "claude", Duration::from_millis(40))
        .await;
    assert_eq!(d, Decision::Deny);
    assert!(a.pending().is_empty());
}

#[tokio::test]
async fn cancelled_waiter_is_removed() {
    let a = Approvals::new();
    let h = spawn_req(&a, "claude", "claude");
    wait_pending(&a, 1).await;
    h.abort();
    wait_pending(&a, 0).await;
}

#[tokio::test]
async fn unknown_id_is_noop() {
    let a = Approvals::new();
    a.answer(99, Decision::AllowSession);
    let d = a
        .request(1, 2, "claude", "claude", Duration::from_millis(30))
        .await;
    assert_eq!(d, Decision::Deny, "unknown id must not create a grant");
}

#[tokio::test]
async fn command_is_flattened_and_cut() {
    let a = Approvals::new();
    let long = "x".repeat(500);
    let a2 = a.clone();
    let h = tokio::spawn(async move {
        a2.request(1, 2, "claude", &format!("a\nb\x1b[31m\t{long}"), T)
            .await
    });
    wait_pending(&a, 1).await;
    let c = a.pending()[0].command.clone();
    assert_eq!(c.chars().count(), 400);
    assert!(c.starts_with("a b [31m x"));
    assert!(!c.chars().any(|ch| ch.is_control()));
    a.answer(a.pending()[0].id, Decision::Deny);
    h.await.unwrap();
}

#[tokio::test]
async fn notify_fires_when_queue_gains_item() {
    let a = Approvals::new();
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    a.set_notify(Arc::new(move || {
        n2.fetch_add(1, Ordering::SeqCst);
    }));
    let h = spawn_req(&a, "claude", "claude");
    wait_pending(&a, 1).await;
    assert_eq!(n.load(Ordering::SeqCst), 1);
    a.answer(a.pending()[0].id, Decision::Deny);
    h.await.unwrap();
}
