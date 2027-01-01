//! Moving a pane to a side of another pane, and swapping two panes, in one workspace.

use std::collections::BTreeMap;
use std::path::PathBuf;

use arvine_mux::arrange::Side::{self, Above, Below, Left, Right};
use arvine_mux::workspace::restore::{SavedLayout, SavedWorkspace};
use arvine_mux::workspace::SplitAxis::{Horizontal, Vertical};
use arvine_mux::workspace::{
    MoveTarget, NoticeKind, PaneId, SplitAxis, SplitNode, WorkspaceId, WorkspaceManager,
};

const SIDES: [Side; 4] = [Left, Right, Above, Below];
const EPS: f32 = 1e-4;

/// The columns left to right, each with its panes top to bottom.
type Columns = Vec<Vec<PaneId>>;
/// x, y, width, height in a unit square.
type Rect = [f32; 4];
type Rects = BTreeMap<PaneId, Rect>;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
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

fn leaf_list(node: &SplitNode) -> Vec<PaneId> {
    let mut out = Vec::new();
    leaves(node, &mut out);
    out
}

fn columns(node: &SplitNode) -> Columns {
    match node {
        SplitNode::Split {
            axis: Horizontal,
            first,
            second,
            ..
        } => [columns(first), columns(second)].concat(),
        other => vec![leaf_list(other)],
    }
}

fn column_in_stack(node: &SplitNode, in_stack: bool) -> bool {
    match node {
        SplitNode::Leaf(_) => false,
        SplitNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            let stacked = in_stack || *axis == Vertical;
            (in_stack && *axis == Horizontal)
                || column_in_stack(first, stacked)
                || column_in_stack(second, stacked)
        }
    }
}

fn rects(node: &SplitNode, [x, y, w, h]: Rect, out: &mut Rects) {
    match node {
        SplitNode::Leaf(id) => {
            out.insert(*id, [x, y, w, h]);
        }
        SplitNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let r = *ratio;
            let (a, b) = match axis {
                Horizontal => ([x, y, w * r, h], [x + w * r, y, w * (1.0 - r), h]),
                Vertical => ([x, y, w, h * r], [x, y + h * r, w, h * (1.0 - r)]),
            };
            rects(first, a, out);
            rects(second, b, out);
        }
    }
}

fn rects_of(node: &SplitNode) -> Rects {
    let mut out = Rects::new();
    rects(node, [0.0, 0.0, 1.0, 1.0], &mut out);
    out
}

fn same(a: Rect, b: Rect) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < EPS)
}

/// The panes under the other child of the split that holds `pane` directly.
fn sibling_of(node: &SplitNode, pane: PaneId) -> Vec<PaneId> {
    let SplitNode::Split { first, second, .. } = node else {
        return Vec::new();
    };
    if **first == SplitNode::Leaf(pane) {
        leaf_list(second)
    } else if **second == SplitNode::Leaf(pane) {
        leaf_list(first)
    } else {
        [sibling_of(first, pane), sibling_of(second, pane)].concat()
    }
}

/// Where the move should put every pane; None when the stack would be too tall.
fn model(before: &Columns, pane: PaneId, target: PaneId, side: Side) -> Option<Columns> {
    let mut cols = before.clone();
    if pane == target {
        return Some(cols);
    }
    cols.iter_mut().for_each(|c| c.retain(|p| *p != pane));
    cols.retain(|c| !c.is_empty());
    let col = cols.iter().position(|c| c.contains(&target))?;
    let row = cols[col].iter().position(|p| *p == target)?;
    match side {
        Left => cols.insert(col, vec![pane]),
        Right => cols.insert(col + 1, vec![pane]),
        _ if cols[col].len() == 3 => return None,
        Above => cols[col].insert(row, pane),
        Below => cols[col].insert(row + 1, pane),
    }
    Some(cols)
}

fn layout(m: &WorkspaceManager, ws: WorkspaceId) -> SplitNode {
    m.workspace(ws).expect("workspace").layout.clone()
}

