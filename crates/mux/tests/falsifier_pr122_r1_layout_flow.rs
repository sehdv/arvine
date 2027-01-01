#![allow(warnings, clippy::all)]
//! Splitting, placing, swapping, moving, closing, reopening and a restart in any order: no pane is
//! lost, doubled or put in another folder, and the shape stays one the app can draw.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use arvine_mux::arrange::Side;
use arvine_mux::workspace::{
    MoveTarget, PaneId, SplitAxis, SplitNode, WorkspaceId, WorkspaceManager, MAX_VERTICAL_STACK,
};

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % sides
    }
}

fn leaves(node: &SplitNode, out: &mut Vec<PaneId>) {
    match node {
        SplitNode::Leaf(id) => out.push(*id),
        SplitNode::Split { first, second, .. } => {
            leaves(first, out);
            leaves(second, out);
        }
    }
}

/// The height of a column; panics when columns stand inside a column.
fn height(node: &SplitNode, inside: bool, case: &str) -> usize {
    match node {
        SplitNode::Leaf(_) => 1,
        SplitNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            let across = *axis == SplitAxis::Horizontal;
            assert!(!(inside && across), "{case}: a column inside a column");
            let a = height(first, inside || !across, case);
            let b = height(second, inside || !across, case);
            if across {
                a.max(b)
            } else {
                a + b
            }
        }
    }
}

/// For each tab its name, its folders in the order the panes are drawn and the active one, and
/// which tab is shown.
fn picture(mgr: &WorkspaceManager) -> (Vec<(String, Vec<PathBuf>, PathBuf)>, Option<usize>) {
    let tabs = mgr.workspaces();
    let list = tabs
        .iter()
        .map(|ws| {
            let mut ids = Vec::new();
            leaves(&ws.layout, &mut ids);
            let folders = ids.iter().map(|id| ws.panes[id].cwd.clone()).collect();
            let active = ws.panes[&ws.active_pane].cwd.clone();
            (ws.name.clone(), folders, active)
        })
        .collect();
    let shown = mgr.active_workspace_id();
    (list, tabs.iter().position(|ws| Some(ws.id) == shown))
}

fn count(mgr: &WorkspaceManager) -> i64 {
    let tabs = mgr.workspaces();
    tabs.iter().map(|ws| ws.panes.len() as i64).sum()
}

fn sound(mgr: &WorkspaceManager, case: &str) {
    let mut all = BTreeSet::new();
    for ws in mgr.workspaces() {
        let mut ids = Vec::new();
        leaves(&ws.layout, &mut ids);
        let drawn: BTreeSet<PaneId> = ids.iter().copied().collect();
        assert_eq!(drawn.len(), ids.len(), "{case}: a pane is drawn twice");
        let held: BTreeSet<PaneId> = ws.panes.keys().copied().collect();
        assert_eq!(drawn, held, "{case}: drawn and held panes differ");
        assert!(held.contains(&ws.active_pane), "{case}: no active pane");
        assert_eq!(ws.cwd, ws.panes[&ws.active_pane].cwd, "{case}: tab folder");
        for id in held {
            assert!(all.insert(id), "{case}: pane {id} is in two tabs");
        }
        let tall = height(&ws.layout, false, case);
        assert!(tall <= MAX_VERTICAL_STACK, "{case}: {tall} panes stacked");
    }
    let shown = mgr.active_workspace_id();
    let there = shown.is_none_or(|id| mgr.workspace(id).is_some());
    assert!(there, "{case}: the shown tab is gone");
}

#[test]
fn keeps_every_pane_through_any_order_of_layout_actions_and_a_restart() {
    let root = tempfile::tempdir().expect("tempdir");
    let folder = |n: usize| {
        let dir = root.path().join(format!("f{}", n % 9));
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    };
    let mut done = BTreeMap::new();
    for seed in 0..60u64 {
        let mut dice = Dice(seed * 7919 + 1);
        let mut mgr = WorkspaceManager::new();
        let mut made = 0;
        for step in 0..60 {
            let case = format!("seed {seed} step {step}");
            let tabs: Vec<WorkspaceId> = mgr.workspaces().iter().map(|w| w.id).collect();
            if tabs.is_empty() || (tabs.len() < 4 && dice.roll(8) == 0) {
                made += 1;
                mgr.create_workspace(format!("t{made}"), folder(made));
                sound(&mgr, &case);
                continue;
            }
            let ws = tabs[dice.roll(tabs.len())];
            let held = mgr.workspace(ws).expect("tab");
            let ids: Vec<PaneId> = held.panes.keys().copied().collect();
            let (a, b) = (ids[dice.roll(ids.len())], ids[dice.roll(ids.len())]);
            let (before, panes) = (picture(&mgr).0, count(&mgr));
            let (name, ok, change) = match dice.roll(8) {
                0 | 1 => {
                    let axis = [SplitAxis::Horizontal, SplitAxis::Vertical][dice.roll(2)];
                    let new = mgr.split_pane(ws, a, axis);
                    if let Ok(id) = &new {
                        // Mostly a folder of its own, so that a mix-up shows.
                        made += 1;
                        mgr.set_pane_cwd(ws, *id, folder(made));
                    }
                    ("split", new.is_ok(), 1)
                }
                2 | 3 => {
                    let side = [Side::Left, Side::Right, Side::Above, Side::Below][dice.roll(4)];
                    let can = mgr.can_place(ws, a, b, side);
                    let did = mgr.place_pane(ws, a, b, side);
                    assert_eq!(can, did, "{case}: what was shown and what was done");
                    ("place", did == Ok(true), 0)
                }
                4 => ("swap", mgr.swap_panes(ws, a, b) == Ok(true), 0),
                5 => {
                    let to = if dice.roll(2) == 0 {
                        MoveTarget::New { name: None }
                    } else {
                        MoveTarget::Workspace(tabs[dice.roll(tabs.len())])
                    };
                    ("move", mgr.move_pane(ws, a, to).is_ok(), 0)
                }
                6 => ("close", mgr.close_pane(ws, a).is_ok(), -1),
                _ => {
                    mgr.close_workspace(ws).expect("close");
                    sound(&mgr, &case);
                    let closed = mgr.take_closed().expect("remembered");
                    let folders = closed.find_folders();
                    mgr.reopen(closed, &folders).expect("reopened");
                    let now = picture(&mgr);
                    assert_eq!(now.0, before, "{case}: a reopened tab");
                    let place = tabs.iter().position(|id| *id == ws);
                    assert_eq!(now.1, place, "{case}: the reopened tab is shown");
                    ("reopen", true, 0)
                }
            };
            sound(&mgr, &case);
            let want = panes + if ok { change } else { 0 };
            assert_eq!(count(&mgr), want, "{case}: {name}");
            if !ok {
                assert_eq!(picture(&mgr).0, before, "{case}: a refused {name}");
            }
            *done.entry((name, ok)).or_insert(0) += 1;
        }
        let json = serde_json::to_string(&mgr.saved_layout()).expect("json");
        let read = serde_json::from_str(&json).expect("read");
        let mut next = WorkspaceManager::new();
        let restored = next.restore_layout(&read);
        assert_eq!(restored, mgr.workspaces().len(), "seed {seed}");
        sound(&next, "restart");
        assert_eq!(picture(&next), picture(&mgr), "seed {seed}: a restart");
    }
    for name in ["split", "place", "swap", "move", "close", "reopen"] {
        let often = done.get(&(name, true)).is_some_and(|n| *n > 20);
        assert!(often, "{name}: {done:?}");
    }
}
