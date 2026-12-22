//! Regressions for worktree allocation, worktree removal and pull request check states.

use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::git::{
    allocate_worktree, check_removal, inspect_git, list_worktrees, parse_pull_requests_json,
    remove_worktree, CheckState, WorktreeAllocation,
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

fn commit_file(repo: &Path, rel: &str) {
    let file = repo.join(rel);
    std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
    std::fs::write(&file, rel).expect("write");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", rel]);
}

fn demo_repo(dir: &Path) -> PathBuf {
    let repo = dir.join("demo");
    std::fs::create_dir_all(&repo).expect("mkdir");
    git(&repo, &["init", "-q"]);
    commit_file(&repo, "src/deep/a.txt");
    repo
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn assert_beside_repo(alloc: &WorktreeAllocation, dir: &Path, slug: &str) {
    let want = canon(dir).join("demo-wt").join(format!("arvine-{slug}"));
    assert_eq!(
        canon(&alloc.path),
        want,
        "worktree must sit beside the repository"
    );
}

#[test]
fn worktree_from_a_subdirectory_is_created_beside_the_repo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let alloc = allocate_worktree(&repo.join("src"), "one").expect("alloc");
    assert_beside_repo(&alloc, dir.path(), "one");
}

#[test]
fn worktree_location_does_not_depend_on_where_in_the_repo_the_pane_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let linked = allocate_worktree(&repo, "linked").expect("linked").path;
    let starts = [
        ("root", repo.clone()),
        ("sub", repo.join("src")),
        ("deep", repo.join("src").join("deep")),
        ("linkedroot", linked.clone()),
        ("linkeddeep", linked.join("src").join("deep")),
    ];
    for (slug, cwd) in starts {
        let alloc = allocate_worktree(&cwd, slug).expect(slug);
        assert_beside_repo(&alloc, dir.path(), slug);
    }
    assert_eq!(git(&repo, &["status", "--porcelain"]), "");
}

#[test]
fn worktree_from_a_linked_worktree_starts_at_its_head() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let alpha = allocate_worktree(&repo, "alpha").expect("alpha").path;
    commit_file(&alpha, "alpha.txt");
    let beta = allocate_worktree(&alpha, "beta").expect("beta").path;
    assert_eq!(
        git(&beta, &["rev-parse", "HEAD"]),
        git(&alpha, &["rev-parse", "HEAD"])
    );
}

#[test]
fn new_worktree_always_starts_at_the_callers_head() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let alpha = allocate_worktree(&repo, "alpha").expect("alpha").path;
    commit_file(&alpha, "sub/alpha.txt");
    let detached = dir.path().join("detached");
    git(
        &alpha,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &detached.to_string_lossy(),
        ],
    );
    commit_file(&detached, "detached.txt");
    commit_file(&repo, "main.txt");
    for (slug, cwd) in [
        ("from-main", repo.clone()),
        ("from-linked", alpha.clone()),
        ("from-linked-sub", alpha.join("sub")),
        ("from-detached", detached.clone()),
    ] {
        let made = allocate_worktree(&cwd, slug).expect(slug).path;
        assert_eq!(
            git(&made, &["rev-parse", "HEAD"]),
            git(&cwd, &["rev-parse", "HEAD"]),
            "{slug}"
        );
    }
}

fn linked_of_bare(dir: &Path) -> PathBuf {
    let repo = demo_repo(dir);
    let bare = dir.join("store.git");
    git(
        dir,
        &[
            "clone",
            "-q",
            "--bare",
            &repo.to_string_lossy(),
            &bare.to_string_lossy(),
        ],
    );
    let linked = dir.join("linked-bare");
    git(
        &bare,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "x",
            &linked.to_string_lossy(),
        ],
    );
    linked
}

