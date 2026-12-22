use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arvine_mux::barn::{MAX_BARN_ENTRIES, MAX_BARN_VALUE_BYTES};
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};
use tempfile::tempdir;

fn setup() -> (WorkspaceManager, u64, u64, u64) {
    let mut mgr = WorkspaceManager::new();
    let (ws, p1) = mgr.create_workspace("w", PathBuf::from("."));
    let p2 = mgr.split_pane(ws, p1, SplitAxis::Horizontal).unwrap();
    (mgr, ws, p1, p2)
}

fn feed_keys(mgr: &WorkspaceManager, ws: u64) -> Vec<String> {
    mgr.barn_list(ws)
        .unwrap()
        .into_iter()
        .filter(|e| e.key.starts_with("feed/"))
        .map(|e| e.key)
        .collect()
}

#[test]
fn posts_visible_entry_attributed_to_pane_and_bumps_revision() {
    let (mut mgr, ws, p1, _) = setup();
    let before = mgr.revision();
    let e = mgr
        .feed_post(ws, p1, r#"{"tool":"Bash"}"#.into())
        .unwrap()
        .expect("posted");
    assert_eq!(e.key, format!("feed/{p1}/0000000001"));
    assert_eq!(e.author_pane, Some(p1));
    assert!(mgr.revision() > before);
    assert_eq!(feed_keys(&mgr, ws), vec![e.key]);
}

#[test]
fn sequences_are_per_pane_and_ordered() {
    let (mut mgr, ws, p1, p2) = setup();
    for _ in 0..3 {
        mgr.feed_post(ws, p1, "a".into()).unwrap();
    }
    mgr.feed_post(ws, p2, "b".into()).unwrap();
    let keys = feed_keys(&mgr, ws);
    assert!(keys.contains(&format!("feed/{p1}/0000000003")));
    assert!(keys.contains(&format!("feed/{p2}/0000000001")));
    assert_eq!(keys.len(), 4);
}

#[test]
fn full_feed_barn_evicts_only_its_oldest_feed_entry() {
    let (mut mgr, ws, p1, p2) = setup();
    for i in 0..MAX_BARN_ENTRIES {
        let pane = if i % 2 == 0 { p1 } else { p2 };
        mgr.feed_post(ws, pane, format!("v{i}")).unwrap();
    }
    assert_eq!(mgr.barn_list(ws).unwrap().len(), MAX_BARN_ENTRIES);
    mgr.feed_post(ws, p1, "new".into())
        .unwrap()
        .expect("posted");
    let list = mgr.barn_list(ws).unwrap();
    assert_eq!(list.len(), MAX_BARN_ENTRIES);
    // first post (p1 seq 1) was the oldest and is gone; the second (p2 seq 1) survives
    assert!(!list
        .iter()
        .any(|e| e.key == format!("feed/{p1}/0000000001")));
    assert!(list
        .iter()
        .any(|e| e.key == format!("feed/{p2}/0000000001")));
    assert!(list.iter().any(|e| e.value == "new"));
}

#[test]
fn feed_flood_evicts_only_the_oldest_entries() {
    let (mut mgr, ws, p1, p2) = setup();
    let mut posted = Vec::new();
    for i in 0..(MAX_BARN_ENTRIES + 5) {
        let pane = if i % 2 == 0 { p1 } else { p2 };
        let e = mgr.feed_post(ws, pane, format!("v{i}")).unwrap().unwrap();
        posted.push((e.order_seq, e.key));
    }
    posted.sort();
    let mut expected: Vec<String> = posted[5..].iter().map(|(_, k)| k.clone()).collect();
    expected.sort();
    let mut got: Vec<String> = mgr
        .barn_list(ws)
        .unwrap()
        .into_iter()
        .map(|e| e.key)
        .collect();
    got.sort();
    assert_eq!(got.len(), MAX_BARN_ENTRIES);
    assert_eq!(got, expected);
}

#[test]
fn unknown_workspace_pane_and_empty_value_are_errors() {
    let (mut mgr, ws, p1, _) = setup();
    let (_, other_pane) = mgr.create_workspace("o", PathBuf::from("."));
    assert!(mgr.feed_post(999, p1, "x".into()).is_err());
    assert!(mgr.feed_post(ws, 999, "x".into()).is_err());
    assert!(mgr.feed_post(ws, other_pane, "x".into()).is_err());
    assert!(mgr.feed_post(ws, p1, "  ".into()).is_err());
    assert!(feed_keys(&mgr, ws).is_empty());
}

#[test]
fn oversized_value_is_capped_like_other_barn_writes() {
    let (mut mgr, ws, p1, _) = setup();
    let e = mgr
        .feed_post(ws, p1, "a".repeat(MAX_BARN_VALUE_BYTES * 2))
        .unwrap()
        .unwrap();
    assert!(e.value.len() <= MAX_BARN_VALUE_BYTES);
}

#[test]
fn feed_posts_never_touch_the_filesystem() {
    let dir = tempdir().unwrap();
    let before = std::env::current_dir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    let (mut mgr, ws, p1, _) = setup();
    for i in 0..(MAX_BARN_ENTRIES + 5) {
        mgr.feed_post(ws, p1, format!("v{i}")).unwrap();
    }
    let n = std::fs::read_dir(dir.path()).unwrap().count();
    std::env::set_current_dir(before).unwrap();
    assert_eq!(n, 0, "feed code path wrote files");
}

#[test]
fn feed_counters_are_not_serialized() {
    let (mut mgr, ws, p1, _) = setup();
    mgr.feed_post(ws, p1, "x".into()).unwrap();
    let json = serde_json::to_string(&mgr).unwrap();
    assert!(!json.contains("feed_seq"));
}

#[tokio::test]
async fn ipc_feed_post_is_listed_and_errors_on_bad_pane() {
    let home = tempdir().unwrap();
    let (mgr, ws, p1, _) = setup();
    let manager = Arc::new(Mutex::new(mgr));
    let _server = IpcServer::start(home.path(), Arc::clone(&manager))
        .await
        .unwrap();
    let client = IpcClient::from_home(home.path()).unwrap();
    let resp = client
        .send(&IpcCommand::FeedPost {
            workspace_id: ws,
            pane_id: p1,
            value: r#"{"tool":"Bash"}"#.into(),
        })
        .await
        .unwrap();
    assert!(matches!(resp, IpcResponse::BarnEntry { .. }), "{resp:?}");
    let listed = client
        .send(&IpcCommand::BarnList { workspace_id: ws })
        .await
        .unwrap();
    match listed {
        IpcResponse::BarnEntries { entries } => {
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].author_pane, Some(p1));
        }
        other => panic!("{other:?}"),
    }
    assert!(client
        .send(&IpcCommand::FeedPost {
            workspace_id: ws,
            pane_id: 999,
            value: "x".into()
        })
        .await
        .is_err());
}

