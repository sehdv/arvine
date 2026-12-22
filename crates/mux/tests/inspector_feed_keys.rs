//! Feed posts must never overwrite an entry that belongs to a different call.
use arvine_mux::workspace::WorkspaceManager;
use std::path::PathBuf;

fn ev(id: &str, outcome: &str) -> String {
    format!(r#"{{"tool":"Bash","summary":"s","outcome":"{outcome}","at_ms":1,"id":"{id}"}}"#)
}

#[test]
fn feed_post_never_overwrites_a_different_call() {
    let mut mgr = WorkspaceManager::new();
    let (ws, p) = mgr.create_workspace("w", PathBuf::from("."));
    let a = mgr.feed_post(ws, p, ev("a", "requested")).unwrap().unwrap();
    let b = mgr.feed_post(ws, p, ev("b", "requested")).unwrap().unwrap();
    assert_ne!(a.key, b.key);
    assert_eq!(mgr.barn_list(ws).unwrap().len(), 2);

    let a2 = mgr.feed_post(ws, p, ev("a", "ok")).unwrap().unwrap();
    assert_eq!(a2.key, a.key);
    assert!(a2.revision > a.revision);
    assert!(a2.value.contains(r#""outcome":"ok""#));
    assert_eq!(mgr.barn_list(ws).unwrap().len(), 2);
    let b_now = mgr.barn_get(ws, &b.key).unwrap().unwrap();
    assert_eq!(b_now, b);
}
