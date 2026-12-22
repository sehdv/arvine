//! Regressions: a worktree whose folder was deleted from disk is still listed, with a "prunable"
//! badge and a remove button. With the Prune button gone, that button is the only way to clear
//! the row, so it must work. Each check accepts a fix in the git helpers or in the view.

use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::git::{check_removable, list_worktrees, remove_worktree};

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn demo_repo(dir: &Path) -> PathBuf {
    let repo = dir.join("demo");
    std::fs::create_dir_all(&repo).expect("mkdir");
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a").expect("write");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    repo
}

/// The view treats a missing worktree apart in its remove button or removal code.
fn view_handles_missing_folders() -> bool {
    let path = format!("{}/src/gui/worktrees_view.rs", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(&path).expect("read view");
    let part = |from: &str, to: &str| {
        let (_, rest) = src.split_once(from).expect("start marker");
        rest.split_once(to).expect("end marker").0.to_string()
    };
    let removal = part("fn remove_worktree_entry(", "fn worktree_statuses(");
    let button = part("crate::opener::show_folder(", "\"Remove worktree\"");
    ["prunable", "exists()", "is_dir()"]
        .iter()
        .any(|t| removal.contains(t) || button.contains(t))
}

/// Removes the listed worktree at `listed` with the calls the remove button makes.
fn press_remove(repo: &Path, listed: &Path) -> Result<(), String> {
    if view_handles_missing_folders() {
        return remove_worktree(repo, listed, false);
    }
    check_removable(listed)?;
    remove_worktree(listed, listed, false)
}

fn prunable(repo: &Path) -> Vec<PathBuf> {
    let list = list_worktrees(repo).expect("list");
    list.into_iter()
        .filter(|w| w.prunable)
        .map(|w| w.path)
        .collect()
}

#[test]
fn remove_button_clears_a_worktree_deleted_from_disk() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let wt = dir.path().join("wt");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "x", &wt.to_string_lossy()],
    );
    std::fs::remove_dir_all(&wt).expect("delete folder");
    let listed = prunable(&repo);
    assert_eq!(listed.len(), 1, "the row is still listed");
    assert_eq!(press_remove(&repo, &listed[0]), Ok(()));
    assert!(prunable(&repo).is_empty());
}

#[test]
fn git_itself_can_remove_a_worktree_deleted_from_disk() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let wt = dir.path().join("wt");
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "x", &wt.to_string_lossy()],
    );
    std::fs::remove_dir_all(&wt).expect("delete folder");
    assert_eq!(remove_worktree(&repo, &prunable(&repo)[0], false), Ok(()));
    assert!(prunable(&repo).is_empty());
}

#[test]
fn remove_button_clears_every_kind_of_missing_worktree() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let group = dir.path().join("demo-wt");
    let plain = dir.path().join("plain");
    let nested = group.join("nested");
    let detached = group.join("detached head");
    for (path, how) in [
        (&plain, &["-b", "p"][..]),
        (&nested, &["-b", "n"]),
        (&detached, &["--detach"]),
    ] {
        let path = path.to_string_lossy();
        let mut args = vec!["worktree", "add", "-q"];
        args.extend(how);
        args.push(&path);
        git(&repo, &args);
    }
    // One folder deleted alone, two together with their parent.
    std::fs::remove_dir_all(&plain).expect("delete folder");
    std::fs::remove_dir_all(&group).expect("delete parent");
    let listed = prunable(&repo);
    assert_eq!(listed.len(), 3, "the rows are still listed");
    let failed: Vec<String> = listed
        .iter()
        .filter_map(|wt| {
            let err = press_remove(&repo, wt).err()?;
            Some(format!("{}: {err}", wt.display()))
        })
        .collect();
    assert!(
        failed.is_empty(),
        "rows that cannot be cleared: {failed:#?}"
    );
    assert!(prunable(&repo).is_empty());
}
