//! A folder git cannot read is an error, never a clean working tree.

use std::path::Path;
use std::process::Command;

use arvine_mux::git::{inspect_git, readable_git, GitSummary, GIT_TIMED_OUT};
use arvine_mux::workspace::WorkspaceManager;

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

fn put(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).expect("write");
}

fn repo(dir: &Path) {
    git(dir, &["init", "-q"]);
    git(dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
}

fn committed(dir: &Path) {
    repo(dir);
    put(dir, "a", "one\n");
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "init"]);
    put(dir, "a", "one\ntwo\n");
}

#[test]
fn a_folder_without_a_readable_repository_is_an_error_with_one_short_reason() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let plain = tmp.path().join("plain");
    let file = tmp.path().join("file");
    let broken = tmp.path().join("broken");
    let bare = tmp.path().join("bare");
    for dir in [&plain, &broken, &bare] {
        std::fs::create_dir(dir).expect("mkdir");
    }
    put(tmp.path(), "file", "x");
    put(&broken, ".git", "gitdir: nowhere\n");
    git(&bare, &["init", "-q", "--bare"]);

    for dir in [plain, tmp.path().join("gone"), file, broken, bare] {
        let reason = inspect_git(&dir).expect_err(&dir.display().to_string());
        assert!(
            !reason.is_empty() && reason.lines().count() == 1,
            "{reason:?}"
        );
    }
}

#[test]
fn every_kind_of_repository_is_read() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = |name: &str| {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).expect("mkdir");
        dir
    };
    let unborn = dir("unborn");
    repo(&unborn);
    put(&unborn, "a", "one\n");
    git(&unborn, &["add", "."]);
    let normal = dir("normal");
    committed(&normal);
    let sub = normal.join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let detached = dir("detached");
    committed(&detached);
    git(&detached, &["checkout", "-q", "--detach"]);
    let linked = tmp.path().join("linked");
    let linked_arg = linked.to_str().expect("utf8");
    git(
        &normal,
        &["worktree", "add", "-q", "-b", "side", linked_arg],
    );

    let cases = [
        (unborn, Some("main"), 1),
        (normal, Some("main"), 1),
        (sub, Some("main"), 1),
        (detached, None, 1),
        (linked, Some("side"), 0),
    ];
    for (path, branch, insertions) in cases {
        let got = inspect_git(&path).expect("inspect");
        assert_eq!(got.branch.as_deref(), branch, "{}", path.display());
        assert_eq!(got.insertions, insertions, "{}", path.display());
        assert_eq!(got.files.len(), insertions, "{}", path.display());
        assert_eq!(got.unified_diff.is_empty(), insertions == 0);
    }
}

#[test]
fn a_failed_diff_in_a_real_repository_is_an_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    committed(tmp.path());
    put(
        &tmp.path().join(".git"),
        "index",
        "not an index, and long enough to be read",
    );
    let reason = inspect_git(tmp.path()).expect_err("corrupt index");
    assert_eq!(reason.lines().count(), 1, "{reason:?}");
}

#[test]
fn a_refresh_drops_old_state_except_after_a_time_out() {
    let tmp = tempfile::tempdir().expect("tempdir");
    committed(tmp.path());
    let cwd = tmp.path().to_path_buf();
    let old = inspect_git(&cwd).expect("inspect");
    let mut mgr = WorkspaceManager::new();
    let (id, _) = mgr.create_workspace("w".to_string(), cwd.clone());
    mgr.set_workspace_git(id, &cwd, old.clone());
    let stored = |mgr: &WorkspaceManager| mgr.workspace(id).and_then(|w| w.git.clone());

    let timed_out = Err(GIT_TIMED_OUT.to_string());
    assert_eq!(readable_git(&mut mgr, id, &cwd, timed_out), None);
    assert_eq!(
        stored(&mgr),
        Some(old.clone()),
        "a time-out keeps the state"
    );

    let elsewhere = cwd.join("left");
    assert_eq!(
        readable_git(&mut mgr, id, &elsewhere, Err("x".into())),
        None
    );
    assert_eq!(
        stored(&mgr),
        Some(old.clone()),
        "a result for another folder"
    );

    let fresh = GitSummary::default();
    let kept = readable_git(&mut mgr, id, &cwd, Ok(fresh.clone()));
    assert_eq!(kept, Some(fresh));

    std::fs::rename(cwd.join(".git"), cwd.join("was-git")).expect("rename");
    let before = mgr.revision();
    let now = inspect_git(&cwd);
    assert_eq!(readable_git(&mut mgr, id, &cwd, now), None);
    assert_eq!(stored(&mgr), None, "no repository any more");
    assert!(mgr.revision() > before, "the UI must redraw");

    let after = mgr.revision();
    assert_eq!(readable_git(&mut mgr, id, &cwd, Err("x".into())), None);
    assert_eq!(
        mgr.revision(),
        after,
        "nothing left to drop, nothing to redraw"
    );
}
