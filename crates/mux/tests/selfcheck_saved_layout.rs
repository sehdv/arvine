//! The saved form of the workspaces, and what restoring a damaged one does with it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use arvine_mux::barn::BarnEntry;
use arvine_mux::workspace::restore::{SavedLayout, SavedWorkspace};
use arvine_mux::workspace::{
    LaunchSpec, PaneId, SplitAxis, SplitNode, WorkspaceManager, MAX_WORKSPACE_NAME_CHARS,
};

fn leaf(id: PaneId) -> SplitNode {
    SplitNode::Leaf(id)
}

fn split(ratio: f32, first: SplitNode, second: SplitNode) -> SplitNode {
    SplitNode::Split {
        axis: SplitAxis::Horizontal,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

/// `splits` splits above pane 1; pane `n + 1` hangs off the n-th split from the top.
fn chain(splits: u64) -> SplitNode {
    (1..=splits)
        .rev()
        .fold(leaf(1), |below, n| split(0.5, below, leaf(n + 1)))
}

fn saved(layout: SplitNode, panes: &[(PaneId, &Path)]) -> SavedWorkspace {
    SavedWorkspace {
        name: "w".into(),
        worktree_branch: None,
        active_pane: 1,
        layout,
        panes: panes
            .iter()
            .map(|(id, cwd)| (*id, cwd.to_path_buf()))
            .collect(),
    }
}

fn all_in(layout: SplitNode, panes: u64, cwd: &Path) -> SavedWorkspace {
    let list: Vec<_> = (1..=panes).map(|id| (id, cwd)).collect();
    saved(layout, &list)
}

fn of(workspaces: Vec<SavedWorkspace>) -> SavedLayout {
    SavedLayout {
        active: 0,
        workspaces,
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

/// Pane ids replaced by their position, so two managers' forms compare.
fn renumbered(mut layout: SavedLayout) -> SavedLayout {
    fn walk(node: &mut SplitNode, ids: &BTreeMap<PaneId, PaneId>) {
        match node {
            SplitNode::Leaf(id) => *id = ids[&*id],
            SplitNode::Split { first, second, .. } => {
                walk(first, ids);
                walk(second, ids);
            }
        }
    }
    for ws in &mut layout.workspaces {
        let mut order = Vec::new();
        leaves(&ws.layout, &mut order);
        let ids: BTreeMap<_, _> = order.into_iter().zip(1..).collect();
        walk(&mut ws.layout, &ids);
        ws.active_pane = ids[&ws.active_pane];
        ws.panes = ws.panes.iter().map(|(k, v)| (ids[k], v.clone())).collect();
    }
    layout
}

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

/// A manager with nested splits, three folders, a branch, and the middle workspace shown.
fn busy_manager(d: &[PathBuf]) -> WorkspaceManager {
    let mut m = WorkspaceManager::new();
    let (a, a1) = m.create_workspace("alpha", d[0].clone());
    let a2 = m.split_pane(a, a1, SplitAxis::Horizontal).expect("split");
    let a3 = m.split_pane(a, a2, SplitAxis::Vertical).expect("split");
    assert!(m.set_pane_cwd(a, a2, d[1].clone()));
    assert!(m.set_pane_cwd(a, a3, d[2].clone()));
    let (b, b1) = m.create_workspace("beta", d[1].clone());
    let b2 = m.split_pane(b, b1, SplitAxis::Vertical).expect("split");
    m.split_pane(b, b1, SplitAxis::Horizontal).expect("split");
    let ws = m.workspace_mut(b).expect("beta");
    assert!(ws.layout.set_ratio_at(&[], 0.3));
    ws.worktree_branch = Some("feat/x".into());
    m.create_workspace("gamma", d[2].clone());
    m.focus_pane(b, b2).expect("focus");
    m
}

#[test]
fn round_trip_keeps_layout_folders_order_and_selection() {
    let (_root, d) = dirs(&["a", "b", "c"]);
    let first = busy_manager(&d).saved_layout();
    assert_eq!(first.active, 1);
    let names: Vec<_> = first.workspaces.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta", "gamma"]);

    let text = serde_json::to_string(&first).expect("serialize");
    let parsed: SavedLayout = serde_json::from_str(&text).expect("parse");
    assert_eq!(parsed, first);

    let mut restored = WorkspaceManager::new();
    assert_eq!(restored.restore_layout(&parsed), 3);
    assert_eq!(renumbered(restored.saved_layout()), renumbered(first));
}

#[test]
fn restored_panes_are_fresh_and_ids_are_never_reused() {
    let (_root, d) = dirs(&["a", "b", "c"]);
    let form = busy_manager(&d).saved_layout();

    let mut m = busy_manager(&d);
    let (gone, gone_pane) = m.create_workspace("closed", d[0].clone());
    m.close_workspace(gone).expect("close");
    let before: Vec<_> = m.workspaces().into_iter().cloned().collect();
    let revision = m.revision();

    assert_eq!(m.restore_layout(&form), 3);
    assert!(m.revision() > revision);
    let after = m.workspaces();
    assert_eq!(after.len(), 6);
    for (old, now) in before.iter().zip(&after) {
        assert_eq!(old, *now);
    }
    assert_eq!(m.active_workspace_id(), Some(after[4].id));
    for ws in &after[3..] {
        assert!(ws.id > gone);
        assert!(ws.barn.is_empty());
        assert_eq!(ws.cwd, ws.panes[&ws.active_pane].cwd);
        for (id, pane) in &ws.panes {
            assert!(*id > gone_pane);
            assert_eq!(*id, pane.id);
            assert_eq!(pane.title, format!("pane-{id}"));
            assert_eq!(pane.start_cwd, pane.cwd);
            assert!(pane.alive && pane.launch.is_none() && pane.agent.is_none());
            assert!(pane.spawned_by.is_none() && pane.notification.is_none());
            assert!(pane.listening_ports.is_empty());
        }
    }
}

#[test]
fn saved_form_carries_nothing_a_pane_ran_showed_or_was_told() {
    let (_root, d) = dirs(&["a"]);
    let mut m = WorkspaceManager::new();
    let (ws, pane) = m.create_workspace("w", d[0].clone());
    let spec = LaunchSpec {
        program: "SECRET-program".into(),
        args: vec!["SECRET-arg".into()],
        env: BTreeMap::from([("SECRET-name".into(), "SECRET-value".into())]),
        keep_open: true,
    };
    m.set_pane_launch(ws, pane, spec).expect("launch");
    let space = m.workspace_mut(ws).expect("ws");
    space.barn.insert(
        "SECRET-key".into(),
        BarnEntry {
            key: "SECRET-key".into(),
            value: "SECRET-barn".into(),
            author_pane: Some(pane),
            revision: 1,
            order_seq: 1,
        },
    );
    let state = space.panes.get_mut(&pane).expect("pane");
    state.title = "SECRET-title".into();
    state.notify(Some("SECRET-head".into()), "SECRET-notice".into(), None);

    let text = serde_json::to_string(&m.saved_layout()).expect("serialize");
    assert!(!text.contains("SECRET"), "{text}");
    let value: serde_json::Value = serde_json::from_str(&text).expect("json");
    let keys = |v: &serde_json::Value| -> Vec<String> {
        let mut keys: Vec<String> = v.as_object().expect("object").keys().cloned().collect();
        keys.sort();
        keys
    };
    assert_eq!(keys(&value), ["active", "workspaces"]);
    assert_eq!(
        keys(&value["workspaces"][0]),
        ["active_pane", "layout", "name", "panes", "worktree_branch"]
    );
}

/// Leaves shown as their folder's name, splits as `(ratio first second)`.
fn shape(m: &WorkspaceManager) -> Vec<String> {
    fn walk(node: &SplitNode, cwd: &dyn Fn(PaneId) -> String) -> String {
        match node {
            SplitNode::Leaf(id) => cwd(*id),
            SplitNode::Split {
                ratio,
                first,
                second,
                ..
            } => format!("({ratio} {} {})", walk(first, cwd), walk(second, cwd)),
        }
    }
    m.workspaces()
        .iter()
        .map(|ws| {
            let name = |id: PaneId| {
                let cwd = &ws.panes[&id].cwd;
                cwd.file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            };
            let mut used = Vec::new();
            leaves(&ws.layout, &mut used);
            used.sort_unstable();
            assert_eq!(used, ws.panes.keys().copied().collect::<Vec<_>>());
            format!("{} {}", walk(&ws.layout, &name), name(ws.active_pane))
        })
        .collect()
}

#[test]
fn damaged_layouts_are_repaired_or_dropped() {
    let (_root, d) = dirs(&["a", "b", "c"]);
    let (a, b, c) = (d[0].as_path(), d[1].as_path(), d[2].as_path());
    let two: &[(PaneId, &Path)] = &[(1, a), (2, b)];
    let one = |layout, panes| of(vec![saved(layout, panes)]);
    let pair = |ratio| one(split(ratio, leaf(1), leaf(2)), two);

    let mut bad_active_pane = pair(0.5);
    bad_active_pane.workspaces[0].active_pane = 99;

    let cases: Vec<(&str, SavedLayout, &[&str])> = vec![
        (
            "missing pane",
            one(split(0.4, leaf(9), leaf(2)), two),
            &["b b"],
        ),
        (
            "repeated pane",
            one(split(0.4, split(0.6, leaf(1), leaf(2)), leaf(1)), two),
            &["(0.6 a b) a"],
        ),
        ("pane not in layout", one(leaf(2), two), &["b b"]),
        ("ratio low", pair(-3.0), &["(0.1 a b) a"]),
        ("ratio high", pair(7.0), &["(0.9 a b) a"]),
        ("ratio infinite", pair(f32::INFINITY), &["(0.9 a b) a"]),
        ("ratio nan", pair(f32::NAN), &["(0.5 a b) a"]),
        ("bad active pane", bad_active_pane, &["(0.5 a b) a"]),
        ("no panes", one(leaf(1), &[]), &[]),
        ("nothing", of(Vec::new()), &[]),
        (
            "empty one between",
            of(vec![
                saved(leaf(1), &[(1, a)]),
                saved(leaf(1), &[]),
                saved(leaf(1), &[(1, c)]),
            ]),
            &["a a", "c c"],
        ),
    ];
    for (what, layout, expected) in cases {
        let mut m = WorkspaceManager::new();
        assert_eq!(m.restore_layout(&layout), expected.len(), "{what}");
        assert_eq!(shape(&m), expected, "{what}");
    }
}

#[test]
fn shown_workspace_follows_the_saved_one_or_falls_back_to_the_first() {
    let (_root, d) = dirs(&["a"]);
    let good = || saved(leaf(1), &[(1, d[0].as_path())]);
    let empty = || saved(leaf(1), &[]);
    // (saved active, position among the restored that is shown)
    for (active, shown) in [(0, 0), (2, 1), (1, 0), (3, 0), (usize::MAX, 0)] {
        let mut m = WorkspaceManager::new();
        let mut layout = of(vec![good(), empty(), good()]);
        layout.active = active;
        assert_eq!(m.restore_layout(&layout), 2);
        let ids: Vec<_> = m.workspaces().iter().map(|w| w.id).collect();
        assert_eq!(m.active_workspace_id(), Some(ids[shown]), "{active}");
    }

    let mut m = WorkspaceManager::new();
    let (kept, _) = m.create_workspace("kept", d[0].clone());
    let revision = m.revision();
    assert_eq!(m.restore_layout(&of(vec![empty()])), 0);
    assert_eq!(m.active_workspace_id(), Some(kept));
    assert_eq!(m.revision(), revision);
}

#[test]
fn caps_on_workspaces_panes_and_depth() {
    let (_root, d) = dirs(&["a"]);
    let a = d[0].as_path();
    let panes = |m: &WorkspaceManager| -> Vec<usize> {
        m.workspaces().iter().map(|w| w.panes.len()).collect()
    };
    let restore = |layout: &SavedLayout| {
        let mut m = WorkspaceManager::new();
        assert_eq!(m.restore_layout(layout), m.workspaces().len());
        panes(&m)
    };

    // Dropped workspaces do not count towards the 64.
    let mut many = vec![all_in(leaf(1), 0, a); 5];
    many.extend(vec![all_in(leaf(1), 1, a); 70]);
    assert_eq!(restore(&of(many)), vec![1; 64]);

    let big = all_in(chain(39), 40, a);
    assert_eq!(restore(&of(vec![big; 8])), [40, 40, 40, 40, 40, 40, 16]);

    for (splits, kept) in [(39, 40), (40, 41)] {
        let layout = of(vec![all_in(chain(splits), splits + 1, a)]);
        assert_eq!(restore(&layout), [kept], "{splits}");
    }
    // The 41st split goes with both panes under it.
    assert_eq!(restore(&of(vec![all_in(chain(41), 42, a)])), [40]);
    assert_eq!(restore(&of(vec![all_in(chain(10_000), 10_001, a)])), [40]);
}

#[test]
fn a_running_layout_is_cut_at_forty_splits_so_it_parses_again() {
    let (_root, d) = dirs(&["a"]);
    for (splits, kept) in [(40, 41), (41, 40), (200, 40)] {
        let mut m = WorkspaceManager::new();
        let (ws, mut pane) = m.create_workspace("w", d[0].clone());
        for _ in 0..splits {
            pane = m
                .split_pane(ws, pane, SplitAxis::Horizontal)
                .expect("split");
        }
        let form = m.saved_layout();
        let text = serde_json::to_string(&form).expect("serialize");
        let parsed: SavedLayout = serde_json::from_str(&text).expect("parse");
        assert_eq!(parsed.workspaces[0].panes.len(), kept, "{splits}");
        let mut order = Vec::new();
        leaves(&parsed.workspaces[0].layout, &mut order);
        assert_eq!(order.len(), kept);
        assert!(order.contains(&parsed.workspaces[0].active_pane));
        let mut again = WorkspaceManager::new();
        assert_eq!(again.restore_layout(&parsed), 1);
        assert_eq!(renumbered(again.saved_layout()), renumbered(parsed));
    }
}

#[test]
fn folders_fall_back_to_a_parent_or_drop_the_pane() {
    let (root, d) = dirs(&["a", "b"]);
    let file = d[0].join("file");
    std::fs::write(&file, "x").expect("write");
    let wide = root.path().join("é 日本");
    std::fs::create_dir(&wide).expect("mkdir");
    let cases: [(PathBuf, Option<&Path>); 10] = [
        (file.join("below"), Some(&d[0])),
        (d[0].join("nul\0byte"), Some(&d[0])),
        (d[1].join(""), Some(&d[1])),
        (wide.clone(), Some(&wide)),
        (d[1].clone(), Some(&d[1])),
        (d[0].join("gone").join("deeper"), Some(&d[0])),
        (file, Some(&d[0])),
        (root.path().join("gone"), Some(root.path())),
        (PathBuf::new(), None),
        (PathBuf::from("src"), None),
    ];
    for (folder, expected) in cases {
        let mut m = WorkspaceManager::new();
        let layout = of(vec![saved(leaf(1), &[(1, &folder)])]);
        m.restore_layout(&layout);
        let got: Vec<_> = m.workspaces().iter().map(|w| w.cwd.clone()).collect();
        let expected: Vec<_> = expected.map(Path::to_path_buf).into_iter().collect();
        assert_eq!(got, expected, "{folder:?}");
    }
}

#[test]
fn branch_stays_only_with_the_folder_it_was_saved_for() {
    let (_root, d) = dirs(&["a", "b"]);
    let (a, b) = (d[0].as_path(), d[1].as_path());
    let gone = a.join("gone");
    let layout = || split(0.5, leaf(1), leaf(2));
    // (what, first pane, second pane, active pane, branch, kept)
    let cases: [(&str, &Path, &Path, PaneId, &str, bool); 9] = [
        ("unchanged", a, b, 1, "feat/x", true),
        ("other pane fell back", a, &gone, 1, "feat/x", true),
        ("active fell back", &gone, b, 1, "feat/x", false),
        ("active dropped", Path::new(""), b, 1, "feat/x", false),
        ("bad active, unchanged", a, b, 9, "feat/x", true),
        ("bad active, fell back", &gone, b, 9, "feat/x", false),
        ("empty", a, b, 1, "", false),
        ("newline", a, b, 1, "a\nb", false),
        ("escape", a, b, 1, "a\u{1b}[2J", false),
    ];
    for (what, first, second, active, branch, kept) in cases {
        let mut ws = saved(layout(), &[(1, first), (2, second)]);
        ws.active_pane = active;
        ws.worktree_branch = Some(branch.into());
        let mut m = WorkspaceManager::new();
        assert_eq!(m.restore_layout(&of(vec![ws])), 1, "{what}");
        let expected = kept.then(|| branch.to_string());
        assert_eq!(m.workspaces()[0].worktree_branch, expected, "{what}");
    }
}

#[test]
fn names_are_cleaned_like_new_ones() {
    let (_root, d) = dirs(&["a"]);
    let long = "n".repeat(MAX_WORKSPACE_NAME_CHARS + 9);
    let wide = "é".repeat(MAX_WORKSPACE_NAME_CHARS + 9);
    for (raw, clean) in [
        ("  two words ", "two words"),
        ("a\u{1b}\nb", "ab"),
        (" \t ", "workspace"),
        (long.as_str(), &long[..MAX_WORKSPACE_NAME_CHARS]),
        (
            wide.as_str(),
            &wide[..MAX_WORKSPACE_NAME_CHARS * 'é'.len_utf8()],
        ),
    ] {
        let mut ws = all_in(leaf(1), 1, &d[0]);
        ws.name = raw.into();
        let mut m = WorkspaceManager::new();
        m.restore_layout(&of(vec![ws]));
        assert_eq!(m.workspaces()[0].name, clean);
    }
}

#[cfg(unix)]
#[test]
fn a_folder_that_is_not_utf8_is_left_out_of_the_save() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let (root, d) = dirs(&["a"]);
    let odd = root.path().join(OsStr::from_bytes(b"odd\xff"));
    // Some filesystems refuse such a name; the save only reads the stored path.
    let mut m = WorkspaceManager::new();
    let (mixed, p1) = m.create_workspace("mixed", d[0].clone());
    let p2 = m
        .split_pane(mixed, p1, SplitAxis::Horizontal)
        .expect("split");
    let (only, _) = m.create_workspace("only", odd.clone());
    let space = m.workspace_mut(mixed).expect("ws");
    space.panes.get_mut(&p2).expect("pane").cwd = odd;

    m.select_workspace(only).expect("select");
    let form = m.saved_layout();
    serde_json::to_string(&form).expect("serialize");
    assert_eq!(form.active, 0);
    assert_eq!(
        form.workspaces,
        [{
            let mut ws = saved(leaf(p1), &[(p1, &d[0])]);
            ws.name = "mixed".into();
            ws.active_pane = p1;
            ws
        }]
    );
}

/// Every tree of at most `height` splits over the given leaves and ratios.
fn trees(height: usize, ids: &[PaneId], ratios: &[f32]) -> Vec<SplitNode> {
    let mut all: Vec<_> = ids.iter().map(|id| leaf(*id)).collect();
    if height > 0 {
        let below = trees(height - 1, ids, ratios);
        for ratio in ratios {
            for first in &below {
                for second in &below {
                    all.push(split(*ratio, first.clone(), second.clone()));
                }
            }
        }
    }
    all
}

fn ratios_in_range(node: &SplitNode) -> bool {
    match node {
        SplitNode::Leaf(_) => true,
        SplitNode::Split {
            ratio,
            first,
            second,
            ..
        } => (0.1..=0.9).contains(ratio) && ratios_in_range(first) && ratios_in_range(second),
    }
}

#[test]
fn every_small_broken_tree_restores_to_a_sound_one() {
    let (_root, d) = dirs(&["a", "b"]);
    let (a, b) = (d[0].as_path(), d[1].as_path());
    let mut layouts = trees(2, &[1, 2, 9], &[f32::NAN, -1.0, 2.0]);
    layouts.extend(trees(3, &[1, 9], &[f32::NEG_INFINITY]));
    assert_eq!(layouts.len(), 2_703 + 1_446);
    for tree in layouts {
        // Each known pane once, in the order it is first named.
        let mut named = Vec::new();
        leaves(&tree, &mut named);
        let mut expected: Vec<&Path> = Vec::new();
        for (n, id) in named.iter().enumerate() {
            if *id != 9 && !named[..n].contains(id) {
                expected.push(if *id == 1 { a } else { b });
            }
        }
        let what = format!("{tree:?}");

        let mut m = WorkspaceManager::new();
        m.restore_layout(&of(vec![saved(tree, &[(1, a), (2, b)])]));
        let form = m.saved_layout();
        let got: Vec<&Path> = form.workspaces.first().map_or_else(Vec::new, |ws| {
            assert!(ratios_in_range(&ws.layout), "{what}");
            assert!(ws.panes.contains_key(&ws.active_pane), "{what}");
            let mut order = Vec::new();
            leaves(&ws.layout, &mut order);
            assert_eq!(order.len(), ws.panes.len(), "{what}");
            order.iter().map(|id| ws.panes[id].as_path()).collect()
        });
        assert_eq!(got, expected, "{what}");

        let mut again = WorkspaceManager::new();
        again.restore_layout(&form);
        assert_eq!(renumbered(again.saved_layout()), renumbered(form), "{what}");
    }
}

#[test]
fn a_save_that_loses_the_active_pane_keeps_the_branch_only_for_the_same_folder() {
    let (_root, d) = dirs(&["a", "b"]);
    for (folder, kept) in [(&d[0], true), (&d[1], false)] {
        let mut m = WorkspaceManager::new();
        let (ws, mut pane) = m.create_workspace("w", d[0].clone());
        for _ in 0..41 {
            pane = m
                .split_pane(ws, pane, SplitAxis::Horizontal)
                .expect("split");
        }
        m.set_pane_cwd(ws, pane, folder.clone());
        m.workspace_mut(ws).expect("ws").worktree_branch = Some("feat/x".into());
        let form = m.saved_layout();
        let expected = kept.then(|| "feat/x".to_string());
        assert_eq!(form.workspaces[0].worktree_branch, expected, "{folder:?}");
    }
}
