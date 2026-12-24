//! A HEAD outside refs/heads does not hide the changes.

use std::path::Path;
use std::process::Command;

use arvine_mux::git::inspect_git;

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// One committed line in `a`, then one staged and one unstaged line on top.
fn changed(dir: &Path) {
    git(dir, &["init", "-q"]);
    git(dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    std::fs::write(dir.join("a"), "one\n").expect("write");
    git(dir, &["add", "a"]);
    git(dir, &["commit", "-qm", "init"]);
    std::fs::write(dir.join("a"), "one\ntwo\n").expect("write");
    git(dir, &["add", "a"]);
    std::fs::write(dir.join("a"), "one\ntwo\nthree\n").expect("write");
}

#[test]
fn the_same_changes_are_read_wherever_head_points() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    changed(dir);
    // HEAD's ref, and the branch that is; packed refs as after a fetch or gc.
    let heads = [
        ("refs/tags/light", None),
        ("refs/tags/annotated", None),
        ("refs/remotes/origin/main", None),
        ("refs/notes/x", None),
        ("refs/heads/main", Some("main")),
    ];
    git(dir, &["tag", "light"]);
    git(dir, &["tag", "-am", "a", "annotated"]);
    git(dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(dir, &["update-ref", "refs/notes/x", "HEAD"]);
    git(dir, &["pack-refs", "--all"]);
    for (head, branch) in heads {
        git(dir, &["symbolic-ref", "HEAD", head]);
        let got = inspect_git(dir).unwrap_or_else(|e| panic!("{head}: {e}"));
        assert_eq!(got.branch.as_deref(), branch, "{head}");
        assert_eq!((got.insertions, got.deletions), (2, 0), "{head}");
        assert_eq!(got.files.len(), 1, "{head}");
        assert!(got.unified_diff.contains("+three"), "{head}");
    }
}

#[test]
fn an_odd_head_does_not_make_a_failed_diff_look_clean() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    changed(dir);
    git(dir, &["tag", "v1"]);
    git(dir, &["symbolic-ref", "HEAD", "refs/tags/v1"]);
    std::fs::write(dir.join(".git/index"), "not an index, but long enough").expect("write");
    let reason = inspect_git(dir).expect_err("corrupt index");
    assert_eq!(reason.lines().count(), 1, "{reason:?}");
}
