#![allow(warnings, clippy::all)]
//! What the git state of a workspace says about a folder: the values of a repository git can
//! read, and nothing at all about a folder it cannot read or has not answered for.

use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::git::{inspect_git, readable_git, GitSummary, GIT_TIMED_OUT};
use arvine_mux::workspace::{SplitAxis, WorkspaceId, WorkspaceManager};

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(["-c", "protocol.file.allow=always"])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        cwd.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn folder(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir(&dir).expect("mkdir");
    dir
}

/// A repository without commits on `main`, with one line staged in `a`.
fn unborn(root: &Path, name: &str) -> PathBuf {
    let dir = folder(root, name);
    git(&dir, &["init", "-q"]);
    git(&dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    std::fs::write(dir.join("a"), "one\n").expect("write");
    git(&dir, &["add", "a"]);
    dir
}

fn clean(root: &Path, name: &str) -> PathBuf {
    let dir = unborn(root, name);
    git(&dir, &["commit", "-qm", "init"]);
    dir
}

/// One added line that is not committed.
fn change(dir: &Path) {
    std::fs::write(dir.join("a"), "one\ntwo\n").expect("write");
}

fn text(path: &Path) -> &str {
    path.to_str().expect("utf8 path")
}

fn stored(mgr: &WorkspaceManager, id: WorkspaceId) -> Option<GitSummary> {
    mgr.workspace(id).expect("workspace").git.clone()
}

/// The app's refresh: what git answered for `cwd` goes through `readable_git` into the workspace.
fn answer(
    mgr: &mut WorkspaceManager,
    id: WorkspaceId,
    cwd: &Path,
    git: Result<GitSummary, String>,
) {
    if let Some(git) = readable_git(mgr, id, cwd, git) {
        mgr.set_workspace_git(id, cwd, git);
    }
}

fn refresh(mgr: &mut WorkspaceManager, id: WorkspaceId, cwd: &Path) {
    let git = inspect_git(cwd);
    answer(mgr, id, cwd, git);
}

fn timed_out() -> Result<GitSummary, String> {
    Err(GIT_TIMED_OUT.to_string())
}

// Root cause 1: a HEAD that names a ref outside refs/heads.

#[test]
fn a_head_on_a_remote_branch_is_a_readable_repository() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = clean(tmp.path(), "repo");
    change(&dir);
    git(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&dir, &["symbolic-ref", "HEAD", "refs/remotes/origin/main"]);

    let got = inspect_git(&dir).expect("git diff and git status work in this repository");
    assert_eq!(got.branch, None);
    assert_eq!((got.insertions, got.deletions, got.files.len()), (1, 0, 1));
}

#[test]
fn every_head_git_can_diff_is_read_and_every_unreadable_folder_is_not() {
    let tmp = tempfile::tempdir().expect("tempdir");
    // The ref HEAD names, and the local branch that is.
    let heads = [
        ("refs/heads/main", Some("main")),
        ("refs/heads/feat/refs/remotes", Some("feat/refs/remotes")),
        ("refs/remotes/origin/main", None),
        ("refs/remotes/up/feat/x", None),
        ("refs/tags/v1", None),
        ("refs/top-bases/t/x", None),
        ("refs/pull/7/head", None),
        ("refs/headsup", None),
    ];
    let mut read = 0;
    for (n, (head, branch)) in heads.into_iter().enumerate() {
        // Without commits: the one staged line is the whole diff.
        let empty = unborn(tmp.path(), &format!("unborn-{n}"));
        git(&empty, &["symbolic-ref", "HEAD", head]);

        let main = clean(tmp.path(), &format!("main-{n}"));
        let sub = folder(&main, "sub");
        let linked = tmp.path().join(format!("linked-{n}"));
        let add = ["worktree", "add", "-q", "--detach", text(&linked)];
        git(&main, &add);
        // Points the ref at the commit first, so that HEAD stays valid.
        if head != "refs/heads/main" {
            git(&main, &["update-ref", head, "HEAD"]);
        }
        for checkout in [&main, &linked] {
            git(checkout, &["symbolic-ref", "HEAD", head]);
        }
        for changed in [false, true] {
            if changed {
                change(&main);
                change(&linked);
            }
            let lines = usize::from(changed);
            for (dir, lines) in [(&empty, 1), (&main, lines), (&sub, lines), (&linked, lines)] {
                let case = format!("{head} in {}, changed: {changed}", dir.display());
                let got = inspect_git(dir).unwrap_or_else(|e| panic!("{case}: {e}"));
                assert_eq!(got.branch.as_deref(), branch, "{case}");
                assert_eq!(got.insertions, lines, "{case}");
                assert_eq!(got.deletions, 0, "{case}");
                assert_eq!(got.files.len(), lines, "{case}");
                assert_eq!(
                    got.unified_diff.contains("diff --git"),
                    lines == 1,
                    "{case}"
                );
                read += 1;
            }
        }
    }
    assert_eq!(read, 8 * 2 * 4);

    let plain = folder(tmp.path(), "plain");
    let broken = folder(tmp.path(), "broken");
    std::fs::write(broken.join(".git"), "gitdir: nowhere\n").expect("write");
    let damaged = clean(tmp.path(), "damaged");
    git(&damaged, &["update-ref", "refs/tags/v1", "HEAD"]);
    git(&damaged, &["symbolic-ref", "HEAD", "refs/tags/v1"]);
    std::fs::write(damaged.join(".git/index"), "not an index, but long enough").expect("write");
    let no_head = clean(tmp.path(), "no-head");
    std::fs::write(no_head.join(".git/HEAD"), "ref: nothing/like/a/ref\n").expect("write");
    let gone = tmp.path().join("gone");
    for dir in [plain, broken, damaged, no_head, gone] {
        let got = inspect_git(&dir);
        assert!(got.is_err(), "{} was read: {got:?}", dir.display());
    }
}