#[test]
fn linked_worktree_of_a_bare_repo_is_not_the_main_worktree() {
    let dir = tempfile::tempdir().expect("tempdir");
    let linked = linked_of_bare(dir.path());
    assert_eq!(remove_worktree(&linked, &linked, false), Ok(()));
    assert!(!linked.exists());
}

#[test]
fn linked_worktree_is_removable_from_inside_for_every_git_dir_layout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bare = linked_of_bare(dir.path());

    let plain = dir.path().join("linked-plain");
    let demo = dir.path().join("demo");
    git(
        &demo,
        &["worktree", "add", "-q", "-b", "p", &plain.to_string_lossy()],
    );

    let split = dir.path().join("split");
    std::fs::create_dir_all(&split).expect("mkdir");
    let meta = dir.path().join("meta");
    git(
        &split,
        &["init", "-q", "--separate-git-dir", &meta.to_string_lossy()],
    );
    commit_file(&split, "s.txt");
    let apart = dir.path().join("linked-split");
    git(
        &split,
        &["worktree", "add", "-q", "-b", "s", &apart.to_string_lossy()],
    );

    let failed: Vec<String> = [plain, bare, apart]
        .iter()
        .filter_map(|wt| {
            remove_worktree(wt, wt, false)
                .err()
                .map(|e| format!("{}: {e}", wt.display()))
        })
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

fn state_of(checks: &str) -> CheckState {
    let raw = format!(
        r#"[{{"number":1,"title":"t","state":"OPEN","url":"https://example.com/1","headRefName":"b","statusCheckRollup":{checks}}}]"#
    );
    parse_pull_requests_json(&raw).expect("parse")[0].checks_state
}

