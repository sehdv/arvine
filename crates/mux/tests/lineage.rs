use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::workspace::{AgentLimits, PaneState, SplitAxis, WorkspaceManager};
use tempfile::tempdir;

const H: SplitAxis = SplitAxis::Horizontal;

fn setup() -> (WorkspaceManager, u64, u64) {
    let mut mgr = WorkspaceManager::new();
    let (ws, root) = mgr.create_workspace("ws", PathBuf::from("."));
    (mgr, ws, root)
}

fn spawned_by(mgr: &WorkspaceManager, ws: u64, pane: u64) -> Option<u64> {
    mgr.workspace(ws).unwrap().panes[&pane].spawned_by
}

fn agent(mgr: &mut WorkspaceManager, ws: u64, caller: u64) -> u64 {
    mgr.split_pane_for_agent(ws, caller, H, AgentLimits::DEFAULT)
        .unwrap()
}

#[test]
fn human_panes_have_no_spawner() {
    let (mut mgr, ws, root) = setup();
    let p = mgr.split_pane(ws, root, H).unwrap();
    assert_eq!(spawned_by(&mgr, ws, root), None);
    assert_eq!(spawned_by(&mgr, ws, p), None);
    assert_eq!(mgr.agent_pane_count(ws), 0);
}

#[test]
fn agent_split_records_the_caller() {
    let (mut mgr, ws, root) = setup();
    let a = agent(&mut mgr, ws, root);
    assert_eq!(spawned_by(&mgr, ws, a), Some(root));
    assert_eq!(mgr.agent_pane_count(ws), 1);
    assert_eq!(mgr.spawn_depth(ws, a), 1);
    assert_eq!(mgr.spawn_depth(ws, root), 0);
    assert_eq!(mgr.spawn_depth(ws + 100, a), 0);
}

#[test]
fn is_descendant_rules() {
    let (mut mgr, ws, root) = setup();
    let a = agent(&mut mgr, ws, root);
    let b = agent(&mut mgr, ws, root);
    let g = agent(&mut mgr, ws, a);
    assert!(mgr.is_descendant(ws, root, a));
    assert!(mgr.is_descendant(ws, root, g));
    assert!(mgr.is_descendant(ws, a, g));
    assert!(!mgr.is_descendant(ws, root, root));
    assert!(!mgr.is_descendant(ws, a, b), "sibling");
    assert!(
        !mgr.is_descendant(ws, a, root),
        "ancestor is not a descendant"
    );
    assert!(!mgr.is_descendant(ws, root, 9999));
    assert!(!mgr.is_descendant(ws, 9999, a));
    assert!(!mgr.is_descendant(ws + 100, root, a));
    let (ws2, root2) = mgr.create_workspace("other", PathBuf::from("."));
    assert!(
        !mgr.is_descendant(ws2, root2, a),
        "pane of another workspace"
    );
    assert!(!mgr.is_descendant(ws2, root, a));
}

#[test]
fn close_for_agent_closes_a_descendant() {
    let (mut mgr, ws, root) = setup();
    let a = agent(&mut mgr, ws, root);
    let g = agent(&mut mgr, ws, a);
    mgr.close_pane_for_agent(ws, root, g).unwrap();
    assert!(!mgr.workspace(ws).unwrap().panes.contains_key(&g));
    assert!(mgr.workspace(ws).unwrap().panes.contains_key(&a));
}

#[test]
fn close_for_agent_refuses_non_descendants_and_own_pane() {
    let (mut mgr, ws, root) = setup();
    let human = mgr.split_pane(ws, root, H).unwrap();
    let a = agent(&mut mgr, ws, root);
    let b = agent(&mut mgr, ws, root);
    assert_eq!(
        mgr.close_pane_for_agent(ws, a, b).unwrap_err(),
        format!("pane {b} was not launched by pane {a}")
    );
    assert_eq!(
        mgr.close_pane_for_agent(ws, root, human).unwrap_err(),
        format!("pane {human} was not launched by pane {root}")
    );
    assert_eq!(
        mgr.close_pane_for_agent(ws, a, a).unwrap_err(),
        format!("pane {a} was not launched by pane {a}")
    );
    assert_eq!(
        mgr.close_pane_for_agent(ws, a, root).unwrap_err(),
        format!("pane {root} was not launched by pane {a}")
    );
    for p in [root, human, a, b] {
        assert!(mgr.workspace(ws).unwrap().panes.contains_key(&p));
    }
}

