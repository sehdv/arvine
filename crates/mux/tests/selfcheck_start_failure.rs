//! A pane whose program or shell cannot start is not alive, and keeps its notice.

use std::path::PathBuf;

use arvine_mux::ipc::IpcResponse;

use arvine_mux::workspace::{
    MoveTarget, NoticeKind, PaneId, PaneState, SplitAxis, WorkspaceId, WorkspaceManager,
};
use serde_json::Value;

type Tab = (WorkspaceId, [PaneId; 2]);

/// Two tabs of two panes each; the second tab is the active one.
fn two_split_tabs() -> (WorkspaceManager, [Tab; 2]) {
    let mut m = WorkspaceManager::new();
    let tabs = ["back", "front"].map(|name| {
        let (ws, a) = m.create_workspace(name, PathBuf::from("."));
        let b = m.split_pane(ws, a, SplitAxis::Horizontal).expect("split");
        (ws, [a, b])
    });
    (m, tabs)
}

fn json(m: &WorkspaceManager) -> Value {
    serde_json::to_value(m.workspaces()).expect("json")
}

/// The listed pane with this id, from the JSON of the workspace list.
fn pane(list: &Value, ws: WorkspaceId, id: PaneId) -> &Value {
    let tabs = list.as_array().expect("list");
    let tab = tabs.iter().find(|w| w["id"] == ws).expect("tab");
    &tab["panes"][id.to_string()]
}

#[test]
fn only_the_failed_pane_is_not_alive() {
    for tab in 0..2 {
        for side in 0..2 {
            let (mut m, tabs) = two_split_tabs();
            let (ws, panes) = tabs[tab];
            let active = m.active_workspace_id();
            let before = json(&m);
            m.pane_could_not_start(ws, panes[side], "no such program".into())
                .expect("known pane");
            let after = json(&m);
            for (w, ids) in tabs {
                for id in ids {
                    let failed = (w, id) == (ws, panes[side]);
                    let shown = m.workspace(w).expect("tab").panes[&id].alive;
                    assert_eq!(shown, !failed, "tab {w} pane {id}");
                    assert_eq!(pane(&after, w, id)["alive"], Value::Bool(!failed));
                    if !failed {
                        assert_eq!(pane(&after, w, id), pane(&before, w, id));
                    }
                }
            }
            assert_eq!(m.active_workspace_id(), active);
            for w in 0..2 {
                assert_eq!(after[w]["layout"], before[w]["layout"]);
                assert_eq!(after[w]["active_pane"], before[w]["active_pane"]);
            }
        }
    }
}

#[test]
fn the_notice_is_the_one_notify_pane_makes() {
    let earlier = [
        None,
        Some(NoticeKind::Finished),
        Some(NoticeKind::NeedsInput),
    ];
    let whys = [
        "could not start claude: program not found",
        "",
        "line one\nline two",
        "could not start x: permission denied",
    ];
    for kind in earlier {
        for why in whys {
            let (mut m, tabs) = two_split_tabs();
            let (mut plain, _) = two_split_tabs();
            let (ws, [a, _]) = tabs[0];
            for each in [&mut m, &mut plain] {
                if kind.is_some() {
                    each.notify_pane_as(ws, a, None, "earlier".into(), kind)
                        .expect("notify");
                }
            }
            m.pane_could_not_start(ws, a, why.into()).expect("known");
            plain
                .notify_pane(ws, a, Some("could not start".into()), why.into())
                .expect("notify");
            let notice =
                |m: &WorkspaceManager| m.workspace(ws).expect("tab").panes[&a].notification.clone();
            assert!(notice(&m).is_some());
            assert_eq!(notice(&m), notice(&plain), "{kind:?} {why:?}");
            assert_eq!(m.revision(), plain.revision());
        }
    }
}

#[test]
fn an_unknown_tab_or_pane_changes_nothing() {
    let (mut m, tabs) = two_split_tabs();
    let (mut plain, _) = two_split_tabs();
    let (back, [a, _]) = tabs[0];
    let (front, [c, _]) = tabs[1];
    let before = (json(&m), m.revision());
    for (ws, id) in [(999, a), (back, 999), (back, c), (front, a), (999, 999)] {
        let want = plain.notify_pane(ws, id, None, "why".into());
        assert!(want.is_err());
        assert_eq!(m.pane_could_not_start(ws, id, "why".into()), want);
        assert_eq!((json(&m), m.revision()), before, "tab {ws} pane {id}");
    }
}

