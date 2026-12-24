//! The branch shown on a pane's row is the one `git branch --show-current` names, whatever
//! other refs the repository holds.
#![allow(warnings, clippy::all)]

use std::path::Path;
use std::process::Command;

use arvine_mux::git::{folder_git, FolderGit};

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("git runs");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {err}");
    String::from_utf8(out.stdout)
        .expect("utf-8")
        .trim()
        .to_string()
}

/// A repository on `branch` with one commit and one changed line.
fn repo(branch: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(
        root,
        &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
    );
    for (key, value) in [
        ("user.email", "t@example.com"),
        ("user.name", "t"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(root, &["config", key, value]);
    }
    std::fs::write(root.join("f"), "a\n").expect("write");
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "c"]);
    std::fs::write(root.join("f"), "a\nb\n").expect("write");
    dir
}

/// Written as a file: some git versions refuse to make a ref with such a name.
fn put_ref(root: &Path, name: &str) {
    let sha = git(root, &["rev-parse", "--verify", "HEAD"]);
    let path = root.join(".git").join(name);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, format!("{sha}\n")).expect("ref");
}

fn check(root: &Path, case: &str) {
    let shown = git(root, &["branch", "--show-current"]);
    let want = FolderGit {
        branch: Some(shown).filter(|b| !b.is_empty()),
        insertions: 1,
        deletions: 0,
    };
    assert_eq!(folder_git(root), Some(want), "{case}");
}

#[test]
fn a_stray_branch_called_head_does_not_hide_the_branch() {
    let dir = repo("main");
    put_ref(dir.path(), "refs/heads/HEAD");
    let found = folder_git(dir.path()).expect("a repository");
    assert_eq!(found.branch.as_deref(), Some("main"));
}

#[test]
fn no_other_ref_changes_the_branch_that_is_shown() {
    let strays = [
        "refs/heads/HEAD",
        "refs/tags/HEAD",
        "refs/remotes/HEAD",
        "refs/remotes/HEAD/HEAD",
        "refs/remotes/origin/HEAD",
        "refs/tags/same",
        "refs/heads/heads/same",
    ];
    let mut cases = 0;
    for branch in ["same", "feat/x", "HEADS/same", "\u{432}\u{435}\u{442}"] {
        for stray in strays {
            let dir = repo(branch);
            let root = dir.path();
            check(root, &format!("{branch}, no stray ref"));
            put_ref(root, stray);
            check(root, &format!("{branch}, {stray}"));
            cases += 1;
        }
    }
    assert_eq!(cases, 28);
}

#[test]
fn keeps_a_detached_head_without_a_branch() {
    for stray in [None, Some("refs/heads/HEAD"), Some("refs/tags/HEAD")] {
        let dir = repo("main");
        let root = dir.path();
        git(root, &["checkout", "-q", "--detach"]);
        if let Some(name) = stray {
            put_ref(root, name);
        }
        check(root, &format!("detached, {stray:?}"));
        assert_eq!(folder_git(root).expect("a repository").branch, None);
    }
}

#[test]
fn keeps_a_folder_outside_any_repository_without_facts() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(folder_git(dir.path()), None);
    assert_eq!(folder_git(&dir.path().join("gone")), None);
}