/// The message a split gives for a full stack.
fn full_stack_message() -> String {
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("full", std::env::temp_dir());
    let p2 = m.split_pane(ws, p, Vertical).expect("split");
    m.split_pane(ws, p2, Vertical).expect("split");
    m.split_pane(ws, p, Vertical).expect_err("full")
}

/// One move, checked in full against the model.
fn check_place(
    m: &mut WorkspaceManager,
    ws: WorkspaceId,
    pane: PaneId,
    target: PaneId,
    side: Side,
) {
    let before = m.workspace(ws).expect("workspace").clone();
    let revision = m.revision();
    let old_cols = columns(&before.layout);
    let want = model(&old_cols, pane, target, side);
    let what = format!("{side:?} {pane} at {target} in {old_cols:?}");

    let asked = m.can_place(ws, pane, target, side);
    assert_eq!(layout(m, ws), before.layout, "can_place changed: {what}");
    assert_eq!(m.revision(), revision, "can_place woke: {what}");
    let got = m.place_pane(ws, pane, target, side);
    assert_eq!(asked, got, "{what}");

    let after = m.workspace(ws).expect("workspace").clone();
    assert_eq!(after.panes, before.panes, "{what}");
    let Some(want) = want else {
        assert_eq!(got, Err(full_stack_message()), "{what}");
        assert_eq!(after.layout, before.layout, "{what}");
        assert_eq!(after.active_pane, before.active_pane, "{what}");
        assert_eq!(m.revision(), revision, "{what}");
        return;
    };
    assert_eq!(got, Ok(want != old_cols), "{what}");
    assert_eq!(columns(&after.layout), want, "{what}");
    if want == old_cols {
        assert_eq!(after.layout, before.layout, "ratios kept: {what}");
        assert_eq!(after.active_pane, before.active_pane, "{what}");
        assert_eq!(m.revision(), revision, "{what}");
        return;
    }
    assert_eq!(after.active_pane, pane, "{what}");
    assert_eq!(after.cwd, after.panes[&pane].cwd, "{what}");
    assert_eq!(m.revision(), revision + 1, "{what}");

    let (old, new) = (rects_of(&before.layout), rects_of(&after.layout));
    let mut involved = sibling_of(&before.layout, pane);
    involved.push(pane);
    let (moved, at) = (new[&pane], new[&target]);
    assert!((moved[2] - at[2]).abs() < EPS, "width: {what}");
    if matches!(side, Left | Right) {
        involved.extend(want.iter().filter(|c| c.contains(&target)).flatten());
        assert!((moved[3] - 1.0).abs() < EPS, "full height: {what}");
    } else {
        involved.push(target);
        assert!((moved[3] - at[3]).abs() < EPS, "half each: {what}");
    }
    for (id, rect) in &old {
        if !involved.contains(id) {
            assert!(same(*rect, new[id]), "pane {id} resized: {what}");
        }
    }
}

fn check_swap(m: &mut WorkspaceManager, ws: WorkspaceId, a: PaneId, b: PaneId) {
    let before = m.workspace(ws).expect("workspace").clone();
    let revision = m.revision();
    let got = m.swap_panes(ws, a, b);
    assert_eq!(got, Ok(a != b), "swap {a} {b}");
    let after = m.workspace(ws).expect("workspace").clone();
    assert_eq!(after.panes, before.panes);
    if a == b {
        assert_eq!(after.layout, before.layout);
        assert_eq!(after.active_pane, before.active_pane);
        assert_eq!(m.revision(), revision);
        return;
    }
    assert_eq!(after.active_pane, a);
    assert_eq!(after.cwd, after.panes[&a].cwd);
    assert_eq!(m.revision(), revision + 1);
    let mut want = rects_of(&before.layout);
    let (ra, rb) = (want[&a], want[&b]);
    want.insert(a, rb);
    want.insert(b, ra);
    assert_eq!(rects_of(&after.layout), want, "swap {a} {b}");
}

