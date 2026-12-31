//! Closed workspaces are remembered in memory and the newest can be put back.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use arvine_mux::barn::BarnEntry;
use arvine_mux::git::GitSummary;
use arvine_mux::workspace::restore::{Folders, SavedWorkspace};
use arvine_mux::workspace::{
    AgentKind, LaunchSpec, PaneId, SplitAxis, SplitNode, WorkspaceId, WorkspaceManager,
};

type Manager = WorkspaceManager;

fn dirs(names: &[&str]) -> (tempfile::TempDir, Vec<PathBuf>) {
    let root = tempfile::tempdir().expect("tempdir");
    let made = names
        .iter()
        .map(|n| {
            let path = root.path().join(n);
            std::fs::create_dir(&path).expect("mkdir");
            path
        })
        .collect();
    (root, made)
}

fn names(m: &Manager) -> Vec<String> {
    m.workspaces().iter().map(|w| w.name.clone()).collect()
}

fn open(m: &mut Manager, list: &[&str], cwd: &Path) -> Vec<WorkspaceId> {
    list.iter()
        .map(|n| m.create_workspace(*n, cwd.to_path_buf()).0)
        .collect()
}

fn reopen(m: &mut Manager) -> Option<WorkspaceId> {
    let closed = m.take_closed()?;
    let folders = closed.find_folders();
    m.reopen(closed, &folders)
}