#[test]
fn closing_a_middle_pane_reparents_its_child() {
    let (mut mgr, ws, root) = setup();
    let mid = agent(&mut mgr, ws, root);
    let leaf = agent(&mut mgr, ws, mid);
    mgr.close_pane_for_agent(ws, root, mid).unwrap();
    assert_eq!(spawned_by(&mgr, ws, leaf), Some(root));
    assert!(mgr.is_descendant(ws, root, leaf));
    assert_eq!(mgr.spawn_depth(ws, leaf), 1);
}

#[test]
fn closing_a_human_pane_reparents_its_child_to_none() {
    let (mut mgr, ws, root) = setup();
    let human = mgr.split_pane(ws, root, H).unwrap();
    let child = agent(&mut mgr, ws, human);
    mgr.close_pane(ws, human).unwrap();
    assert_eq!(spawned_by(&mgr, ws, child), None);
}

#[test]
fn plain_close_pane_still_works_for_human_panes() {
    let (mut mgr, ws, root) = setup();
    let p = mgr.split_pane(ws, root, H).unwrap();
    mgr.close_pane(ws, p).unwrap();
    assert!(!mgr.workspace(ws).unwrap().panes.contains_key(&p));
}

#[test]
fn default_pane_limit_is_eight() {
    let (mut mgr, ws, root) = setup();
    for _ in 0..8 {
        agent(&mut mgr, ws, root);
    }
    let e = mgr
        .split_pane_for_agent(ws, root, H, AgentLimits::DEFAULT)
        .unwrap_err();
    assert_eq!(e, "agent pane limit reached (8)");
    assert_eq!(mgr.agent_pane_count(ws), 8);
}

#[test]
fn default_depth_limit_is_three() {
    let (mut mgr, ws, root) = setup();
    let a = agent(&mut mgr, ws, root);
    let b = agent(&mut mgr, ws, a);
    let c = agent(&mut mgr, ws, b);
    let e = mgr
        .split_pane_for_agent(ws, c, H, AgentLimits::DEFAULT)
        .unwrap_err();
    assert_eq!(e, "agent spawn depth limit reached (3)");
}

#[test]
fn custom_limits_are_respected() {
    let (mut mgr, ws, root) = setup();
    let l = AgentLimits {
        max_panes: 2,
        max_depth: 5,
    };
    mgr.split_pane_for_agent(ws, root, H, l).unwrap();
    mgr.split_pane_for_agent(ws, root, H, l).unwrap();
    assert_eq!(
        mgr.split_pane_for_agent(ws, root, H, l).unwrap_err(),
        "agent pane limit reached (2)"
    );
    let (mut mgr, ws, root) = setup();
    let l = AgentLimits {
        max_panes: 8,
        max_depth: 1,
    };
    let a = mgr.split_pane_for_agent(ws, root, H, l).unwrap();
    assert_eq!(
        mgr.split_pane_for_agent(ws, a, H, l).unwrap_err(),
        "agent spawn depth limit reached (1)"
    );
}

#[test]
fn limits_above_the_ceiling_are_clamped() {
    assert_eq!(AgentLimits::DEFAULT.max_panes, 8);
    assert_eq!(AgentLimits::DEFAULT.max_depth, 3);
    assert_eq!(AgentLimits::CEILING.max_panes, 32);
    assert_eq!(AgentLimits::CEILING.max_depth, 6);
    let big = AgentLimits {
        max_panes: 1000,
        max_depth: 1000,
    };
    assert_eq!(big.clamped(), AgentLimits::CEILING);
    let zero = AgentLimits {
        max_panes: 0,
        max_depth: 0,
    };
    assert_eq!(
        zero.clamped(),
        AgentLimits {
            max_panes: 1,
            max_depth: 1
        }
    );

    let (mut mgr, ws, root) = setup();
    // Binary fan-out: the i-th new pane is spawned by pane i/2, so depth stays at most 5 (< 6).
    let mut all = vec![root];
    for i in 0..32 {
        let new = mgr
            .split_pane_for_agent(ws, all[i / 2], H, big)
            .unwrap_or_else(|e| panic!("split {i}: {e}"));
        all.push(new);
    }
    assert_eq!(mgr.agent_pane_count(ws), 32);
    assert_eq!(
        mgr.split_pane_for_agent(ws, root, H, big).unwrap_err(),
        "agent pane limit reached (32)"
    );
}

