use arvine_mux::git::{parse_pull_requests_json, parse_worktree_porcelain};
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};
use std::path::PathBuf;

fn dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let t = tempfile::tempdir().expect("tmp");
    let a = t.path().join("a");
    let b = t.path().join("b");
    std::fs::create_dir(&a).expect("a");
    std::fs::create_dir(&b).expect("b");
    (t, a, b)
}

#[test]
fn active_pane_update_moves_workspace_and_start_stays() {
    let (_t, a, b) = dirs();
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", a.clone());
    let rev = m.revision();
    assert!(m.set_pane_cwd(ws, p, b.clone()));
    assert!(m.revision() > rev);
    let w = m.workspace(ws).expect("ws");
    assert_eq!(w.cwd, b);
    assert_eq!(w.panes[&p].cwd, b);
    assert_eq!(w.panes[&p].start_cwd, a);
}

#[test]
fn non_directory_and_equal_values_are_ignored() {
    let (t, a, b) = dirs();
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", a);
    assert!(m.set_pane_cwd(ws, p, b.clone()));
    let rev = m.revision();
    assert!(!m.set_pane_cwd(ws, p, t.path().join("nope")));
    assert!(!m.set_pane_cwd(ws, p, b));
    assert!(!m.set_pane_cwd(ws, 999, t.path().to_path_buf()));
    assert!(!m.set_pane_cwd(999, p, t.path().to_path_buf()));
    assert_eq!(m.revision(), rev);
}

#[test]
fn split_inherits_live_cwd() {
    let (_t, a, b) = dirs();
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", a.clone());
    m.set_pane_cwd(ws, p, b.clone());
    let n = m.split_pane(ws, p, SplitAxis::Horizontal).expect("split");
    let w = m.workspace(ws).expect("ws");
    assert_eq!(w.panes[&n].cwd, b);
    assert_eq!(w.panes[&n].start_cwd, a);
    assert_eq!(w.cwd, b);
}

#[test]
fn background_pane_does_not_move_workspace_until_focused() {
    let (_t, a, b) = dirs();
    let mut m = WorkspaceManager::new();
    let (ws, p1) = m.create_workspace("w", a.clone());
    let p2 = m.split_pane(ws, p1, SplitAxis::Horizontal).expect("split");
    assert!(m.set_pane_cwd(ws, p1, b.clone()));
    assert_eq!(m.workspace(ws).expect("ws").cwd, a, "p2 is active");
    m.focus_pane(ws, p1).expect("focus");
    assert_eq!(m.workspace(ws).expect("ws").cwd, b);
    m.focus_pane(ws, p2).expect("focus");
    assert_eq!(m.workspace(ws).expect("ws").cwd, a);
}

#[test]
fn closing_active_pane_resyncs_workspace_cwd() {
    let (_t, a, b) = dirs();
    let mut m = WorkspaceManager::new();
    let (ws, p1) = m.create_workspace("w", a);
    let p2 = m.split_pane(ws, p1, SplitAxis::Horizontal).expect("split");
    m.set_pane_cwd(ws, p1, b.clone());
    m.close_pane(ws, p2).expect("close");
    assert_eq!(m.workspace(ws).expect("ws").cwd, b);
}

#[test]
fn ls_json_carries_live_and_start_cwd() {
    let (_t, a, b) = dirs();
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", a.clone());
    m.set_pane_cwd(ws, p, b.clone());
    let v = serde_json::to_value(m.workspace(ws).expect("ws")).expect("json");
    let pane = &v["panes"][p.to_string()];
    assert_eq!(pane["cwd"], serde_json::to_value(&b).expect("b"));
    assert_eq!(pane["start_cwd"], serde_json::to_value(&a).expect("a"));
}

#[test]
fn a_directory_change_drops_the_lists_of_the_old_one() {
    let (_t, a, b) = dirs();
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", a.clone());
    let prs = parse_pull_requests_json(
        r#"[{"number":1,"title":"t","state":"OPEN","url":"u","headRefName":"h"}]"#,
    );
    m.set_workspace_prs(ws, prs.expect("prs"));
    m.set_workspace_worktrees(ws, parse_worktree_porcelain("worktree /a\n"));
    let lens = |m: &WorkspaceManager| {
        let w = m.workspace(ws).expect("ws");
        (w.prs.len(), w.worktrees.len())
    };
    // Another pane in the same directory keeps them, also while another workspace is active.
    m.split_pane(ws, p, SplitAxis::Horizontal).expect("split");
    m.create_workspace("x", a);
    m.focus_pane(ws, p).expect("focus");
    assert_eq!(lens(&m), (1, 1));
    m.create_workspace("y", b.clone());
    assert!(m.set_pane_cwd(ws, p, b));
    assert_eq!(lens(&m), (0, 0));
}
