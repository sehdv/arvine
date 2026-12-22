use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arvine_mux::barn::{MAX_BARN_ENTRIES, MAX_BARN_VALUE_BYTES};
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};
use tempfile::tempdir;

fn ev(id: &str, outcome: &str) -> String {
    format!(r#"{{"tool":"Bash","summary":"s","outcome":"{outcome}","at_ms":1,"id":"{id}"}}"#)
}

#[test]
fn barn_post_get_list_revision_delete_and_clear_are_workspace_scoped() {
    let mut mgr = WorkspaceManager::new();
    let (ws1, p1) = mgr.create_workspace("alpha", PathBuf::from("."));
    let p2 = mgr.split_pane(ws1, p1, SplitAxis::Horizontal).unwrap();
    let (ws2, other_pane) = mgr.create_workspace("beta", PathBuf::from("."));

    let e1 = mgr
        .feed_post(ws1, p1, ev("a", "requested"))
        .unwrap()
        .unwrap();
    assert_eq!(e1.revision, 1);
    assert_eq!(e1.author_pane, Some(p1));
    let e2 = mgr.feed_post(ws1, p2, ev("b", "ok")).unwrap().unwrap();
    assert_eq!(e2.revision, 1);
    assert_eq!(e2.author_pane, Some(p2));

    let list = mgr.barn_list(ws1).unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].key < list[1].key);

    // Posting the same call id again updates the row and increments revision.
    let updated = mgr.feed_post(ws1, p1, ev("a", "ok")).unwrap().unwrap();
    assert_eq!(updated.key, e1.key);
    assert_eq!(updated.revision, 2);
    assert!(mgr
        .barn_get(ws1, &e1.key)
        .unwrap()
        .unwrap()
        .value
        .contains(r#""outcome":"ok""#));
    assert!(mgr.barn_get(ws2, &e1.key).unwrap().is_none());
    assert!(mgr.barn_list(ws2).unwrap().is_empty());

    // A pane from another workspace and an empty value are rejected.
    assert!(mgr.feed_post(ws1, other_pane, "x".into()).is_err());
    assert!(mgr.feed_post(ws1, p1, "   ".into()).is_err());

    assert!(mgr.barn_delete(ws1, &e1.key).unwrap());
    assert!(!mgr.barn_delete(ws1, &e1.key).unwrap());
    assert_eq!(mgr.barn_clear(ws1).unwrap(), 1);
    assert!(mgr.barn_list(ws1).unwrap().is_empty());
}

#[test]
fn barn_bounds_memory_and_caps_utf8_values() {
    let mut mgr = WorkspaceManager::new();
    let (ws1, p1) = mgr.create_workspace("alpha", PathBuf::from("."));

    for i in 0..(MAX_BARN_ENTRIES + 10) {
        mgr.feed_post(ws1, p1, format!("body-{i}")).unwrap();
    }
    assert_eq!(mgr.barn_list(ws1).unwrap().len(), MAX_BARN_ENTRIES);

    // UTF-8 value capping never panics and stays within the byte limit.
    let huge_val = "🦀".repeat(MAX_BARN_VALUE_BYTES);
    let capped = mgr.feed_post(ws1, p1, huge_val).unwrap().unwrap();
    assert!(capped.value.len() <= MAX_BARN_VALUE_BYTES);
    assert!(std::str::from_utf8(capped.value.as_bytes()).is_ok());
}

#[tokio::test]
async fn ipc_roundtrips_feed_post_list_delete_and_clear() {
    let home = tempdir().unwrap();
    let manager = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws_id, p1) = {
        let mut mgr = manager.lock().unwrap();
        mgr.create_workspace("ws", PathBuf::from("."))
    };

    let server = IpcServer::start(home.path(), Arc::clone(&manager))
        .await
        .unwrap();
    let client = IpcClient::from_home(home.path()).unwrap();

    let key = match client
        .send(&IpcCommand::FeedPost {
            workspace_id: ws_id,
            pane_id: p1,
            value: "ship barn".into(),
        })
        .await
        .unwrap()
    {
        IpcResponse::BarnEntry { entry } => {
            assert_eq!(entry.revision, 1);
            assert_eq!(entry.author_pane, Some(p1));
            entry.key
        }
        other => panic!("unexpected response: {other:?}"),
    };

    match client
        .send(&IpcCommand::BarnList {
            workspace_id: ws_id,
        })
        .await
        .unwrap()
    {
        IpcResponse::BarnEntries { entries } => {
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].value, "ship barn");
        }
        other => panic!("unexpected response: {other:?}"),
    }

    client
        .send(&IpcCommand::BarnDelete {
            workspace_id: ws_id,
            key,
        })
        .await
        .unwrap();

    match client
        .send(&IpcCommand::BarnClear {
            workspace_id: ws_id,
        })
        .await
        .unwrap()
    {
        IpcResponse::BarnCleared { removed } => assert_eq!(removed, 0),
        other => panic!("unexpected response: {other:?}"),
    }

    server.shutdown();
}

#[test]
fn barn_deterministic_simulation_preserves_invariants() {
    let mut state: u64 = 0x5EED_B0A4_D001;
    let mut next_u64 = || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };

    let mut mgr = WorkspaceManager::new();
    let (ws1, p1) = mgr.create_workspace("alpha", PathBuf::from("."));
    let p2 = mgr.split_pane(ws1, p1, SplitAxis::Horizontal).unwrap();
    let (ws2, p3) = mgr.create_workspace("beta", PathBuf::from("."));

    for step in 0..400u64 {
        let ws = if next_u64() % 2 == 0 { ws1 } else { ws2 };
        let pane = if ws == ws1 {
            if next_u64() % 2 == 0 {
                p1
            } else {
                p2
            }
        } else {
            p3
        };
        match next_u64() % 5 {
            0..=2 => {
                let val = format!("step-{step}-payload-{}", next_u64() % 1000);
                let _ = mgr.feed_post(ws, pane, val);
            }
            3 => {
                let keys = mgr.barn_list(ws).unwrap();
                if !keys.is_empty() {
                    let k = &keys[(next_u64() as usize) % keys.len()].key;
                    let _ = mgr.barn_delete(ws, k);
                }
            }
            _ => {
                let _ = mgr.barn_clear(ws);
            }
        }

        for check_ws in [ws1, ws2] {
            let entries = mgr.barn_list(check_ws).unwrap();
            assert!(entries.len() <= MAX_BARN_ENTRIES);
            let keys: Vec<&String> = entries.iter().map(|e| &e.key).collect();
            assert!(
                keys.windows(2).all(|w| w[0] < w[1]),
                "keys not unique and ascending at step {step}"
            );
            for entry in &entries {
                assert!(entry.value.len() <= MAX_BARN_VALUE_BYTES);
                assert!(entry.revision >= 1);
            }
        }
    }
}