fn active(m: &Manager) -> Option<WorkspaceId> {
    m.active_workspace_id()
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

/// The saved form of one workspace with pane ids replaced by their position.
fn saved(m: &Manager, name: &str) -> SavedWorkspace {
    fn walk(node: &mut SplitNode, ids: &BTreeMap<PaneId, PaneId>) {
        match node {
            SplitNode::Leaf(id) => *id = ids[&*id],
            SplitNode::Split { first, second, .. } => {
                walk(first, ids);
                walk(second, ids);
            }
        }
    }
    let mut ws = m
        .saved_layout()
        .workspaces
        .into_iter()
        .find(|w| w.name == name)
        .expect("saved");
    let mut order = Vec::new();
    leaves(&ws.layout, &mut order);
    let ids: BTreeMap<_, _> = order.into_iter().zip(1..).collect();
    walk(&mut ws.layout, &ids);
    ws.active_pane = ids[&ws.active_pane];
    ws.panes = ws.panes.iter().map(|(k, v)| (ids[k], v.clone())).collect();
    ws
}

fn pane_ids(m: &Manager) -> Vec<PaneId> {
    m.workspaces()
        .iter()
        .flat_map(|w| w.panes.keys().copied())
        .collect()
}

/// Three panes on both axes with odd ratios; the second pane is active.
fn three_panes(m: &mut Manager, d: &[PathBuf]) -> WorkspaceId {
    let (ws, a) = m.create_workspace("alpha", d[0].clone());
    let b = m.split_pane(ws, a, SplitAxis::Horizontal).expect("split");
    let c = m.split_pane(ws, b, SplitAxis::Vertical).expect("split");
    assert!(m.set_pane_cwd(ws, b, d[1].clone()));
    assert!(m.set_pane_cwd(ws, c, d[2].clone()));
    let found = m.workspace_mut(ws).expect("alpha");
    assert!(found.layout.set_ratio_at(&[], 0.3));
    assert!(found.layout.set_ratio_at(&[true], 0.7));
    m.focus_pane(ws, b).expect("focus");
    m.workspace_mut(ws).expect("alpha").worktree_branch = Some("feat/x".into());
    ws
}

#[test]
fn a_reopened_workspace_is_as_it_was_under_new_ids() {
    let (_root, d) = dirs(&["one", "two", "three"]);
    let mut m = Manager::new();
    let ws = three_panes(&mut m, &d);
    open(&mut m, &["beta"], &d[0]);
    let before = saved(&m, "alpha");
    assert_eq!(before.worktree_branch.as_deref(), Some("feat/x"));
    let old_panes = pane_ids(&m);
    m.close_workspace(ws).expect("close");

    let id = reopen(&mut m).expect("reopen");
    assert!(id != ws && m.workspaces().iter().filter(|w| w.id == id).count() == 1);
    assert_eq!(saved(&m, "alpha"), before);
    assert_eq!(active(&m), Some(id));
    let reopened = &m.workspaces()[0];
    assert_eq!(reopened.id, id);
    assert!(reopened.panes.keys().all(|p| !old_panes.contains(p)));
    assert_eq!(reopened.cwd, d[1]);
}

#[test]
fn a_workspace_goes_back_to_its_position_or_the_end() {
    let (_root, d) = dirs(&["x"]);
    // Closed in this order, then one reopened, and the row expected after it.
    let cases: [(&[usize], &[&str]); 5] = [
        (&[0], &["a", "b", "c", "d"]),
        (&[1], &["a", "b", "c", "d"]),
        (&[3], &["a", "b", "c", "d"]),
        (&[0, 2], &["b", "c", "d"]),
        // "d" was fourth; the row is shorter now, so it goes to the end.
        (&[3, 2], &["a", "b", "c"]),
    ];
    for (closed, expected) in cases {
        let mut m = Manager::new();
        let ids = open(&mut m, &["a", "b", "c", "d"], &d[0]);
        for &i in closed {
            m.close_workspace(ids[i]).expect("close");
        }
        let id = reopen(&mut m).expect("reopen");
        assert_eq!(names(&m), expected, "{closed:?}");
        assert_eq!(active(&m), Some(id), "{closed:?}");
    }

    let mut m = Manager::new();
    let ids = open(&mut m, &["a", "b", "c", "d"], &d[0]);
    m.close_workspace(ids[3]).expect("close");
    m.close_workspace(ids[0]).expect("close");
    m.close_workspace(ids[1]).expect("close");
    for expected in [&["b", "c"][..], &["a", "b", "c"], &["a", "b", "c", "d"]] {
        reopen(&mut m).expect("reopen");
        assert_eq!(names(&m), expected);
    }
    assert!(m.take_closed().is_none());
}

#[test]
fn only_the_newest_ten_are_kept() {
    let (_root, d) = dirs(&["x"]);
    for count in [0, 1, 10, 11, 25] {
        let mut m = Manager::new();
        for i in 0..count {
            let (id, _) = m.create_workspace(format!("w{i}"), d[0].clone());
            m.close_workspace(id).expect("close");
        }
        let got: Vec<String> = std::iter::from_fn(|| {
            let id = reopen(&mut m)?;
            let name = m.workspaces().iter().find(|w| w.id == id)?.name.clone();
            Some(name)
        })
        .collect();
        let expected: Vec<String> = (0..count).rev().take(10).map(|i| format!("w{i}")).collect();
        assert_eq!(got, expected, "{count}");
    }
}

#[cfg(windows)]
fn not_utf8() -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let mut wide: Vec<u16> = "C:\\x".encode_utf16().collect();
    wide.push(0xD800);
    std::ffi::OsString::from_wide(&wide).into()
}

#[cfg(unix)]
fn not_utf8() -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(b"/x\xff".to_vec()).into()
}

#[test]
fn what_cannot_be_saved_or_closed_is_not_remembered() {
    let (_root, d) = dirs(&["x"]);
    let mut m = Manager::new();
    let ids = open(&mut m, &["a", "b"], &d[0]);
    assert!(m.close_workspace(999).is_err());
    assert!(m.take_closed().is_none());

    let (odd, _) = m.create_workspace("odd", not_utf8());
    m.close_workspace(odd).expect("close");
    assert!(m.take_closed().is_none());

    m.close_workspace(ids[0]).expect("close");
    assert!(m.close_workspace(ids[0]).is_err());
    assert!(m.take_closed().is_some());
    assert!(m.take_closed().is_none());
}

