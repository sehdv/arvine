use arvine_mux::git::{
    list_pull_requests, parse_pull_requests_json, parse_worktree_porcelain, GitSummary,
    PullRequestInfo,
};
use arvine_mux::workspace::{WorkspaceId, WorkspaceManager};

fn rows(extra: &str) -> Vec<PullRequestInfo> {
    let row = format!(
        r#"[{{"number":1,"title":"t","state":"OPEN","url":"u","headRefName":"b"{extra}}}]"#
    );
    parse_pull_requests_json(&row).expect("parse")
}

fn workspace() -> (WorkspaceManager, WorkspaceId, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tmp");
    let mut m = WorkspaceManager::new();
    let (ws, _) = m.create_workspace("w", dir.path().into());
    (m, ws, dir)
}

fn error(m: &WorkspaceManager, ws: WorkspaceId) -> Option<&str> {
    m.workspace(ws).expect("ws").prs_error.as_deref()
}

#[test]
fn a_failed_listing_is_kept_until_one_succeeds() {
    let (mut m, ws, dir) = workspace();
    assert!(m.set_workspace_prs(ws, dir.path(), Err("offline".into())));
    assert_eq!(error(&m, ws), Some("offline"));
    let rev = m.revision();
    assert!(!m.set_workspace_prs(ws, dir.path(), Err("offline".into())));
    assert_eq!(m.revision(), rev);
    assert!(m.set_workspace_prs(ws, dir.path(), Err("timed out".into())));
    // An empty answer is a success.
    assert!(m.set_workspace_prs(ws, dir.path(), Ok(Vec::new())));
    assert_eq!(error(&m, ws), None);
    assert!(!m.set_workspace_prs(ws, dir.path(), Ok(Vec::new())));
    assert!(!m.set_workspace_prs(999, dir.path(), Err("x".into())));
}

#[test]
fn a_failure_keeps_the_older_list() {
    let (mut m, ws, dir) = workspace();
    assert!(m.set_workspace_prs(ws, dir.path(), Ok(rows(""))));
    assert!(m.set_workspace_prs(ws, dir.path(), Err("offline".into())));
    assert_eq!(m.workspace(ws).expect("ws").prs, rows(""));
    assert!(m.set_workspace_prs(ws, dir.path(), Ok(rows(""))));
    assert_eq!(error(&m, ws), None);
}

#[test]
fn the_error_is_dropped_with_its_directory_and_never_serialized() {
    let (mut m, ws, dir) = workspace();
    let pane = m.workspace(ws).expect("ws").active_pane;
    m.set_workspace_prs(ws, dir.path(), Err("offline".into()));
    let json = serde_json::to_string(m.workspace(ws).expect("ws")).expect("json");
    assert!(!json.contains("offline"), "{json}");
    let other = dir.path().join("b");
    std::fs::create_dir(&other).expect("dir");
    assert!(m.set_pane_cwd(ws, pane, other));
    assert_eq!(error(&m, ws), None);
}

#[test]
fn the_changed_file_count_is_read_and_optional() {
    assert_eq!(rows(r#","changedFiles":7"#)[0].changed_files, Some(7));
    assert_eq!(rows("")[0].changed_files, None);
}

#[test]
fn a_late_result_for_a_directory_the_workspace_left_is_dropped() {
    let (mut m, ws, dir) = workspace();
    let pane = m.workspace(ws).expect("ws").active_pane;
    let other = dir.path().join("b");
    std::fs::create_dir(&other).expect("dir");
    assert!(m.set_pane_cwd(ws, pane, other));
    let rev = m.revision();
    let git = GitSummary {
        branch: None,
        insertions: 0,
        deletions: 0,
        files: Vec::new(),
        unified_diff: String::new(),
    };
    assert!(!m.set_workspace_git(ws, dir.path(), git));
    let trees = parse_worktree_porcelain("worktree /a\n");
    assert!(!m.set_workspace_worktrees(ws, dir.path(), trees));
    assert!(!m.set_workspace_prs(ws, dir.path(), Ok(rows(""))));
    assert!(!m.set_workspace_prs(ws, dir.path(), Err("offline".into())));
    let w = m.workspace(ws).expect("ws");
    assert!(w.git.is_none() && w.worktrees.is_empty() && w.prs.is_empty());
    assert_eq!((w.prs_error.as_deref(), m.revision()), (None, rev));
}

#[test]
fn a_missing_gh_is_named_and_a_missing_directory_is_not_blamed_on_it() {
    // PATH is for the whole process; nothing else in this file runs a program.
    std::env::set_var("PATH", "no-such-folder");
    let dir = tempfile::tempdir().expect("tmp");
    assert_eq!(
        list_pull_requests(dir.path()),
        Err("gh was not found".into())
    );
    let gone = list_pull_requests(&dir.path().join("deleted")).expect_err("no directory");
    assert_ne!(gone, "gh was not found");
}
