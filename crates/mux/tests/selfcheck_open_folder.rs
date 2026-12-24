use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId, WorkspaceManager};
use std::path::{Path, PathBuf};

/// repo/{.git/, src/, nested/{.git/, deep/}, wt/{.git file, src/}}, plain/sub, other, "ünï code".
fn tree() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().expect("tmp");
    let root = t.path().to_path_buf();
    for d in [
        "repo/.git",
        "repo/src",
        "repo/nested/.git",
        "repo/nested/deep",
        "repo/wt/src",
        "plain/sub",
        "other",
        "ünï code/in side/.git",
    ] {
        std::fs::create_dir_all(root.join(d)).expect("dir");
    }
    std::fs::write(root.join("repo/wt/.git"), "gitdir: x").expect("git file");
    std::fs::write(root.join("file"), "x").expect("file");
    (t, root)
}

/// A manager whose only pane is in `cwd`, plus a focused second pane in "other".
fn with_pane(root: &Path, cwd: &str) -> (WorkspaceManager, WorkspaceId, PaneId) {
    let mut m = WorkspaceManager::new();
    let (ws, pane) = m.create_workspace("w", root.join(cwd));
    m.new_pane_in(&root.join("other")).expect("other");
    (m, ws, pane)
}

fn count(m: &WorkspaceManager) -> usize {
    m.workspaces().iter().map(|w| w.panes.len()).sum()
}

#[test]
fn which_pane_counts_as_being_in_a_folder() {
    let (_t, root) = tree();
    let cases = [
        ("repo", "repo", true),
        ("repo/src", "repo", true),
        ("repo/wt/src", "repo/wt", true),
        ("repo/wt", "repo/wt", true),
        ("plain", "plain/", true),
        ("repo", "repo/", true),
        ("ünï code/in side", "ünï code/in side", true),
        ("plain/sub", "plain", false),
        ("repo/wt/src", "repo", false),
        ("repo/nested/deep", "repo", false),
        ("repo/nested", "repo", false),
        ("repo", "repo/wt", false),
        ("repo", "repo/src", false),
        ("repo/gone", "repo", true),
        ("gone", "repo", false),
    ];
    for (cwd, folder, there) in cases {
        let (mut m, ws, pane) = with_pane(&root, cwd);
        let before = count(&m);
        let got = m.open_folder(&root.join(folder)).expect(folder);
        assert_eq!(got == (ws, pane), there, "{cwd} for {folder}");
        assert_eq!(
            count(&m),
            before + usize::from(!there),
            "{cwd} for {folder}"
        );
        let w = m.workspace(got.0).expect("ws");
        assert_eq!(w.active_pane, got.1, "{cwd} for {folder}");
        assert_eq!(m.active_workspace_id(), Some(got.0));
    }
}

#[cfg(windows)]
#[test]
fn letter_case_does_not_matter_on_windows() {
    let (_t, root) = tree();
    let (mut m, ws, pane) = with_pane(&root, "repo");
    assert_eq!(m.open_folder(&root.join("REPO")), Ok((ws, pane)));
}

#[test]
fn new_pane_takes_the_folder_and_leaves_the_others_alone() {
    let (_t, root) = tree();
    let mut m = WorkspaceManager::new();
    let (ws, first) = m.create_workspace("w", root.join("repo"));
    let low = m.split_pane(ws, first, SplitAxis::Vertical).expect("v");
    let third = m.split_pane(ws, low, SplitAxis::Vertical).expect("v");
    let before = m.workspace(ws).expect("ws").panes.clone();
    let folder = root.join("repo").join("");
    let (got_ws, new) = m.new_pane_in(&folder).expect("new");
    assert_eq!(got_ws, ws);
    let w = m.workspace(ws).expect("ws");
    let pane = &w.panes[&new];
    assert_eq!(pane.cwd.as_os_str(), folder.as_os_str());
    assert_eq!(pane.start_cwd.as_os_str(), folder.as_os_str());
    assert!(pane.launch.is_none() && pane.spawned_by.is_none());
    assert_eq!((w.active_pane, &w.cwd), (new, &folder));
    assert_eq!(w.panes.len(), before.len() + 1);
    for id in [first, low, third] {
        assert_eq!(w.panes[&id], before[&id]);
    }
}

#[test]
fn no_workspace_makes_one_named_after_the_folder() {
    let (_t, root) = tree();
    for open in [WorkspaceManager::new_pane_in, WorkspaceManager::open_folder] {
        let mut m = WorkspaceManager::new();
        let folder = root.join("ünï code");
        let (ws, pane) = open(&mut m, &folder).expect("open");
        let w = m.workspace(ws).expect("ws");
        assert_eq!(w.name, "ünï code");
        assert_eq!(w.panes[&pane].cwd, folder);
        assert_eq!((count(&m), m.active_workspace_id()), (1, Some(ws)));
    }
}

#[test]
fn a_missing_folder_or_a_file_changes_nothing() {
    let (_t, root) = tree();
    let (mut m, ws, _) = with_pane(&root, "repo/gone");
    let before = m.workspace(ws).expect("ws").clone();
    let rev = m.revision();
    for name in ["repo/gone", "file", "no\nwhere"] {
        for open in [WorkspaceManager::new_pane_in, WorkspaceManager::open_folder] {
            let err = open(&mut m, &root.join(name)).expect_err(name);
            assert!(err.contains(&name[name.len() - 4..]), "{err}");
            assert!(!err.contains('\n'), "{err}");
        }
    }
    assert_eq!(m.revision(), rev);
    assert_eq!(m.workspace(ws), Some(&before));
    assert!(WorkspaceManager::new()
        .open_folder(&root.join("file"))
        .is_err());
}

#[test]
fn the_focused_pane_wins_then_the_active_workspace() {
    let (_t, root) = tree();
    let repo = root.join("repo");
    let mut m = WorkspaceManager::new();
    let (far, far_pane) = m.create_workspace("far", repo.clone());
    let (near, one) = m.create_workspace("near", repo.clone());
    let two = m
        .split_pane(near, one, SplitAxis::Horizontal)
        .expect("split");
    assert_eq!(m.open_folder(&repo), Ok((near, two)));
    m.focus_pane(near, one).expect("focus");
    assert_eq!(m.open_folder(&repo), Ok((near, one)));
    m.new_pane_in(&root.join("other")).expect("other");
    assert_eq!(m.open_folder(&repo), Ok((near, one)));
    m.close_workspace(near).expect("close");
    m.create_workspace("third", root.join("plain"));
    assert_eq!(m.open_folder(&repo), Ok((far, far_pane)));
    assert_eq!(m.active_workspace_id(), Some(far));
}