#[test]
fn vertical_stack_limit_still_surfaces() {
    let (mut mgr, ws, root) = setup();
    let v = SplitAxis::Vertical;
    mgr.split_pane_for_agent(ws, root, v, AgentLimits::DEFAULT)
        .unwrap();
    mgr.split_pane_for_agent(ws, root, v, AgentLimits::DEFAULT)
        .unwrap();
    let e = mgr
        .split_pane_for_agent(ws, root, v, AgentLimits::DEFAULT)
        .unwrap_err();
    assert!(e.contains("cannot stack more than"), "{e}");
    assert_eq!(mgr.agent_pane_count(ws), 2);
}

#[test]
fn pane_state_json_without_spawned_by_deserializes() {
    let (mgr, ws, root) = setup();
    let mut v = serde_json::to_value(&mgr.workspace(ws).unwrap().panes[&root]).unwrap();
    v.as_object_mut().unwrap().remove("spawned_by");
    let p: PaneState = serde_json::from_value(v).unwrap();
    assert_eq!(p.spawned_by, None);
}

#[test]
fn old_wire_json_without_new_fields_parses() {
    let c: IpcCommand =
        serde_json::from_str(r#"{"cmd":"close_pane","workspace_id":1,"pane_id":2}"#).unwrap();
    assert!(matches!(
        c,
        IpcCommand::ClosePane {
            workspace_id: 1,
            pane_id: 2,
            as_pane: None
        }
    ));
    let c: IpcCommand = serde_json::from_str(
        r#"{"cmd":"split_pane","workspace_id":1,"pane_id":2,"axis":"horizontal"}"#,
    )
    .unwrap();
    assert!(matches!(
        c,
        IpcCommand::SplitPane {
            workspace_id: Some(1),
            pane_id: Some(2),
            limits: None,
            ..
        }
    ));
}

async fn list_spawned_by(client: &IpcClient, ws: u64, pane: u64) -> Option<Option<u64>> {
    match client.send(&IpcCommand::ListWorkspaces).await.unwrap() {
        IpcResponse::Workspaces { workspaces } => workspaces
            .iter()
            .find(|w| w.id == ws)
            .and_then(|w| w.panes.get(&pane))
            .map(|p| p.spawned_by),
        other => panic!("unexpected response: {other:?}"),
    }
}

#[tokio::test]
async fn ipc_agent_split_and_close() {
    let home = tempdir().unwrap();
    let manager = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws, root) = manager
        .lock()
        .unwrap()
        .create_workspace("ws", PathBuf::from("."));
    let server = IpcServer::start(home.path(), Arc::clone(&manager))
        .await
        .unwrap();
    let client = IpcClient::from_home(home.path()).unwrap();

    let split = |pane_id: Option<u64>, limits: Option<AgentLimits>| IpcCommand::SplitPane {
        workspace_id: Some(ws),
        pane_id,
        axis: H,
        limits,
    };

    let child = match client
        .send(&split(Some(root), Some(AgentLimits::DEFAULT)))
        .await
        .unwrap()
    {
        IpcResponse::PaneCreated { pane_id, .. } => pane_id,
        other => panic!("unexpected response: {other:?}"),
    };
    assert_eq!(list_spawned_by(&client, ws, child).await, Some(Some(root)));
    assert_eq!(list_spawned_by(&client, ws, root).await, Some(None));

    let err = client
        .send(&split(None, Some(AgentLimits::DEFAULT)))
        .await
        .unwrap_err();
    assert_eq!(err, "agent-scoped split needs workspace and pane");

    // Plain split (limits None) leaves spawned_by unset.
    let plain = match client.send(&split(Some(root), None)).await.unwrap() {
        IpcResponse::PaneCreated { pane_id, .. } => pane_id,
        other => panic!("unexpected response: {other:?}"),
    };
    assert_eq!(list_spawned_by(&client, ws, plain).await, Some(None));

    // A non-ancestor caller cannot close the pane; the pane remains.
    let close = |pane_id: u64, as_pane: Option<u64>| IpcCommand::ClosePane {
        workspace_id: ws,
        pane_id,
        as_pane,
    };
    let err = client.send(&close(child, Some(plain))).await.unwrap_err();
    assert_eq!(
        err,
        format!("pane {child} was not launched by pane {plain}")
    );
    assert_eq!(list_spawned_by(&client, ws, child).await, Some(Some(root)));

    assert!(matches!(
        client.send(&close(child, Some(root))).await.unwrap(),
        IpcResponse::Ok
    ));
    assert_eq!(list_spawned_by(&client, ws, child).await, None);
    // as_pane None keeps the old unrestricted close.
    assert!(matches!(
        client.send(&close(plain, None)).await.unwrap(),
        IpcResponse::Ok
    ));

    server.shutdown();
}