#[test]
fn closed_workspaces_are_never_written_out() {
    let (_root, d) = dirs(&["x"]);
    let mut m = Manager::new();
    let ids = open(&mut m, &["kept", "zebra"], &d[0]);
    m.close_workspace(ids[1]).expect("close");
    assert_eq!(m.saved_layout().workspaces.len(), 1);
    let json = serde_json::to_string(&m).expect("json");
    assert!(!json.contains("zebra"), "{json}");
    let mut back: Manager = serde_json::from_str(&json).expect("read");
    assert!(back.take_closed().is_none());
}

#[test]
fn deleted_folders_follow_the_restart_rule() {
    // Folders deleted while closed, and whether the branch of the active pane (two) stays.
    let cases: [(&[usize], bool); 4] = [
        (&[], true),
        (&[0], true),
        (&[1], false),
        (&[0, 1, 2], false),
    ];
    for (gone, keeps_branch) in cases {
        let (root, d) = dirs(&["one", "two", "three"]);
        let mut m = Manager::new();
        let ws = three_panes(&mut m, &d);
        let before = saved(&m, "alpha");
        m.close_workspace(ws).expect("close");
        for &i in gone {
            std::fs::remove_dir(&d[i]).expect("rmdir");
        }
        reopen(&mut m).expect("reopen");
        let after = saved(&m, "alpha");
        let expected: Vec<PathBuf> = before
            .panes
            .values()
            .map(|p| {
                if p.is_dir() {
                    p.clone()
                } else {
                    root.path().to_path_buf()
                }
            })
            .collect();
        assert_eq!(after.panes.values().cloned().collect::<Vec<_>>(), expected);
        assert_eq!(after.layout, before.layout, "{gone:?}");
        assert_eq!(after.worktree_branch.is_some(), keeps_branch, "{gone:?}");
    }
}

/// A workspace whose panes are in `folders`, side by side.
fn row_of(m: &mut Manager, folders: &[&Path]) -> WorkspaceId {
    let (ws, first) = m.create_workspace("row", folders[0].to_path_buf());
    let mut last = first;
    for folder in &folders[1..] {
        last = m
            .split_pane(ws, last, SplitAxis::Horizontal)
            .expect("split");
        // `set_pane_cwd` refuses relative folders, so set the field.
        let found = m.workspace_mut(ws).expect("row");
        found.panes.get_mut(&last).expect("pane").cwd = folder.to_path_buf();
    }
    ws
}

#[test]
fn a_pane_without_a_folder_is_pruned() {
    let (_root, d) = dirs(&["x"]);
    let lost = Path::new("relative");
    for (folders, left) in [
        ([d[0].as_path(), lost], 1),
        ([lost, d[0].as_path()], 1),
        ([d[0].as_path(), d[0].as_path()], 2),
    ] {
        let mut m = Manager::new();
        let ws = row_of(&mut m, &folders);
        m.close_workspace(ws).expect("close");
        let id = reopen(&mut m).expect("reopen");
        let reopened = &m.workspaces()[0];
        assert_eq!((reopened.id, reopened.panes.len()), (id, left));
        assert!(reopened.panes.contains_key(&reopened.active_pane));
    }
}

#[test]
fn placing_nothing_changes_nothing_and_the_entry_is_gone() {
    let (_root, d) = dirs(&["x"]);
    let lost = Path::new("relative");
    // The closed folders, and whether to place with what was looked up.
    let cases: [(&Path, bool); 2] = [(lost, true), (d[0].as_path(), false)];
    for (folder, looked_up) in cases {
        let mut m = Manager::new();
        let ws = row_of(&mut m, &[folder, folder]);
        let ids = open(&mut m, &["a", "b"], &d[0]);
        m.select_workspace(ids[0]).expect("select");
        m.close_workspace(ws).expect("close");
        let row = names(&m);
        let revision = m.revision();

        let closed = m.take_closed().expect("closed");
        let folders = if looked_up {
            closed.find_folders()
        } else {
            Folders::new()
        };
        assert_eq!(m.reopen(closed, &folders), None);
        assert_eq!((names(&m), active(&m)), (row, Some(ids[0])));
        assert_eq!(m.revision(), revision);
        assert!(m.take_closed().is_none());
        // No id was used up.
        let (next_ws, next_pane) = m.create_workspace("n", d[0].clone());
        assert_eq!((next_ws, next_pane), (ids[1] + 1, 5));
    }
}