// Root cause 2: the old state is dropped without telling the UI.

#[test]
fn dropping_a_clean_detached_head_redraws() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = clean(tmp.path(), "repo");
    git(&dir, &["checkout", "-q", "--detach"]);
    let mut mgr = WorkspaceManager::new();
    let (id, _) = mgr.create_workspace("w", dir.clone());
    refresh(&mut mgr, id, &dir);
    let old = stored(&mgr, id).expect("a readable repository");
    assert_eq!((old.branch, old.files.len()), (None, 0));

    std::fs::write(dir.join(".git/index"), "not an index, but long enough").expect("write");
    let before = mgr.revision();
    refresh(&mut mgr, id, &dir);
    assert_eq!(stored(&mgr, id), None);
    assert!(
        mgr.revision() > before,
        "the state is gone, but the UI was not told and still shows a clean tree"
    );
}

#[test]
fn every_lost_state_redraws_exactly_until_it_is_gone() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut cases = 0;
    for state in ["unborn", "clean", "changed", "detached", "detached changed"] {
        for damage in ["removed", "index", "broken link"] {
            let case = format!("{state}, {damage}");
            let name = format!("repo-{cases}");
            let dir = if state == "unborn" {
                unborn(tmp.path(), &name)
            } else {
                clean(tmp.path(), &name)
            };
            if state.starts_with("detached") {
                git(&dir, &["checkout", "-q", "--detach"]);
            }
            if state.ends_with("changed") {
                change(&dir);
            }
            let mut mgr = WorkspaceManager::new();
            let (id, _) = mgr.create_workspace("w", dir.clone());
            refresh(&mut mgr, id, &dir);
            assert!(stored(&mgr, id).is_some(), "{case}: readable at first");
            let same = mgr.revision();
            refresh(&mut mgr, id, &dir);
            assert_eq!(mgr.revision(), same, "{case}: nothing changed yet");

            if damage == "index" {
                let index = dir.join(".git/index");
                std::fs::write(index, "not an index, but long enough").expect("write");
            } else {
                std::fs::rename(dir.join(".git"), dir.join("was-git")).expect("rename");
            }
            if damage == "broken link" {
                std::fs::write(dir.join(".git"), "gitdir: nowhere\n").expect("write");
            }
            refresh(&mut mgr, id, &dir);
            assert_eq!(stored(&mgr, id), None, "{case}: the old state stays");
            assert!(mgr.revision() > same, "{case}: dropped without a redraw");

            let after = mgr.revision();
            for _ in 0..3 {
                refresh(&mut mgr, id, &dir);
            }
            assert_eq!(mgr.revision(), after, "{case}: redraws without a change");
            cases += 1;
        }
    }
    assert_eq!(cases, 5 * 3);
}

// Root cause 3: a time-out keeps a state that belongs to the folder the pane has left.

#[test]
fn a_time_out_does_not_show_the_changes_of_the_folder_left_behind() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let left = clean(tmp.path(), "left");
    change(&left);
    let plain = folder(tmp.path(), "plain");
    let mut mgr = WorkspaceManager::new();
    let (id, pane) = mgr.create_workspace("w", left.clone());
    refresh(&mut mgr, id, &left);
    assert_eq!(stored(&mgr, id).expect("state").insertions, 1);

    assert!(mgr.set_pane_cwd(id, pane, plain.clone()));
    answer(&mut mgr, id, &plain, timed_out());
    assert_eq!(
        stored(&mgr, id),
        None,
        "the plain folder shows the branch and the changes of the other one"
    );
}