fn renamed(node: &SplitNode, order: &[PaneId], new: &[PaneId]) -> SplitNode {
    match node {
        SplitNode::Leaf(id) => {
            let at = order.iter().position(|p| p == id).expect("known leaf");
            SplitNode::Leaf(new[at])
        }
        SplitNode::Split {
            axis,
            ratio,
            first,
            second,
        } => SplitNode::Split {
            axis: *axis,
            ratio: *ratio,
            first: Box::new(renamed(first, order, new)),
            second: Box::new(renamed(second, order, new)),
        },
    }
}

fn assert_sound(m: &WorkspaceManager, ws: WorkspaceId, count: usize) {
    let w = m.workspace(ws).expect("workspace");
    let mut ids = leaf_list(&w.layout);
    let order = ids.clone();
    ids.sort_unstable();
    assert_eq!(ids, w.panes.keys().copied().collect::<Vec<_>>());
    assert_eq!(ids.len(), count);
    assert!(columns(&w.layout).iter().all(|c| c.len() <= 3));
    assert!(!column_in_stack(&w.layout, false), "{:?}", w.layout);

    let json = serde_json::to_string(&m.saved_layout()).expect("write");
    let saved: SavedLayout = serde_json::from_str(&json).expect("read");
    let mut loaded = WorkspaceManager::new();
    assert_eq!(loaded.restore_layout(&saved), 1);
    let l = loaded.workspaces()[0];
    assert_eq!(l.layout, renamed(&w.layout, &order, &leaf_list(&l.layout)));
}

fn random_workspace(rng: &mut Rng) -> (WorkspaceManager, WorkspaceId) {
    let mut m = WorkspaceManager::new();
    let (ws, first) = m.create_workspace("a", std::env::temp_dir());
    let mut ids = vec![first];
    for _ in 0..rng.below(9) {
        let axis: SplitAxis = [Horizontal, Vertical, Vertical][rng.below(3)];
        let target = ids[rng.below(ids.len())];
        ids.extend(m.split_pane(ws, target, axis));
    }
    for _ in 0..12 {
        let path: Vec<bool> = (0..rng.below(4)).map(|_| rng.below(2) == 1).collect();
        // Most random paths have no split; that is fine.
        let _ = m.resize_split(ws, &path, 0.2 + rng.below(7) as f32 / 10.0);
    }
    (m, ws)
}

#[test]
fn random_moves_and_swaps_keep_the_layout_sound() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..150 {
        let (mut m, ws) = random_workspace(&mut rng);
        let ids = leaf_list(&layout(&m, ws));
        for _ in 0..40 {
            let (a, b) = (ids[rng.below(ids.len())], ids[rng.below(ids.len())]);
            if rng.below(5) == 0 {
                check_swap(&mut m, ws, a, b);
            } else {
                check_place(&mut m, ws, a, b, SIDES[rng.below(4)]);
            }
            assert_sound(&m, ws, ids.len());
        }
    }
}

fn leaf(id: PaneId) -> SplitNode {
    SplitNode::Leaf(id)
}

