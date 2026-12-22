//! Feed keys (`feed/<pane>/<seq>`) are the key format of hook posts: strictly increasing per pane,
//! never colliding across panes, evicted oldest first when the Barn is full.
use std::path::PathBuf;

use arvine_mux::barn::MAX_BARN_ENTRIES;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

fn setup() -> (WorkspaceManager, u64, u64) {
    let mut mgr = WorkspaceManager::new();
    let (ws, p) = mgr.create_workspace("w", PathBuf::from("."));
    (mgr, ws, p)
}

#[test]
fn feed_keys_increase_per_pane_and_never_collide_across_panes() {
    let (mut mgr, ws, p) = setup();
    let q = mgr.split_pane(ws, p, SplitAxis::Horizontal).unwrap();
    let mut keys = Vec::new();
    for i in 0..3 {
        for pane in [p, q] {
            let e = mgr
                .feed_post(ws, pane, format!(r#"{{"tool":"T{i}"}}"#))
                .unwrap()
                .unwrap();
            assert_eq!(e.key, format!("feed/{pane}/{:010}", i + 1));
            keys.push(e.key);
        }
    }
    let mut dedup = keys.clone();
    dedup.sort();
    dedup.dedup();
    assert_eq!(dedup.len(), keys.len());
    assert_eq!(mgr.barn_list(ws).unwrap().len(), keys.len());
}

#[test]
fn flooding_keeps_the_cap_and_evicts_oldest_first() {
    let (mut mgr, ws, p) = setup();
    let total = MAX_BARN_ENTRIES + 50;
    for i in 0..total {
        mgr.feed_post(ws, p, format!(r#"{{"tool":"T{i}"}}"#))
            .unwrap();
    }
    let list = mgr.barn_list(ws).unwrap();
    assert_eq!(list.len(), MAX_BARN_ENTRIES);
    for n in 1..=total {
        let present = list.iter().any(|e| e.key == format!("feed/{p}/{n:010}"));
        assert_eq!(present, n > 50, "seq {n}");
    }
}

#[test]
fn counter_is_rederived_from_existing_keys_after_a_serde_round_trip() {
    let (mut mgr, ws, p) = setup();
    for _ in 0..3 {
        mgr.feed_post(ws, p, r#"{"tool":"B"}"#.into()).unwrap();
    }
    let json = serde_json::to_string(&mgr).unwrap();
    let mut back: WorkspaceManager = serde_json::from_str(&json).unwrap();
    let e = back
        .feed_post(ws, p, r#"{"tool":"B"}"#.into())
        .unwrap()
        .unwrap();
    assert_eq!(e.key, format!("feed/{p}/{:010}", 4));
    assert_eq!(back.barn_list(ws).unwrap().len(), 4);
}