#[test]
fn a_time_out_keeps_only_a_state_of_the_same_folder() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut cases = 0;
    for state in ["main", "changed", "detached"] {
        for target in ["plain", "repository"] {
            for way in ["cd", "focus"] {
                let case = format!("{state} to {target} by {way}");
                let left = clean(tmp.path(), &format!("left-{cases}"));
                if state == "changed" {
                    change(&left);
                }
                if state == "detached" {
                    git(&left, &["checkout", "-q", "--detach"]);
                }
                let next = if target == "plain" {
                    folder(tmp.path(), &format!("next-{cases}"))
                } else {
                    let next = clean(tmp.path(), &format!("next-{cases}"));
                    git(&next, &["checkout", "-q", "-b", "other"]);
                    next
                };

                let mut mgr = WorkspaceManager::new();
                let (id, first) = mgr.create_workspace("w", left.clone());
                let second = mgr
                    .split_pane(id, first, SplitAxis::Horizontal)
                    .expect("split");
                assert!(mgr.set_pane_cwd(id, second, next.clone()), "{case}");
                mgr.focus_pane(id, first).expect("focus");
                assert_eq!(mgr.workspace(id).expect("workspace").cwd, left, "{case}");
                refresh(&mut mgr, id, &left);
                let old = stored(&mgr, id);
                assert!(old.is_some(), "{case}: readable");

                // In the same folder a time-out says nothing new.
                let before = mgr.revision();
                answer(&mut mgr, id, &left, timed_out());
                assert_eq!(stored(&mgr, id), old, "{case}: same folder");
                assert_eq!(mgr.revision(), before, "{case}: same folder");

                if way == "cd" {
                    assert!(mgr.set_pane_cwd(id, first, next.clone()), "{case}");
                } else {
                    mgr.focus_pane(id, second).expect("focus");
                }
                assert_eq!(mgr.workspace(id).expect("workspace").cwd, next, "{case}");
                let shown = stored(&mgr, id).is_some();
                let before = mgr.revision();
                answer(&mut mgr, id, &next, timed_out());
                assert_eq!(stored(&mgr, id), None, "{case}: state of the other folder");
                assert!(!shown || mgr.revision() > before, "{case}: no redraw");

                // A second time-out changes nothing, and a real answer is taken.
                let before = mgr.revision();
                answer(&mut mgr, id, &next, timed_out());
                assert_eq!(mgr.revision(), before, "{case}: second time-out");
                refresh(&mut mgr, id, &next);
                let branch = stored(&mgr, id).map(|g| g.branch);
                let want = (target == "repository").then(|| Some("other".to_string()));
                assert_eq!(branch, want, "{case}: the answer after the time-outs");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 3 * 2 * 2);
}

// Claims no other test covers.

#[test]
fn keeps_reading_a_submodule_a_separate_git_dir_and_sha256() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let source = clean(tmp.path(), "source");
    let outer = clean(tmp.path(), "outer");
    git(&outer, &["submodule", "add", "-q", text(&source), "module"]);
    git(&outer, &["commit", "-qm", "module"]);
    let module = outer.join("module");

    let apart = folder(tmp.path(), "apart");
    let store = tmp.path().join("store");
    git(&apart, &["init", "-q", "--separate-git-dir", text(&store)]);
    let long = folder(tmp.path(), "long");
    git(&long, &["init", "-q", "--object-format=sha256"]);
    for dir in [&apart, &long] {
        git(dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        std::fs::write(dir.join("a"), "one\n").expect("write");
        git(dir, &["add", "a"]);
        let got = inspect_git(dir).expect("no commit yet");
        assert_eq!((got.branch.as_deref(), got.insertions), (Some("main"), 1));
        git(dir, &["commit", "-qm", "init"]);
    }

    for dir in [module, apart, long] {
        for lines in [0, 1] {
            if lines == 1 {
                change(&dir);
            }
            let case = format!("{}, {lines} lines", dir.display());
            let got = inspect_git(&dir).unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(got.branch.as_deref(), Some("main"), "{case}");
            assert_eq!((got.insertions, got.files.len()), (lines, lines), "{case}");
        }
    }
}

/// Runs itself again with git told that the folder belongs to somebody else.
#[test]
fn keeps_a_refused_repository_an_error_that_drops_the_state() {
    const REFUSED: &str = "FALSIFIER_PR74_REFUSED";
    if let Some(dir) = std::env::var_os(REFUSED) {
        let dir = PathBuf::from(dir);
        let reason = inspect_git(&dir).expect_err("git refuses this folder");
        assert!(reason.contains("dubious ownership"), "{reason}");
        assert_eq!(reason.lines().count(), 1, "{reason}");
        let mut mgr = WorkspaceManager::new();
        let (id, _) = mgr.create_workspace("w", dir.clone());
        let old = GitSummary {
            branch: Some("main".into()),
            insertions: 0,
            deletions: 0,
            files: Vec::new(),
            unified_diff: String::new(),
        };
        assert!(mgr.set_workspace_git(id, &dir, old));
        let before = mgr.revision();
        refresh(&mut mgr, id, &dir);
        assert_eq!(stored(&mgr, id), None);
        assert!(mgr.revision() > before);
    } else {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = clean(tmp.path(), "repo");
        inspect_git(&dir).expect("readable by its owner");
        let config = tmp.path().join("empty-config");
        std::fs::write(&config, "").expect("write");
        let name = "keeps_a_refused_repository_an_error_that_drops_the_state";
        let out = Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", name])
            .env(REFUSED, &dir)
            .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
            .env("GIT_CONFIG_GLOBAL", &config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .output()
            .expect("run the test again");
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{said}");
        assert!(said.contains("1 passed"), "{said}");
    }
}