#[test]
fn only_placing_bumps_also_on_an_emptied_row() {
    let (_root, d) = dirs(&["x"]);
    let mut m = Manager::new();
    let ids = open(&mut m, &["a", "b"], &d[0]);
    m.close_workspace(ids[1]).expect("close");
    let revision = m.revision();
    let closed = m.take_closed().expect("closed");
    let folders = closed.find_folders();
    assert_eq!(m.revision(), revision);

    m.close_workspace(ids[0]).expect("close");
    assert_eq!(active(&m), None);
    let revision = m.revision();
    let id = m.reopen(closed, &folders).expect("reopen");
    assert_eq!(m.revision(), revision + 1);
    assert_eq!((names(&m), active(&m)), (vec!["b".to_string()], Some(id)));
}

#[test]
fn nothing_a_pane_ran_or_was_told_comes_back() {
    let (_root, d) = dirs(&["x"]);
    let mut m = Manager::new();
    let (ws, pane) = m.create_workspace("a", d[0].clone());
    m.set_pane_launch(
        ws,
        pane,
        LaunchSpec {
            program: "agent".into(),
            args: Vec::new(),
            env: BTreeMap::new(),
            keep_open: true,
        },
    )
    .expect("launch");
    let found = m.workspace_mut(ws).expect("a");
    found.name = "  na\u{7}me\n ".into();
    found.git = Some(GitSummary {
        branch: Some("main".into()),
        insertions: 1,
        deletions: 1,
        files: Vec::new(),
        unified_diff: "diff".into(),
    });
    found.barn.insert(
        "k".into(),
        BarnEntry {
            key: "k".into(),
            value: "v".into(),
            author_pane: Some(pane),
            revision: 1,
            order_seq: 1,
        },
    );
    let state = found.panes.get_mut(&pane).expect("pane");
    state.title = "agent title".into();
    state.agent = Some(AgentKind::Claude);
    state.spawned_by = Some(pane);
    state.listening_ports = vec![80];
    state.alive = false;
    state.notify(None, "done".into(), None);
    m.close_workspace(ws).expect("close");

    let id = reopen(&mut m).expect("reopen");
    let reopened = &m.workspaces()[0];
    assert_eq!(reopened.name, "name");
    assert!(reopened.git.is_none() && reopened.barn.is_empty());
    let (new, state) = reopened.panes.iter().next().expect("pane");
    assert!(id > ws && *new > pane);
    assert_eq!(state.title, format!("pane-{new}"));
    assert_eq!((state.agent, state.spawned_by), (None, None));
    assert!(state.notification.is_none() && state.launch.is_none());
    assert!(state.listening_ports.is_empty() && state.alive);
}

#[test]
fn another_can_be_taken_and_placed_during_a_lookup() {
    let (_root, d) = dirs(&["x"]);
    let mut m = Manager::new();
    let ids = open(&mut m, &["a", "b", "c"], &d[0]);
    m.close_workspace(ids[0]).expect("close");
    let first = m.take_closed().expect("a");
    let first_folders = first.find_folders();
    let (new, _) = m.create_workspace("new", d[0].clone());
    m.close_workspace(ids[2]).expect("close");
    let second = m.take_closed().expect("c");
    let second_folders = second.find_folders();

    let c = m.reopen(second, &second_folders).expect("c");
    let a = m.reopen(first, &first_folders).expect("a");
    assert_eq!(names(&m), ["a", "b", "c", "new"]);
    assert_eq!(active(&m), Some(a));
    assert!(a > c && c > new);
    let mut panes = pane_ids(&m);
    panes.sort_unstable();
    panes.dedup();
    assert_eq!(panes.len(), 4);
    assert!(m.take_closed().is_none());
}

