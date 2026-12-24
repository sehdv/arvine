//! A worktree opens as a pane: no workspace is made for it.

use arvine_mux::git::parse_worktree_porcelain;
use arvine_mux::workspace::WorkspaceManager;

/// `worktrees_view.rs` without its tests, comments and whitespace (so CRLF does not matter).
fn view() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gui/worktrees_view.rs");
    let src = std::fs::read_to_string(path).expect("worktrees_view.rs");
    src.split("#[cfg(test)]")
        .next()
        .unwrap_or_default()
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .flat_map(str::split_whitespace)
        .collect()
}

fn between<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
    let (_, rest) = src.split_once(from).expect(from);
    rest.split_once(to).expect(to).0
}

fn check(body: &str, wanted: &[&str], unwanted: &[&str]) {
    for part in wanted {
        assert!(body.contains(part), "missing {part} in {body}");
    }
    for part in unwanted {
        assert!(!body.contains(part), "{part} in {body}");
    }
}

#[test]
fn a_row_opens_or_focuses_a_pane_and_an_error_changes_nothing_else() {
    let src = view();
    let row = between(
        &src,
        "fnopen_or_switch_worktree(",
        "fnremove_worktree_entry(",
    );
    check(
        row,
        &[".open_folder(&wt.path);"],
        // git is read by the background refresh, never here on the UI thread.
        &[
            "inspect_git",
            "set_workspace_git",
            "canonicalize",
            "workspaces()",
            "select_workspace",
            "worktree_branch",
        ],
    );
    let (before, err) = row.split_once("Err(err)=>").expect("error arm");
    // Everything a failure must not do sits in the success arm, and only there.
    check(
        before,
        &["Ok(_)=>{self.worktree_status=None;self.wiring.tab.leave();self.poll_dirty_events();window.focus(&self.focus_handle,cx);}"],
        &[],
    );
    assert_eq!(row.matches("tab.leave").count(), 1);
    check(
        err,
        &["self.worktree_status=Some(err)", "cx.notify();"],
        &["tab.leave", "focus", "poll_dirty_events"],
    );
}

#[test]
fn a_new_worktree_opens_a_pane_and_stores_what_was_read() {
    let src = view();
    let create = between(
        &src,
        "fncreate_worktree_async(",
        "fnopen_or_switch_worktree(",
    );
    check(
        create,
        &[
            "mgr.open_folder(&alloc.path)?",
            "mgr.set_workspace_git(ws_id,&alloc.path,g)",
            "mgr.set_workspace_worktrees(ws_id,&alloc.path,w)",
            "finished_by(&slug)",
        ],
        &["worktree_branch", "workspace_mut"],
    );
    let (_, err) = create.split_once("Err(err)=>").expect("error arm");
    check(err, &["this.worktree_status=Some(err)"], &["show_menu"]);
}

#[test]
fn only_the_window_keeping_workspace_is_still_created() {
    let src = view();
    assert_eq!(src.matches("create_workspace").count(), 1);
    assert!(src.contains("mgr.create_workspace(\"main\".to_string(),main.clone());"));
}

/// A new worktree relies on it: the workspace returned is at the folder as given, so its list is kept.
#[test]
fn what_was_read_is_stored_in_the_workspace_returned() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (start, wt) = (dir.path().join("main"), dir.path().join("wt \u{e9} x"));
    std::fs::create_dir_all(&start).expect("mkdir");
    std::fs::create_dir_all(&wt).expect("mkdir");
    for has_workspace in [false, true] {
        let mut mgr = WorkspaceManager::new();
        if has_workspace {
            mgr.create_workspace("w", start.clone());
        }
        let (ws, _) = mgr.open_folder(&wt).expect("open");
        let list = parse_worktree_porcelain("worktree /r\n");
        assert!(
            mgr.set_workspace_worktrees(ws, &wt, list),
            "has a workspace: {has_workspace}"
        );
        assert_eq!(mgr.workspaces().len(), 1);
    }
}
