//! Folders are compared resolved: across workspaces, after a change, and after a reload.

use std::path::{Path, PathBuf};

use arvine_mux::git::parse_worktree_porcelain;
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId, WorkspaceManager};

#[cfg(windows)]
fn make_link(target: &Path, link: &Path) {
    let out = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("run mklink");
    assert!(out.status.success(), "mklink: {out:?}");
}

#[cfg(unix)]
fn make_link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).expect("symlink");
}

/// Removes the link itself, not what it points at.
fn drop_link(link: &Path) {
    #[cfg(windows)]
    std::fs::remove_dir(link).expect("remove junction");
    #[cfg(unix)]
    std::fs::remove_file(link).expect("remove symlink");
}

/// The real temp folder without `\\?\`, holding `A/wt/in`, `B/wt` and `link` to `A`.
fn tree() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tmp");
    let real = std::fs::canonicalize(tmp.path()).expect("real");
    let real = real.to_str().expect("utf-8 temp folder");
    let base = PathBuf::from(real.strip_prefix(r"\\?\").unwrap_or(real));
    for dir in ["A/wt/in/deep", "B/wt", "plain"] {
        std::fs::create_dir_all(base.join(dir)).expect("mkdir");
    }
    make_link(&base.join("A"), &base.join("link"));
    (tmp, base)
}

fn list(mgr: &mut WorkspaceManager, ws: WorkspaceId, base: &Path, trees: &[&str]) {
    let text: String = trees
        .iter()
        .map(|t| format!("worktree {}\n\n", base.join(t).display()))
        .collect();
    let at = mgr.workspace(ws).expect("ws").cwd.clone();
    assert!(mgr.set_workspace_worktrees(ws, &at, parse_worktree_porcelain(&text)));
}

fn marked(mgr: &WorkspaceManager, ws: WorkspaceId, pane: PaneId) -> Option<PathBuf> {
    mgr.pane_worktree(ws, pane).map(|w| w.path.clone())
}

#[test]
fn a_workspace_without_the_worktree_looks_in_the_others() {
    let (_tmp, base) = tree();
    let trees = ["A", "A/wt", "A/wt/in"];
    for (folder, want) in [
        ("A", Some("A")),
        ("link/wt", Some("A/wt")),
        ("A/wt/in/deep", Some("A/wt/in")),
        ("link/wt/in", Some("A/wt/in")),
        ("plain", None),
        ("B/wt", None),
    ] {
        let mut mgr = WorkspaceManager::new();
        let (other, pane) = mgr.create_workspace("other", base.join(folder));
        let (lists, _) = mgr.create_workspace("lists", base.join("A"));
        list(&mut mgr, lists, &base, &trees);
        let want = want.map(|w| base.join(w));
        assert_eq!(marked(&mgr, other, pane), want, "{folder}");
    }
}

#[test]
fn the_own_list_is_asked_before_a_deeper_one_elsewhere() {
    let (_tmp, base) = tree();
    let mut mgr = WorkspaceManager::new();
    let (own, pane) = mgr.create_workspace("own", base.join("A/wt/in"));
    let (lists, _) = mgr.create_workspace("lists", base.join("A"));
    list(&mut mgr, own, &base, &["A"]);
    list(&mut mgr, lists, &base, &["A/wt/in"]);
    assert_eq!(marked(&mgr, own, pane), Some(base.join("A")));
}

#[test]
fn a_link_is_resolved_once_and_forgotten_with_its_last_user() {
    for close in [false, true] {
        let (_tmp, base) = tree();
        let mut mgr = WorkspaceManager::new();
        let (ws, first) = mgr.create_workspace("w", base.join("plain"));
        list(&mut mgr, ws, &base, &["A/wt", "B/wt"]);
        let pane = mgr
            .split_pane(ws, first, SplitAxis::Horizontal)
            .expect("split");
        mgr.focus_pane(ws, first).expect("focus");
        let typed = base.join("link/wt");
        assert!(mgr.set_pane_cwd(ws, pane, typed.clone()));
        assert_eq!(marked(&mgr, ws, pane), Some(base.join("A/wt")));

        drop_link(&base.join("link"));
        make_link(&base.join("B"), &base.join("link"));
        mgr.focus_pane(ws, first).expect("focus");
        assert_eq!(marked(&mgr, ws, pane), Some(base.join("A/wt")));

        let again = if close {
            mgr.close_pane(ws, pane).expect("close");
            mgr.split_pane(ws, first, SplitAxis::Horizontal)
                .expect("split")
        } else {
            assert!(mgr.set_pane_cwd(ws, pane, base.join("plain")));
            pane
        };
        mgr.focus_pane(ws, first).expect("focus");
        assert!(mgr.set_pane_cwd(ws, again, typed));
        assert_eq!(marked(&mgr, ws, again), Some(base.join("B/wt")), "{close}");
    }
}

#[test]
fn a_loaded_manager_compares_as_given_until_its_first_change() {
    let (_tmp, base) = tree();
    let mut mgr = WorkspaceManager::new();
    let (ws, plain) = mgr.create_workspace("w", base.join("A/wt"));
    list(&mut mgr, ws, &base, &["A/wt"]);
    let linked = mgr
        .split_pane(ws, plain, SplitAxis::Horizontal)
        .expect("split");
    mgr.focus_pane(ws, plain).expect("focus");
    assert!(mgr.set_pane_cwd(ws, linked, base.join("link/wt")));

    let saved = serde_json::to_string(&mgr).expect("save");
    let mut mgr: WorkspaceManager = serde_json::from_str(&saved).expect("load");
    let want = Some(base.join("A/wt"));
    assert_eq!(marked(&mgr, ws, plain), want);
    assert_eq!(marked(&mgr, ws, linked), None);
    mgr.focus_pane(ws, plain).expect("focus");
    assert_eq!(marked(&mgr, ws, linked), want);
}

#[test]
fn a_folder_that_is_not_there_is_compared_as_given() {
    let (_tmp, base) = tree();
    let mut mgr = WorkspaceManager::new();
    let (ws, pane) = mgr.create_workspace("w", base.join("A/wt/gone"));
    list(&mut mgr, ws, &base, &["A/wt", "missing"]);
    assert_eq!(marked(&mgr, ws, pane), Some(base.join("A/wt")));
    let (other, lost) = mgr.create_workspace("o", base.join("missing/src"));
    assert_eq!(marked(&mgr, other, lost), Some(base.join("missing")));
}
