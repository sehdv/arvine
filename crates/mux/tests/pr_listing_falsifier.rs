//! A pull request listing that could not even start must not look like an empty one.

use std::path::Path;
use std::sync::Once;

use arvine_mux::git::list_pull_requests;
use arvine_mux::workspace::WorkspaceManager;

/// From here on no program is found by its name, in every test of this file.
fn without_gh() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| std::env::set_var("PATH", "no-such-folder"));
}

/// What the workspace says went wrong with a listing in `cwd`.
fn said(cwd: &Path) -> Option<String> {
    let mut manager = WorkspaceManager::new();
    let (id, _) = manager.create_workspace("w", cwd.into());
    manager.set_workspace_prs(id, cwd, list_pull_requests(cwd));
    manager.workspace(id).expect("workspace").prs_error.clone()
}

#[test]
fn a_missing_gh_is_an_error_not_an_empty_list() {
    without_gh();
    let dir = tempfile::tempdir().expect("tmp");
    let listed = list_pull_requests(dir.path());
    assert!(listed.is_err(), "{listed:?}");
}

#[test]
fn every_listing_that_could_not_start_says_so() {
    without_gh();
    let dir = tempfile::tempdir().expect("tmp");
    let silent: Vec<_> = [dir.path().to_path_buf(), dir.path().join("deleted")]
        .into_iter()
        .filter(|cwd| said(cwd).is_none_or(|why| why.is_empty()))
        .collect();
    assert!(silent.is_empty(), "looks like an empty list: {silent:?}");
}