#[test]
fn a_second_failure_keeps_the_pane_dead_with_the_newer_reason() {
    let (mut m, tabs) = two_split_tabs();
    let (ws, [a, b]) = tabs[0];
    for why in ["first", "second"] {
        m.pane_could_not_start(ws, a, why.into()).expect("known");
    }
    let panes = &m.workspace(ws).expect("tab").panes;
    assert!(!panes[&a].alive);
    assert!(panes[&b].alive);
    let body = panes[&a].notification.as_ref().map(|n| n.body.as_str());
    assert_eq!(body, Some("second"));
}

/// Three tabs with nested splits: one pane, three panes, four panes.
fn deep_tabs() -> (WorkspaceManager, Vec<(WorkspaceId, PaneId)>) {
    use SplitAxis::{Horizontal as H, Vertical as V};
    let mut m = WorkspaceManager::new();
    let mut all = Vec::new();
    for splits in [&[][..], &[H, V], &[V, V, H]] {
        let (ws, mut last) = m.create_workspace("tab", PathBuf::from("."));
        all.push((ws, last));
        for &axis in splits {
            last = m.split_pane(ws, last, axis).expect("split");
            all.push((ws, last));
        }
    }
    (m, all)
}

#[test]
fn failing_any_pane_changes_only_its_alive_and_notice() {
    let whys = [
        "a\r\nb".to_string(),
        "nul \0 tab \t".to_string(),
        "C:\\Program Files\\\u{e9}\u{4e2d}\u{1f980}".to_string(),
        "x".repeat(100_000),
    ];
    let mut cases = 0;
    for why in &whys {
        for i in 0..deep_tabs().1.len() {
            let (mut m, all) = deep_tabs();
            let (mut plain, _) = deep_tabs();
            let (ws, id) = all[i];
            m.pane_could_not_start(ws, id, why.clone()).expect("known");
            plain
                .notify_pane(ws, id, Some("could not start".into()), why.clone())
                .expect("notify");
            let mut want = json(&plain);
            let tabs = want.as_array_mut().expect("list");
            let tab = tabs.iter_mut().find(|w| w["id"] == ws).expect("tab");
            tab["panes"][id.to_string()]["alive"] = Value::Bool(false);
            assert_eq!(json(&m), want, "tab {ws} pane {id}");
            assert_eq!(m.revision(), plain.revision());
            cases += 1;
        }
    }
    assert_eq!(cases, 32);
}

#[test]
fn closed_and_extreme_ids_change_nothing() {
    let (mut m, all) = deep_tabs();
    let (ws, gone) = all[3];
    m.close_pane(ws, gone).expect("close");
    let (lone_ws, lone) = all[0];
    m.close_workspace(lone_ws).expect("close tab");
    let before = (json(&m), m.revision());
    let ids = [
        (ws, gone),
        (lone_ws, lone),
        (0, 0),
        (ws, 0),
        (ws, u64::MAX),
        (u64::MAX, all[1].1),
    ];
    for (w, p) in ids {
        assert!(
            m.pane_could_not_start(w, p, "why".into()).is_err(),
            "{w} {p}"
        );
        assert_eq!((json(&m), m.revision()), before, "tab {w} pane {p}");
    }
}

#[test]
fn a_dead_pane_stays_dead_through_moves_and_copies_of_the_layout() {
    let (mut m, all) = deep_tabs();
    let (ws, id) = all[2];
    m.pane_could_not_start(ws, id, "why".into()).expect("known");

    let fresh = m.split_pane(ws, id, SplitAxis::Horizontal).expect("split");
    assert!(m.workspace(ws).expect("tab").panes[&fresh].alive);

    let other = all[4].0;
    let new_tab = MoveTarget::New { name: None };
    let mut at = ws;
    for target in [MoveTarget::Workspace(other), new_tab] {
        at = m.move_pane(at, id, target).expect("move");
        assert!(!m.workspace(at).expect("tab").panes[&id].alive);
    }
    m.select_workspace(at).expect("select");
    let state = &m.workspace(at).expect("tab").panes[&id];
    assert!(state.notification.is_none());
    assert!(!state.alive);

    let saved = serde_json::to_string(state).expect("save");
    let back: PaneState = serde_json::from_str(&saved).expect("load");
    assert!(!back.alive);

    let workspaces = m.workspaces().into_iter().cloned().collect();
    let wire = serde_json::to_string(&IpcResponse::Workspaces { workspaces }).expect("send");
    let IpcResponse::Workspaces { workspaces } = serde_json::from_str(&wire).expect("read") else {
        panic!("wrong reply");
    };
    let listed = workspaces.iter().find(|w| w.id == at).expect("tab");
    assert!(!listed.panes[&id].alive);
}
