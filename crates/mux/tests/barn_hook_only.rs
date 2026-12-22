use std::path::PathBuf;

use arvine_mux::barn::MAX_BARN_ENTRIES;
use arvine_mux::ipc::IpcCommand;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

fn setup() -> (WorkspaceManager, u64, u64, u64) {
    let mut mgr = WorkspaceManager::new();
    let (ws, p1) = mgr.create_workspace("w", PathBuf::from("."));
    let p2 = mgr.split_pane(ws, p1, SplitAxis::Horizontal).unwrap();
    (mgr, ws, p1, p2)
}

#[test]
fn barn_entry_json_has_no_pinned_field() {
    let (mut mgr, ws, p1, _) = setup();
    let e = mgr
        .feed_post(ws, p1, r#"{"tool":"Bash"}"#.into())
        .unwrap()
        .expect("posted");
    let got = mgr.barn_get(ws, &e.key).unwrap().expect("entry");
    let v = serde_json::to_value(&got).unwrap();
    let obj = v.as_object().unwrap();
    assert!(!obj.contains_key("pinned"), "{v}");
    for k in ["key", "value", "author_pane", "revision"] {
        assert!(obj.contains_key(k), "missing {k}: {v}");
    }
}

#[test]
fn ipc_has_no_barn_set_command() {
    let r = serde_json::from_str::<IpcCommand>(
        r#"{"cmd":"barn_set","workspace_id":1,"key":"k","value":"v","author_pane":null,"pinned":false}"#,
    );
    assert!(r.is_err());
}

#[test]
fn full_barn_evicts_the_oldest_entry_first() {
    let (mut mgr, ws, p1, _) = setup();
    for i in 0..MAX_BARN_ENTRIES {
        mgr.feed_post(ws, p1, format!("v{i}")).unwrap();
    }
    let newest = mgr
        .feed_post(ws, p1, "new".into())
        .unwrap()
        .expect("posted")
        .key;
    let list = mgr.barn_list(ws).unwrap();
    assert_eq!(list.len(), MAX_BARN_ENTRIES);
    assert!(!list
        .iter()
        .any(|e| e.key == format!("feed/{p1}/0000000001")));
    assert!(list.iter().any(|e| e.key == newest));
}

#[test]
fn barn_delete_and_clear_still_work() {
    let (mut mgr, ws, p1, _) = setup();
    let keys: Vec<String> = (0..3)
        .map(|i| {
            mgr.feed_post(ws, p1, format!("v{i}"))
                .unwrap()
                .expect("posted")
                .key
        })
        .collect();
    assert!(mgr.barn_delete(ws, &keys[0]).unwrap());
    assert_eq!(mgr.barn_list(ws).unwrap().len(), 2);
    assert!(!mgr.barn_delete(ws, "no/such/key").unwrap());
    assert_eq!(mgr.barn_clear(ws).unwrap(), 2);
    assert!(mgr.barn_list(ws).unwrap().is_empty());
}

#[test]
fn barn_list_orders_by_key_without_pins() {
    let (mut mgr, ws, p1, p2) = setup();
    for pane in [p2, p1, p2, p1] {
        mgr.feed_post(ws, pane, "x".into()).unwrap();
    }
    let keys: Vec<String> = mgr
        .barn_list(ws)
        .unwrap()
        .into_iter()
        .map(|e| e.key)
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys.len(), 4);
    assert_eq!(keys, sorted);
}