#[test]
fn startup_failure_is_not_a_passing_check() {
    assert_eq!(
        state_of(r#"[{"status":"COMPLETED","conclusion":"STARTUP_FAILURE"}]"#),
        CheckState::Failing
    );
}

#[test]
fn only_successful_conclusions_count_as_passing() {
    for bad in [
        "FAILURE",
        "STARTUP_FAILURE",
        "TIMED_OUT",
        "CANCELLED",
        "ACTION_REQUIRED",
        "STALE",
    ] {
        let alone = format!(r#"[{{"status":"COMPLETED","conclusion":"{bad}"}}]"#);
        let mixed = format!(
            r#"[{{"status":"COMPLETED","conclusion":"SUCCESS"}},{{"status":"COMPLETED","conclusion":"{bad}"}}]"#
        );
        assert_ne!(state_of(&alone), CheckState::Passing, "{bad}");
        assert_ne!(state_of(&mixed), CheckState::Passing, "{bad} with success");
    }
    for good in ["SUCCESS", "NEUTRAL", "SKIPPED"] {
        let raw = format!(r#"[{{"status":"COMPLETED","conclusion":"{good}"}}]"#);
        assert_eq!(state_of(&raw), CheckState::Passing, "{good}");
    }
}

/// A process whose working directory is `cwd`, like the shell of a pane opened there.
struct Shell(std::process::Child);

impl Shell {
    fn in_dir(cwd: &Path) -> Self {
        let mut cmd = if cfg!(windows) {
            Command::new("cmd")
        } else {
            Command::new("sh")
        };
        // With no input the shell just waits, holding its directory.
        let child = cmd
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn shell");
        Self(child)
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Removal must either succeed or leave the checkout as it was.
fn removal_problem(repo: &Path, wt: &Path, shell_in: &Path) -> Option<String> {
    let _shell = Shell::in_dir(shell_in);
    let err = remove_worktree(repo, wt, false).err()?;
    let kept = wt.join("src/deep/a.txt").exists() && wt.join(".git").exists();
    (!kept).then(|| format!("reported {err:?} but deleted the files of {}", wt.display()))
}

#[test]
fn failed_removal_of_a_worktree_open_in_a_pane_keeps_its_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let wt = allocate_worktree(&repo, "open").expect("alloc").path;
    assert_eq!(removal_problem(&repo, &wt, &wt), None);
}

#[test]
fn removal_is_all_or_nothing_wherever_the_pane_or_caller_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let mut bad = Vec::new();
    for (slug, sub, from_inside) in [
        ("root", "", false),
        ("sub", "src", false),
        ("deep", "src/deep", false),
        ("inside", "", true),
    ] {
        let wt = allocate_worktree(&repo, slug).expect(slug).path;
        let caller = if from_inside {
            wt.clone()
        } else {
            repo.clone()
        };
        bad.extend(removal_problem(&caller, &wt, &wt.join(sub)));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn inspect_git_ignores_repo_diff_settings_and_textconv() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let write = |rel: &str, text: &str| std::fs::write(repo.join(rel), text).expect("write");
    write("old.txt", "one\ntwo\nthree\nfour\nfive\n");
    write("gap.txt", "a\n\nb\n");
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["mv", "old.txt", "new.txt"]);
    write("gap.txt", "a\n\nc\n");

    git(&repo, &["config", "diff.renames", "false"]);
    git(&repo, &["config", "diff.suppressBlankEmpty", "true"]);
    git(&repo, &["config", "diff.up.textconv", "sed s/^/CONV:/"]);
    write(".git/info/attributes", "*.txt diff=up\n");
    let got = inspect_git(&repo).expect("inspect");

    let mut paths: Vec<&str> = got.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["gap.txt", "new.txt"]);
    assert_eq!((got.insertions, got.deletions), (1, 1));
    let diff = &got.unified_diff;
    assert!(diff.contains("rename from old.txt"), "{diff}");
    assert!(diff.contains("\n \n-b\n+c"), "{diff}");
    assert!(!diff.contains("CONV:"), "{diff}");
}

/// Linked worktrees of `repo` as git lists them.
fn linked(repo: &Path) -> Vec<PathBuf> {
    let list = list_worktrees(repo).expect("list");
    list.into_iter().skip(1).map(|w| w.path).collect()
}

#[test]
fn removing_a_deleted_worktree_drops_only_its_own_registration() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let group = dir.path().join("group");
    for (name, how) in [("on branch", &["-b", "b"][..]), ("detached", &["--detach"])] {
        let path = group.join(name).to_string_lossy().to_string();
        let mut args = vec!["worktree", "add", "-q"];
        args.extend(how);
        args.push(&path);
        git(&repo, &args);
    }
    std::fs::remove_dir_all(&group).expect("delete parent");
    let gone = linked(&repo);
    assert_eq!(gone.len(), 2);
    for (left, target) in [(1, &gone[0]), (0, &gone[1])] {
        assert_eq!(check_removal(&repo, target), Ok(()));
        assert_eq!(remove_worktree(&repo, target, false), Ok(()));
        assert_eq!(linked(&repo).len(), left, "no blanket prune");
    }
}

#[test]
fn a_locked_or_unregistered_missing_worktree_is_still_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let wt = allocate_worktree(&repo, "locked").expect("alloc").path;
    let listed = linked(&repo).remove(0);
    git(&repo, &["worktree", "lock", &listed.to_string_lossy()]);
    std::fs::remove_dir_all(&wt).expect("delete folder");

    let locked = Err("worktree is locked".to_string());
    assert_eq!(check_removal(&repo, &listed), locked);
    assert!(remove_worktree(&repo, &listed, false).is_err());
    assert_eq!(linked(&repo).len(), 1);
    assert!(check_removal(&repo, &dir.path().join("never-added")).is_err());
}

#[test]
fn an_existing_worktree_is_checked_as_before() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = demo_repo(dir.path());
    let wt = allocate_worktree(&repo, "dirty").expect("alloc").path;
    assert_eq!(check_removal(&repo, &wt), Ok(()));
    std::fs::write(wt.join("new.txt"), "x").expect("write");
    assert!(check_removal(&repo, &wt).is_err());
    assert!(check_removal(&repo, &repo).is_err());
}
