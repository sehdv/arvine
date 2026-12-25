//! One entry per pane in the command search, and one place per pane in the split trees the
//! list walks, through splits, moves, closes, renames and a save and load.
#![allow(warnings, clippy::all)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use arvine::palette::{build_palette_entries, filter_palette, PaletteAction};
use arvine_mux::workspace::{
    MoveTarget, PaneId, SplitAxis, SplitNode, Workspace, WorkspaceId, WorkspaceManager,
};

fn leaves(node: &SplitNode, out: &mut Vec<PaneId>) {
    match node {
        SplitNode::Leaf(id) => out.push(*id),
        SplitNode::Split { first, second, .. } => {
            leaves(first, out);
            leaves(second, out);
        }
    }
}

fn check(mgr: &WorkspaceManager, want: &BTreeSet<PaneId>, case: &str) {
    let spaces: Vec<Workspace> = mgr.workspaces().into_iter().cloned().collect();
    let mut walked = Vec::new();
    for ws in &spaces {
        let from = walked.len();
        leaves(&ws.layout, &mut walked);
        for id in &walked[from..] {
            assert!(ws.panes.contains_key(id), "{case}: pane {id} not held");
        }
        assert!(ws.panes.contains_key(&ws.active_pane), "{case}: no focus");
    }
    assert_eq!(walked.len(), want.len(), "{case}: {walked:?}");
    assert_eq!(&walked.iter().copied().collect::<BTreeSet<_>>(), want);

    let commands = build_palette_entries(&[]).len();
    let entries = build_palette_entries(&spaces);
    let mut found = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        match entry.action {
            PaletteAction::FocusPane(ws, pane) => {
                assert!(at >= commands, "{case}: a pane among the commands");
                assert_eq!(mgr.locate_pane(pane), Some(ws), "{case}: pane {pane}");
                let label = mgr.workspace(ws).expect("holder").panes[&pane].label();
                let hits = filter_palette(&entries, label);
                assert!(
                    hits.iter().any(|e| e.action == entry.action),
                    "{case}: {label:?} does not find pane {pane}"
                );
                found.push(pane);
            }
            _ => assert!(at < commands, "{case}: a command among the panes"),
        }
    }
    assert_eq!(found.len(), want.len(), "{case}: {found:?}");
    assert_eq!(&found.into_iter().collect::<BTreeSet<_>>(), want, "{case}");
}

#[test]
fn keeps_every_pane_listed_once_whatever_happens_to_it() {
    let mut steps = 0;
    for seed in 0..40u64 {
        let mut mgr = WorkspaceManager::new();
        let mut open = BTreeSet::new();
        let mut rng = seed + 1;
        let mut next = |below: usize| {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (rng >> 33) as usize % below
        };
        open.insert(mgr.create_workspace("first", PathBuf::from("first")).1);
        for step in 0..40 {
            let case = format!("seed {seed} step {step}");
            let ids: Vec<PaneId> = open.iter().copied().collect();
            let pick = ids.get(next(ids.len().max(1))).copied();
            let at: Option<(WorkspaceId, PaneId)> =
                pick.map(|p| (mgr.locate_pane(p).expect("holder"), p));
            match (next(8), at) {
                (0, _) | (_, None) => {
                    let (_, pane) = mgr.create_workspace(format!("w{step}"), PathBuf::from("dir"));
                    open.insert(pane);
                }
                (1 | 2, Some((ws, pane))) => {
                    let axis = [SplitAxis::Horizontal, SplitAxis::Vertical][next(2)];
                    match mgr.split_pane(ws, pane, axis) {
                        Ok(new) => assert!(open.insert(new), "{case}: id used twice"),
                        Err(e) => assert!(e.contains("cannot stack"), "{case}: {e}"),
                    }
                }
                (3, Some((ws, pane))) => {
                    let last = mgr.workspace(ws).expect("holder").panes.len() == 1;
                    if last {
                        mgr.close_workspace(ws).expect("close holder");
                    } else {
                        mgr.close_pane(ws, pane).expect("close pane");
                    }
                    open.remove(&pane);
                }
                (4, Some((ws, pane))) => {
                    let alone = mgr.workspace(ws).expect("holder").panes.len() == 1;
                    let moved = mgr.move_pane(ws, pane, MoveTarget::New { name: None });
                    assert_eq!(moved.is_err(), alone, "{case}");
                }
                (5, Some((ws, pane))) => {
                    let alone = mgr.workspace(ws).expect("holder").panes.len() == 1;
                    let ids: Vec<_> = mgr.workspaces().iter().map(|w| w.id).collect();
                    let to = ids[next(ids.len())];
                    let moved = mgr.move_pane(ws, pane, MoveTarget::Workspace(to));
                    assert_eq!(moved.is_err(), alone || to == ws, "{case}");
                }
                (6, Some((_, pane))) => {
                    let name = ["api", "\u{43f} \u{1f980}", ""][next(3)];
                    mgr.rename_pane(pane, name).expect("rename");
                    let ws = mgr.locate_pane(pane).expect("holder");
                    let state = &mgr.workspace(ws).expect("holder").panes[&pane];
                    let want = if name.is_empty() { &state.title } else { name };
                    assert_eq!(state.label(), want, "{case}");
                }
                (_, Some(_)) => {
                    let saved = serde_json::to_string(&mgr).expect("save");
                    let names = |m: &WorkspaceManager| -> Vec<(PaneId, String)> {
                        let all = m.workspaces().into_iter().flat_map(|w| w.panes.values());
                        all.map(|p| (p.id, p.label().to_string())).collect()
                    };
                    let before = names(&mgr);
                    mgr = serde_json::from_str(&saved).expect("load");
                    assert_eq!(names(&mgr), before, "{case}");
                }
            }
            check(&mgr, &open, &case);
            steps += 1;
        }
    }
    assert_eq!(steps, 1600);
}