fn split(axis: SplitAxis, ratio: f32, first: SplitNode, second: SplitNode) -> SplitNode {
    SplitNode::Split {
        axis,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

/// A manager loaded from `tree` with leaves 1, 2, .. from left to right, so that the
/// ids stay the same. Every pane has a folder of its own.
fn loaded(tree: SplitNode) -> (WorkspaceManager, WorkspaceId, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("dir");
    let panes: BTreeMap<PaneId, PathBuf> = leaf_list(&tree)
        .into_iter()
        .map(|id| {
            let folder = dir.path().join(id.to_string());
            std::fs::create_dir(&folder).expect("folder");
            (id, folder)
        })
        .collect();
    let mut m = WorkspaceManager::new();
    let saved = SavedLayout {
        active: 0,
        workspaces: vec![SavedWorkspace {
            name: "a".into(),
            worktree_branch: None,
            active_pane: 1,
            layout: tree,
            panes,
        }],
    };
    assert_eq!(m.restore_layout(&saved), 1);
    let ws = m.workspaces()[0].id;
    (m, ws, dir)
}

/// Columns of the given heights, with ratios that are all different from a half.
fn grid(heights: &[usize]) -> SplitNode {
    let mut next = 0;
    let mut cols = heights.iter().map(|&height| {
        next += 1;
        let mut col = leaf(next);
        for _ in 1..height {
            next += 1;
            col = split(Vertical, 0.6, col, leaf(next));
        }
        col
    });
    let first = cols.next().expect("a column");
    cols.fold(first, |all, col| split(Horizontal, 0.7, all, col))
}

#[test]
fn every_side_against_every_position() {
    let shapes: [&[usize]; 9] = [
        &[1],
        &[2],
        &[3],
        &[1, 1],
        &[1, 1, 1],
        &[3, 1],
        &[1, 3],
        &[2, 3, 1],
        &[3, 3],
    ];
    for heights in shapes {
        let count: u64 = heights.iter().sum::<usize>() as u64;
        for pane in 1..=count {
            for target in 1..=count {
                for side in SIDES {
                    let (mut m, ws, _dir) = loaded(grid(heights));
                    check_place(&mut m, ws, pane, target, side);
                    assert_sound(&m, ws, count as usize);
                }
                let (mut m, ws, _dir) = loaded(grid(heights));
                check_swap(&mut m, ws, pane, target);
                assert_sound(&m, ws, count as usize);
            }
        }
    }
}

#[test]
fn resulting_ratios() {
    let two = split(Horizontal, 0.7, leaf(1), leaf(2));
    let cases = [
        (Left, split(Horizontal, 0.5, leaf(2), leaf(1))),
        (Above, split(Vertical, 0.5, leaf(2), leaf(1))),
        (Below, split(Vertical, 0.5, leaf(1), leaf(2))),
    ];
    for (side, want) in cases {
        let (mut m, ws, _dir) = loaded(two.clone());
        assert_eq!(m.place_pane(ws, 2, 1, side), Ok(true));
        assert_eq!(layout(&m, ws), want, "{side:?}");
    }
}

#[test]
fn pane_data_stays() {
    let (mut m, ws, dir) = loaded(grid(&[2, 1]));
    m.notify_pane_as(
        ws,
        2,
        Some("t".into()),
        "b".into(),
        Some(NoticeKind::NeedsInput),
    )
    .expect("notice");
    assert!(m.set_pane_cwd(ws, 3, dir.path().join("1")));
    check_place(&mut m, ws, 2, 3, Left);
    check_swap(&mut m, ws, 2, 1);
}

#[test]
fn gone_panes_and_workspaces_change_nothing() {
    let (mut m, ws, _dir) = loaded(grid(&[2, 1]));
    let (other, elsewhere) = m.create_workspace("b", std::env::temp_dir());
    let before = (layout(&m, ws), layout(&m, other), m.revision());
    let cases = [
        (ws + 99, 1, 2),
        (ws, 99, 1),
        (ws, 1, 99),
        (ws, 99, 99),
        (ws, elsewhere, 1),
        (ws, 1, elsewhere),
        (other, 1, elsewhere),
    ];
    for (w, a, b) in cases {
        for side in SIDES {
            assert!(m.can_place(w, a, b, side).is_err(), "{w} {a} {b}");
            assert!(m.place_pane(w, a, b, side).is_err(), "{w} {a} {b}");
        }
        assert!(m.swap_panes(w, a, b).is_err(), "{w} {a} {b}");
    }
    assert_eq!((layout(&m, ws), layout(&m, other), m.revision()), before);
}

/// A hand-edited file can hold these; the app's own operations never make them.
#[test]
fn damaged_saved_layouts_do_not_get_worse() {
    let h = |a, b| split(Horizontal, 0.5, a, b);
    let v = |a, b| split(Vertical, 0.5, a, b);
    let column_inside = v(h(leaf(1), leaf(2)), leaf(3));
    let tall = h(v(v(v(leaf(1), leaf(2)), leaf(3)), leaf(4)), leaf(5));
    for tree in [column_inside, tall] {
        let count = leaf_list(&tree).len() as u64;
        for pane in 1..=count {
            for target in 1..=count {
                for side in SIDES {
                    let (mut m, ws, _dir) = loaded(tree.clone());
                    let _ = m.place_pane(ws, pane, target, side);
                    let mut ids = leaf_list(&layout(&m, ws));
                    ids.sort_unstable();
                    assert_eq!(ids, (1..=count).collect::<Vec<_>>());
                }
            }
        }
    }
    // A column that is too tall elsewhere does not block a stack in this one.
    let (mut m, ws, _dir) = loaded(h(v(v(v(leaf(1), leaf(2)), leaf(3)), leaf(4)), leaf(5)));
    assert_eq!(m.place_pane(ws, 1, 5, Below), Ok(true));
    let (mut m, ws, _dir) = loaded(v(h(leaf(1), leaf(2)), leaf(3)));
    assert_eq!(m.place_pane(ws, 2, 1, Below), Ok(true), "a visible change");
}

/// Every binary tree over the leaves `lo..=hi` with an axis from `axes` at each split.
fn binary(parts: &[Vec<SplitNode>], lo: usize, hi: usize, axes: &[SplitAxis]) -> Vec<SplitNode> {
    if lo == hi {
        return parts[lo].clone();
    }
    let mut out = Vec::new();
    for mid in lo..hi {
        for a in binary(parts, lo, mid, axes) {
            for b in binary(parts, mid + 1, hi, axes) {
                for &axis in axes {
                    out.push(split(axis, 0.3, a.clone(), b.clone()));
                }
            }
        }
    }
    out
}

/// The leaves numbered 1, 2, .. from left to right.
fn numbered(tree: &SplitNode) -> SplitNode {
    let order = leaf_list(tree);
    let mut at = 0;
    fn walk(node: &mut SplitNode, at: &mut PaneId) {
        match node {
            SplitNode::Leaf(id) => {
                *at += 1;
                *id = *at;
            }
            SplitNode::Split { first, second, .. } => {
                walk(first, at);
                walk(second, at);
            }
        }
    }
    let mut out = tree.clone();
    walk(&mut out, &mut at);
    assert_eq!(at as usize, order.len());
    out
}

/// Every layout the app can make with `n` panes, in every way its splits can nest.
fn app_trees(n: usize) -> Vec<SplitNode> {
    fn heights(n: usize) -> Vec<Vec<usize>> {
        if n == 0 {
            return vec![Vec::new()];
        }
        let mut out = Vec::new();
        for h in 1..=n.min(3) {
            for rest in heights(n - h) {
                out.push([vec![h], rest].concat());
            }
        }
        out
    }
    let mut out = Vec::new();
    for cols in heights(n) {
        let columns: Vec<Vec<SplitNode>> = cols
            .iter()
            .map(|&h| binary(&vec![vec![leaf(0)]; h], 0, h - 1, &[Vertical]))
            .collect();
        let trees = binary(&columns, 0, columns.len() - 1, &[Horizontal]);
        out.extend(trees.iter().map(numbered));
    }
    out
}

fn columns_under_stacks(node: &SplitNode, in_stack: bool) -> usize {
    match node {
        SplitNode::Leaf(_) => 0,
        SplitNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            let stacked = in_stack || *axis == Vertical;
            usize::from(in_stack && *axis == Horizontal)
                + columns_under_stacks(first, stacked)
                + columns_under_stacks(second, stacked)
        }
    }
}

/// Rules that hold for every tree: a move done twice is done once, the other panes are
/// left as closing the moved pane would leave them, and two swaps undo each other.
fn check_rules(tree: &SplitNode, modelled: bool) -> usize {
    let count = leaf_list(tree).len() as u64;
    let (mut m, ws, _dir) = loaded(tree.clone());
    let start = m.workspace(ws).expect("workspace").clone();
    let reset = |m: &mut WorkspaceManager| {
        *m.workspace_mut(ws).expect("workspace") = start.clone();
    };
    let mut moves = 0;
    for pane in 1..=count {
        for target in 1..=count {
            for side in SIDES {
                moves += 1;
                let what = format!("{side:?} {pane} at {target} in {tree:?}");
                reset(&mut m);
                if modelled {
                    check_place(&mut m, ws, pane, target, side);
                } else {
                    let _ = m.place_pane(ws, pane, target, side);
                }
                let after = layout(&m, ws);
                let mut ids = leaf_list(&after);
                ids.sort_unstable();
                assert_eq!(ids, (1..=count).collect::<Vec<_>>(), "{what}");
                assert!(
                    columns_under_stacks(&after, false) <= columns_under_stacks(tree, false),
                    "{what}"
                );
                if m.can_place(ws, pane, target, side).is_ok() {
                    assert_eq!(m.place_pane(ws, pane, target, side), Ok(false), "{what}");
                    assert_eq!(layout(&m, ws), after, "{what}");
                }
                if after != *tree {
                    m.close_pane(ws, pane).expect("close");
                    let closed = layout(&m, ws);
                    reset(&mut m);
                    m.close_pane(ws, pane).expect("close");
                    assert_eq!(closed, layout(&m, ws), "{what}");
                }
            }
            reset(&mut m);
            m.swap_panes(ws, pane, target).expect("swap");
            m.swap_panes(ws, pane, target).expect("swap back");
            assert_eq!(layout(&m, ws), *tree, "{pane} {target} in {tree:?}");
        }
    }
    moves
}

#[test]
fn every_nesting_of_every_small_layout() {
    let trees: Vec<SplitNode> = (1..=5).flat_map(app_trees).collect();
    assert_eq!(trees.len(), 1 + 2 + 6 + 16 + 56);
    let moves: usize = trees.iter().map(|t| check_rules(t, true)).sum();
    assert_eq!(moves, 4 * (1 + 2 * 4 + 6 * 9 + 16 * 16 + 56 * 25));
}

#[test]
fn every_tree_a_hand_edited_file_can_hold() {
    let trees: Vec<SplitNode> = (1..=4)
        .flat_map(|n| binary(&vec![vec![leaf(0)]; n], 0, n - 1, &[Horizontal, Vertical]))
        .map(|t| numbered(&t))
        .collect();
    assert_eq!(trees.len(), 1 + 2 + 8 + 40);
    for tree in &trees {
        check_rules(tree, false);
    }
}

#[test]
fn a_move_stays_in_its_own_workspace() {
    let (mut m, ws, _dir) = loaded(grid(&[2, 1]));
    let (other, p) = m.create_workspace("b", std::env::temp_dir());
    let other_before = m.workspace(other).expect("workspace").clone();
    assert_eq!(m.place_pane(ws, 1, 3, Right), Ok(true));
    assert_eq!(m.swap_panes(ws, 2, 3), Ok(true));
    assert_eq!(m.active_workspace_id(), Some(other));
    let other_after = m.workspace(other).expect("workspace");
    assert_eq!(other_after.layout, leaf(p));
    assert_eq!(other_after.panes, other_before.panes);
}

#[test]
fn closed_and_moved_away_panes_are_gone() {
    let (mut m, ws, _dir) = loaded(grid(&[3, 1]));
    let (other, _) = m.create_workspace("b", std::env::temp_dir());
    m.close_pane(ws, 2).expect("close");
    m.move_pane(ws, 3, MoveTarget::Workspace(other))
        .expect("move");
    let before = (layout(&m, ws), layout(&m, other), m.revision());
    for gone in [2, 3] {
        for side in SIDES {
            assert!(m.place_pane(ws, gone, 1, side).is_err());
            assert!(m.place_pane(ws, 1, gone, side).is_err());
        }
        assert!(m.swap_panes(ws, gone, 4).is_err());
        assert!(m.swap_panes(ws, 4, gone).is_err());
    }
    assert_eq!((layout(&m, ws), layout(&m, other), m.revision()), before);
}