#[test]
fn open_workspaces_do_not_count_and_one_reopened_is_cut_at_the_pane_limit() {
    let (_root, d) = dirs(&["x"]);
    let mut m = Manager::new();
    let (big, root) = m.create_workspace("big", d[0].clone());
    // Splitting every pane each round keeps the tree shallow.
    let mut panes = vec![root];
    for _ in 0..8 {
        for pane in panes.clone() {
            panes.push(
                m.split_pane(big, pane, SplitAxis::Horizontal)
                    .expect("split"),
            );
        }
    }
    m.split_pane(big, root, SplitAxis::Horizontal)
        .expect("split");
    for i in 0..70 {
        m.create_workspace(format!("w{i}"), d[0].clone());
    }
    m.close_workspace(big).expect("close");
    let id = reopen(&mut m).expect("reopen");
    assert_eq!(m.workspaces().len(), 71);
    assert_eq!(m.workspace_mut(id).expect("big").panes.len(), 256);
}

/// A repeatable stream of numbers (Knuth's generator).
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
}

#[test]
fn any_layout_comes_back_as_it_was_also_the_second_time() {
    let (_root, d) = dirs(&["one", "two words", "dr\u{e9}i", "four"]);
    let mut n = Numbers(1);
    let mut ran = 0;
    for case in 0..300 {
        let mut m = Manager::new();
        let (ws, first) = m.create_workspace("w", d[n.below(4)].clone());
        let mut panes = vec![first];
        for _ in 0..n.below(14) {
            let target = panes[n.below(panes.len())];
            let axis = [SplitAxis::Horizontal, SplitAxis::Vertical][n.below(2)];
            // Refused when the column is full.
            if let Ok(new) = m.split_pane(ws, target, axis) {
                // False when the folder is the one it already has.
                m.set_pane_cwd(ws, new, d[n.below(4)].clone());
                panes.push(new);
            }
            let path: Vec<bool> = (0..n.below(4)).map(|_| n.below(2) == 1).collect();
            let ratio = n.below(120) as f32 / 100.0;
            m.workspace_mut(ws)
                .expect("w")
                .layout
                .set_ratio_at(&path, ratio);
        }
        m.focus_pane(ws, panes[n.below(panes.len())])
            .expect("focus");
        if n.below(2) == 1 {
            m.workspace_mut(ws).expect("w").worktree_branch = Some("feat/x".into());
        }
        let before = saved(&m, "w");
        m.close_workspace(ws).expect("close");
        let id = reopen(&mut m).expect("reopen");
        assert_eq!(saved(&m, "w"), before, "case {case}");
        m.close_workspace(id).expect("close");
        reopen(&mut m).expect("reopen");
        assert_eq!(saved(&m, "w"), before, "case {case}, again");
        ran += 1;
    }
    assert_eq!(ran, 300);
}

