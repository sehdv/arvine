//! Ahead/behind and dirty counts, and worktrees from a chosen or existing branch.

use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::git::{
    allocate_worktree_from, checkout_worktree, default_branch, parse_ahead_behind, worktree_status,
    WorktreeStatus,
};

fn git(cwd: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit(repo: &Path, name: &str, text: &str) {
    std::fs::write(repo.join(name), text).expect("write");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", name]);
}

fn demo_repo(dir: &Path) -> PathBuf {
    let repo = dir.join("demo");
    std::fs::create_dir_all(&repo).expect("mkdir");
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    commit(&repo, "a.txt", "one\ntwo\n");
    repo
}

#[test]
fn parses_left_right_counts_as_ahead_then_behind() {
    assert_eq!(parse_ahead_behind("2\t5"), Some((5, 2)));
    assert_eq!(parse_ahead_behind(""), None);
    assert_eq!(parse_ahead_behind("1"), None);
    assert_eq!(parse_ahead_behind("x 1"), None);
}

#[test]
fn status_counts_commits_against_main_and_uncommitted_lines() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    assert_eq!(worktree_status(&repo), Ok(WorktreeStatus::default()));

    git(&repo, &["checkout", "-q", "-b", "feat"]);
    commit(&repo, "b.txt", "b\n");
    commit(&repo, "c.txt", "c\n");
    git(&repo, &["checkout", "-q", "main"]);
    commit(&repo, "d.txt", "d\n");
    git(&repo, &["checkout", "-q", "feat"]);
    std::fs::write(repo.join("a.txt"), "one\nTWO\nthree\n").expect("write");

    let expected = WorktreeStatus {
        ahead: 2,
        behind: 1,
        insertions: 2,
        deletions: 1,
    };
    assert_eq!(worktree_status(&repo), Ok(expected));
}

#[test]
fn default_branch_falls_back_to_master_or_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    assert_eq!(default_branch(&repo).as_deref(), Some("refs/heads/main"));
    git(&repo, &["branch", "-m", "trunk"]);
    assert_eq!(default_branch(&repo), None);
    assert_eq!(worktree_status(&repo), Ok(WorktreeStatus::default()));
    git(&repo, &["branch", "master"]);
    assert_eq!(default_branch(&repo).as_deref(), Some("refs/heads/master"));
}

#[test]
fn status_handles_unborn_head_and_rejects_non_repositories() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert!(worktree_status(&dir.path().join("missing")).is_err());
    git(dir.path(), &["init", "-q"]);
    assert_eq!(worktree_status(dir.path()), Ok(WorktreeStatus::default()));
}

#[test]
fn creates_a_worktree_from_a_chosen_base_branch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    git(&repo, &["checkout", "-q", "-b", "base"]);
    commit(&repo, "b.txt", "b\n");
    let tip = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["checkout", "-q", "main"]);

    let alloc = allocate_worktree_from(&repo, "next", "base").expect("alloc");
    assert_eq!(alloc.branch.as_deref(), Some("arvine/next"));
    assert_eq!(git(&alloc.path, &["rev-parse", "HEAD"]), tip);
    assert!(allocate_worktree_from(&repo, "next", "base").is_err());
}

#[test]
fn checks_out_an_existing_branch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    git(&repo, &["branch", "feat/x"]);

    let alloc = checkout_worktree(&repo, "feat/x").expect("checkout");
    assert!(alloc.path.ends_with("arvine-feat-x"));
    assert_eq!(git(&alloc.path, &["branch", "--show-current"]), "feat/x");
    // Already checked out, here and in the main worktree.
    assert!(checkout_worktree(&repo, "feat/x").is_err());
    assert!(checkout_worktree(&repo, "main").is_err());
}

#[test]
fn rejects_names_that_are_not_branches() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    git(&repo, &["tag", "v1"]);
    for name in ["", "-f", "--detach", "HEAD", "v1", "main~0", "nope"] {
        assert!(allocate_worktree_from(&repo, "s", name).is_err(), "{name}");
        assert!(checkout_worktree(&repo, name).is_err(), "{name}");
    }
    assert!(!dir.path().join("demo-wt").join("arvine-s").exists());
}

#[test]
fn chosen_base_and_checkout_need_a_repository() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert!(allocate_worktree_from(dir.path(), "s", "main").is_err());
    assert!(checkout_worktree(dir.path(), "main").is_err());
}