fn ev(id: Option<&str>, outcome: &str) -> String {
    match id {
        Some(id) => format!(
            r#"{{"tool":"Bash","summary":"s","outcome":"{outcome}","at_ms":1,"id":"{id}"}}"#
        ),
        None => format!(r#"{{"tool":"Bash","summary":"s","outcome":"{outcome}","at_ms":1}}"#),
    }
}

fn outcomes(mgr: &WorkspaceManager, ws: u64) -> Vec<String> {
    mgr.barn_list(ws)
        .unwrap()
        .into_iter()
        .filter(|e| e.key.starts_with("feed/"))
        .map(|e| {
            let v: serde_json::Value = serde_json::from_str(&e.value).unwrap();
            v["outcome"].as_str().unwrap().to_string()
        })
        .collect()
}

#[test]
fn post_collapses_into_the_pre_row_with_same_id() {
    let (mut mgr, ws, p1, _) = setup();
    let first = mgr
        .feed_post(ws, p1, ev(Some("t1"), "requested"))
        .unwrap()
        .unwrap();
    let rev = mgr.revision();
    let second = mgr
        .feed_post(ws, p1, ev(Some("t1"), "ok"))
        .unwrap()
        .unwrap();
    assert_eq!(second.key, first.key);
    assert_eq!(second.revision, first.revision + 1);
    assert!(mgr.revision() > rev);
    assert_eq!(feed_keys(&mgr, ws).len(), 1);
    assert_eq!(outcomes(&mgr, ws), ["ok"]);
}

#[test]
fn failed_overwrites_requested_and_late_requested_is_ignored() {
    let (mut mgr, ws, p1, _) = setup();
    mgr.feed_post(ws, p1, ev(Some("a"), "requested")).unwrap();
    mgr.feed_post(ws, p1, ev(Some("a"), "failed")).unwrap();
    mgr.feed_post(ws, p1, ev(Some("a"), "requested")).unwrap();
    assert_eq!(outcomes(&mgr, ws), ["failed"]);
    mgr.feed_post(ws, p1, ev(Some("b"), "ok")).unwrap();
    mgr.feed_post(ws, p1, ev(Some("b"), "requested")).unwrap();
    assert_eq!(outcomes(&mgr, ws), ["failed", "ok"]);
    assert_eq!(feed_keys(&mgr, ws).len(), 2);
}

#[test]
fn same_id_on_different_panes_stays_separate() {
    let (mut mgr, ws, p1, p2) = setup();
    mgr.feed_post(ws, p1, ev(Some("t"), "requested")).unwrap();
    mgr.feed_post(ws, p2, ev(Some("t"), "requested")).unwrap();
    assert_eq!(feed_keys(&mgr, ws).len(), 2);
}

#[test]
fn events_without_an_id_never_collapse() {
    let (mut mgr, ws, p1, _) = setup();
    mgr.feed_post(ws, p1, ev(None, "requested")).unwrap();
    mgr.feed_post(ws, p1, ev(None, "ok")).unwrap();
    mgr.feed_post(ws, p1, "not json".into()).unwrap();
    mgr.feed_post(ws, p1, "not json".into()).unwrap();
    assert_eq!(feed_keys(&mgr, ws).len(), 4);
}

#[test]
fn id_reuse_after_eviction_adds_a_new_row() {
    let (mut mgr, ws, p1, _) = setup();
    mgr.feed_post(ws, p1, ev(Some("old"), "requested")).unwrap();
    for i in 0..MAX_BARN_ENTRIES {
        mgr.feed_post(ws, p1, ev(Some(&format!("n{i}")), "ok"))
            .unwrap();
    }
    assert!(!outcomes(&mgr, ws).is_empty());
    let n = feed_keys(&mgr, ws).len();
    mgr.feed_post(ws, p1, ev(Some("old"), "ok")).unwrap();
    assert_eq!(feed_keys(&mgr, ws).len(), n.min(MAX_BARN_ENTRIES));
    assert!(outcomes(&mgr, ws).iter().all(|o| o == "ok"));
    assert_eq!(outcomes(&mgr, ws).len(), MAX_BARN_ENTRIES);
}

#[tokio::test]
async fn ipc_pre_then_post_yields_one_row() {
    let home = tempdir().unwrap();
    let (mgr, ws, p1, _) = setup();
    let manager = Arc::new(Mutex::new(mgr));
    let _server = IpcServer::start(home.path(), Arc::clone(&manager))
        .await
        .unwrap();
    let client = IpcClient::from_home(home.path()).unwrap();
    for outcome in ["requested", "ok"] {
        client
            .send(&IpcCommand::FeedPost {
                workspace_id: ws,
                pane_id: p1,
                value: ev(Some("c1"), outcome),
            })
            .await
            .unwrap();
    }
    match client
        .send(&IpcCommand::BarnList { workspace_id: ws })
        .await
        .unwrap()
    {
        IpcResponse::BarnEntries { entries } => {
            assert_eq!(entries.len(), 1);
            assert!(entries[0].value.contains(r#""outcome":"ok""#));
            assert_eq!(entries[0].revision, 2);
        }
        other => panic!("{other:?}"),
    }
}