#[test]
fn any_order_of_closing_and_reopening_matches_a_plain_list() {
    let (_root, d) = dirs(&["x"]);
    let mut n = Numbers(7);
    let (mut reopens, mut dropped) = (0, 0);
    for case in 0..100 {
        let mut m = Manager::new();
        let mut row: Vec<String> = Vec::new();
        let mut closed: Vec<(usize, String)> = Vec::new();
        let mut shown: Option<String> = None;
        let mut seen = std::collections::BTreeSet::new();
        for step in 0..120 {
            match n.below(8) {
                0 | 1 => {
                    let name = format!("w{step}");
                    let (ws, pane) = m.create_workspace(name.as_str(), d[0].clone());
                    assert!(seen.insert((ws, pane)), "case {case} step {step}");
                    row.push(name.clone());
                    shown = Some(name);
                }
                2..=4 if !row.is_empty() => {
                    let at = n.below(row.len());
                    let id = m.workspaces()[at].id;
                    m.close_workspace(id).expect("close");
                    let name = row.remove(at);
                    if shown.as_ref() == Some(&name) {
                        shown = row.first().cloned();
                    }
                    closed.push((at, name));
                    if closed.len() > 10 {
                        closed.remove(0);
                        dropped += 1;
                    }
                }
                5 if !row.is_empty() => {
                    let at = n.below(row.len());
                    let id = m.workspaces()[at].id;
                    m.select_workspace(id).expect("select");
                    shown = Some(row[at].clone());
                }
                _ => {
                    let got = reopen(&mut m);
                    assert_eq!(got.is_some(), !closed.is_empty(), "case {case} step {step}");
                    if let Some((at, name)) = closed.pop() {
                        let pane = pane_ids(&m).into_iter().max().expect("pane");
                        assert!(seen.insert((got.expect("id"), pane)));
                        row.insert(at.min(row.len()), name.clone());
                        shown = Some(name);
                        reopens += 1;
                    }
                }
            }
            assert_eq!(names(&m), row, "case {case} step {step}");
            let active = active(&m).and_then(|id| m.workspace(id).map(|w| w.name.clone()));
            assert_eq!(active, shown, "case {case} step {step}");
        }
    }
    assert!(reopens > 1000 && dropped > 0, "{reopens} {dropped}");
}

#[test]
fn a_layout_past_the_depth_cap_comes_back_as_it_would_after_a_restart() {
    let (_root, d) = dirs(&["x"]);
    for panes in [40, 41, 42, 60] {
        let mut m = Manager::new();
        let (ws, mut last) = m.create_workspace("deep", d[0].clone());
        for _ in 1..panes {
            last = m
                .split_pane(ws, last, SplitAxis::Horizontal)
                .expect("split");
        }
        let before = saved(&m, "deep");
        m.close_workspace(ws).expect("close");
        reopen(&mut m).expect("reopen");
        assert_eq!(saved(&m, "deep"), before, "{panes}");
    }
}

#[test]
fn a_pane_in_a_folder_that_cannot_be_written_is_left_out() {
    let (_root, d) = dirs(&["x"]);
    let odd = not_utf8();
    for odd_is_active in [true, false] {
        let mut m = Manager::new();
        let ws = row_of(&mut m, &[d[0].as_path(), odd.as_path()]);
        let found = m.workspace_mut(ws).expect("row");
        let ids: Vec<PaneId> = found.panes.keys().copied().collect();
        found.active_pane = ids[usize::from(odd_is_active)];
        found.worktree_branch = Some("feat/x".into());
        m.close_workspace(ws).expect("close");
        reopen(&mut m).expect("reopen");
        let reopened = &m.workspaces()[0];
        assert_eq!(reopened.panes.len(), 1);
        assert_eq!(reopened.cwd, d[0]);
        assert_eq!(reopened.worktree_branch.is_none(), odd_is_active);
    }
}

#[test]
fn a_reopened_workspace_works_like_any_other() {
    let (_root, d) = dirs(&["x", "sub"]);
    let mut m = Manager::new();
    let ws = row_of(&mut m, &[d[1].as_path(), d[0].as_path()]);
    m.close_workspace(ws).expect("close");
    // A file where the folder was.
    std::fs::remove_dir(&d[1]).expect("rmdir");
    std::fs::write(&d[1], "").expect("file");
    let id = reopen(&mut m).expect("reopen");
    let first = *m
        .workspace(id)
        .expect("row")
        .panes
        .keys()
        .next()
        .expect("pane");
    assert_eq!(
        m.workspace(id).expect("row").panes[&first].cwd,
        d[1].parent().expect("root")
    );
    let new = m.split_pane(id, first, SplitAxis::Vertical).expect("split");
    assert!(new > first);
    m.close_pane(id, first).expect("close pane");
    assert_eq!(m.workspace(id).expect("row").panes.len(), 2);
}
