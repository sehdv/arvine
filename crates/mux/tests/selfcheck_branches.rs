//! Listing and switching local branches, with real git in temp folders.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use arvine_mux::branches::{local_branches, switch_branch, Branch};
use arvine_mux::history::recent_commits;

type Files = Vec<(PathBuf, Vec<u8>)>;
type State = (Files, String, String);

fn run(cwd: &Path, args: &[&str], time: i64) -> Output {
    let date = format!("@{time} +0000");
    Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .env("GIT_EDITOR", ":")
        .output()
        .expect("git runs")
}

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Repo {
    fn empty() -> Self {
        let dir = tempfile::tempdir().expect("temp folder");
        let root = dir.path().join("repo");
        fs::create_dir(&root).expect("folder");
        let repo = Repo { _dir: dir, root };
        repo.git(&["init", "-q", "-b", "trunk"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo.git(&["config", "core.hooksPath", ".git/hooks"]);
        repo
    }
    /// One commit on `trunk`, holding `f` and `g`.
    fn new() -> Self {
        let repo = Self::empty();
        repo.write("f", "one\n");
        repo.write("g", "one\n");
        repo.commit("root", 1000);
        repo
    }
    fn git(&self, args: &[&str]) -> String {
        self.git_at(args, 1000)
    }
    fn git_at(&self, args: &[&str], time: i64) -> String {
        let out = run(&self.root, args, time);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "git {args:?}: {err}");
        String::from_utf8_lossy(&out.stdout).trim_end().to_string()
    }
    fn write(&self, name: &str, text: &str) {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().expect("parent")).expect("folders");
        fs::write(path, text).expect("write");
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.root.join(name)).expect("read")
    }
    fn commit(&self, subject: &str, time: i64) {
        self.git(&["add", "-A"]);
        self.git_at(&["commit", "-q", "--allow-empty", "-m", subject], time);
    }
    /// A branch off `trunk` with one commit that writes `files`; back on `trunk`.
    fn branch(&self, name: &str, files: &[(&str, &str)], time: i64) {
        self.git(&["switch", "-q", "-c", name, "trunk"]);
        for (file, text) in files {
            self.write(file, text);
        }
        self.commit(&format!("on {name}"), time);
        self.git(&["switch", "-q", "trunk"]);
    }
    /// Read from the file: git's own commands fail on a new branch or one named like HEAD.
    fn head(&self) -> String {
        let text = self.read(".git/HEAD");
        text.trim_start_matches("ref: ").trim_end().to_string()
    }
    fn list(&self, limit: usize) -> Vec<Branch> {
        local_branches(&self.root, limit).expect("branches")
    }
    fn names(&self, limit: usize) -> Vec<String> {
        self.list(limit).into_iter().map(|b| b.name).collect()
    }
    fn find(&self, name: &str) -> Branch {
        let mut all = self.list(usize::MAX).into_iter();
        all.find(|b| b.name == name).expect("listed")
    }
    fn switch(&self, name: &str) -> Result<(), String> {
        switch_branch(&self.root, name)
    }
    /// Every file, the index and where HEAD points.
    fn state(&self) -> State {
        fn walk(dir: &Path, out: &mut Files) {
            for entry in fs::read_dir(dir).expect("dir") {
                let path = entry.expect("entry").path();
                if path.ends_with(".git") {
                    continue;
                }
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    let bytes = fs::read(&path).expect("file");
                    out.push((path, bytes));
                }
            }
        }
        let mut files = Vec::new();
        walk(&self.root, &mut files);
        files.sort();
        (files, self.git(&["ls-files", "-s"]), self.head())
    }
    fn refs(&self) -> String {
        self.git(&["for-each-ref"])
    }
    /// HEAD moved to `name`, and the error says so before anything else.
    fn switched_with_error(&self, name: &str) {
        let err = self.switch(name).expect_err("git failed");
        assert!(err.starts_with("switched"), "{err}");
        assert!(err.lines().count() <= 5 && err.len() <= 2000, "{err}");
        assert_eq!(self.head(), format!("refs/heads/{name}"));
    }
    /// The switch fails with a short reason and changes nothing.
    fn refused(&self, name: &str, case: &str) {
        let before = (self.state(), self.refs());
        let err = self.switch(name).expect_err(case);
        assert!(!err.trim().is_empty(), "{case}");
        assert!(!err.starts_with("switched"), "{case}: {err}");
        assert!(err.lines().count() <= 5, "{case}: {err}");
        assert!(err.len() <= 2000, "{case}: {err}");
        assert_eq!((self.state(), self.refs()), before, "{case}: {err}");
    }
    fn hook(&self, body: &str) {
        let path = self.root.join(".git/hooks/post-checkout");
        fs::create_dir_all(path.parent().expect("parent")).expect("folders");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("hook");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("mode");
        }
    }
}

#[test]
fn newest_commit_first_with_slashes_and_non_ascii_names() {
    let repo = Repo::new();
    repo.branch("a-old", &[], 2000);
    repo.branch("z/deep/new", &[], 5000);
    repo.branch("caf\u{e9}-\u{65e5}", &[], 3000);
    repo.branch("m", &[], 4000);
    let names = ["z/deep/new", "m", "caf\u{e9}-\u{65e5}", "a-old", "trunk"];
    assert_eq!(repo.names(usize::MAX), names);
    let first = repo.find("z/deep/new");
    assert_eq!(
        (first.time, first.subject.as_str()),
        (5000, "on z/deep/new")
    );
    assert!(!first.current && !first.gone);
    assert_eq!((first.elsewhere, first.upstream), (None, None));
    assert_eq!((first.ahead, first.behind), (0, 0));
    assert!(repo.find("trunk").current);
}

#[test]
fn tags_and_remote_branches_of_the_same_name_change_nothing() {
    let repo = Repo::new();
    repo.branch("x", &[], 2000);
    repo.git(&["tag", "x", "trunk"]);
    repo.git(&["tag", "trunk", "x"]);
    repo.git(&["update-ref", "refs/remotes/x", "trunk"]);
    repo.git(&["update-ref", "refs/remotes/trunk", "trunk"]);
    repo.git(&["update-ref", "refs/remotes/origin/x", "trunk"]);
    repo.git(&["config", "remote.origin.url", "nowhere"]);
    let spec = "+refs/heads/*:refs/remotes/origin/*";
    repo.git(&["config", "remote.origin.fetch", spec]);
    repo.git(&["config", "branch.x.remote", "origin"]);
    repo.git(&["config", "branch.x.merge", "refs/heads/x"]);
    repo.git(&["update-ref", "refs/remotes/heads/origin/x", "trunk"]);
    repo.git(&["update-ref", "refs/heads/origin/x", "trunk"]);
    assert_eq!(repo.names(usize::MAX), ["x", "origin/x", "trunk"]);
    let x = repo.find("x");
    assert_eq!(x.upstream.as_deref(), Some("origin/x"));
    assert_eq!((x.ahead, x.behind, x.current), (1, 0, false));
    assert!(repo.find("trunk").current);
}

#[test]
fn the_limit_keeps_the_current_branch() {
    let repo = Repo::new();
    for (name, time) in [("a", 4000), ("b", 3000), ("c", 2000)] {
        repo.branch(name, &[], time);
    }
    let cases: [(usize, &[&str]); 6] = [
        (0, &["trunk"]),
        (1, &["trunk"]),
        (2, &["a", "trunk"]),
        (3, &["a", "b", "trunk"]),
        (4, &["a", "b", "c", "trunk"]),
        (usize::MAX, &["a", "b", "c", "trunk"]),
    ];
    for (limit, want) in cases {
        assert_eq!(repo.names(limit), want, "limit {limit}");
    }
    repo.git(&["switch", "-q", "a"]);
    assert_eq!(repo.names(0), ["a"]);
    assert_eq!(repo.names(2), ["a", "b"]);
    repo.git(&["switch", "-q", "--detach"]);
    assert_eq!(repo.names(2), ["a", "b"]);
    assert_eq!(repo.names(0), Vec::<String>::new());
}

#[test]
fn upstream_counts_agree_with_rev_list() {
    let repo = Repo::new();
    repo.commit("two", 1001);
    repo.commit("three", 1002);
    let start = "trunk~1";
    for (name, at, extra) in [
        ("ahead", "trunk", 2),
        ("behind", start, 0),
        ("both", start, 3),
        ("equal", "trunk", 0),
        ("none", "trunk", 1),
        ("gone", "trunk", 1),
    ] {
        repo.git(&["switch", "-q", "-c", name, at]);
        for i in 0..extra {
            repo.commit("more", 2000 + i);
        }
        if name != "none" {
            repo.git(&["branch", "-q", "--set-upstream-to=trunk"]);
        }
    }
    repo.git(&["config", "branch.gone.merge", "refs/heads/deleted"]);
    for name in ["ahead", "behind", "both", "equal"] {
        let range = format!("trunk...{name}");
        let counts = repo.git(&["rev-list", "--left-right", "--count", &range]);
        let branch = repo.find(name);
        let got = format!("{}\t{}", branch.behind, branch.ahead);
        assert_eq!(got, counts, "{name}");
        assert_eq!(branch.upstream.as_deref(), Some("trunk"), "{name}");
        assert!(!branch.gone, "{name}");
    }
    let none = repo.find("none");
    assert_eq!((none.upstream, none.gone), (None, false));
    let gone = repo.find("gone");
    assert_eq!(gone.upstream.as_deref(), Some("deleted"));
    assert_eq!((gone.gone, gone.ahead, gone.behind), (true, 0, 0));
}

#[test]
fn a_branch_held_by_another_worktree_says_where() {
    let repo = Repo::new();
    repo.branch("held", &[], 2000);
    repo.branch("free", &[], 3000);
    let other = repo.root.with_file_name("other tree \u{e9}");
    let path = other.to_str().expect("utf-8");
    repo.git(&["worktree", "add", "-q", path, "held"]);
    let same = |got: Option<PathBuf>, want: &Path| {
        let got = got.expect("a folder").canonicalize().expect("exists");
        assert_eq!(got, want.canonicalize().expect("exists"));
    };
    same(repo.find("held").elsewhere, &other);
    assert_eq!(repo.find("free").elsewhere, None);
    assert_eq!(repo.find("trunk").elsewhere, None);
    let linked = local_branches(&other, 10).expect("branches");
    for branch in linked {
        assert_eq!(branch.current, branch.name == "held");
        match branch.name.as_str() {
            "trunk" => same(branch.elsewhere, &repo.root),
            _ => assert_eq!(branch.elsewhere, None),
        }
    }
    repo.refused("held", "checked out elsewhere");
}

#[test]
fn detached_unborn_and_outside_a_repository() {
    let repo = Repo::new();
    repo.git(&["switch", "-q", "--detach"]);
    assert_eq!(repo.names(10), ["trunk"]);
    assert!(!repo.find("trunk").current);
    assert_eq!(repo.switch("trunk"), Ok(()));
    assert_eq!(repo.head(), "refs/heads/trunk");

    assert_eq!(local_branches(&Repo::empty().root, 10), Ok(Vec::new()));

    let plain = tempfile::tempdir().expect("temp folder");
    let want = recent_commits(plain.path(), 1).expect_err("no repository");
    assert_eq!(local_branches(plain.path(), 10), Err(want.clone()));
    assert_eq!(switch_branch(plain.path(), "trunk"), Err(want));
}

#[test]
fn switches_and_carries_a_harmless_change() {
    for name in ["f", "feat/a b", "caf\u{e9}"] {
        // A space cannot be in a branch name.
        let name = name.replace(' ', "-");
        let repo = Repo::new();
        repo.branch(&name, &[("new", &name)], 2000);
        repo.git(&["tag", &name, "trunk"]);
        repo.write("g", "changed\n");
        repo.write("untracked", "mine\n");
        assert_eq!(repo.switch(&name), Ok(()), "{name}");
        assert_eq!(repo.head(), format!("refs/heads/{name}"));
        assert_eq!(repo.read("new"), name);
        assert_eq!(repo.read("f"), "one\n", "{name}");
        assert_eq!(repo.read("g"), "changed\n");
        assert_eq!(repo.read("untracked"), "mine\n");
        assert_eq!(repo.switch(&name), Ok(()), "already there");
        assert_eq!(repo.switch("trunk"), Ok(()));
    }
}

#[test]
fn files_in_the_way_are_never_lost() {
    // What the branch holds, and the user's file on trunk that is in its way.
    let cases = [
        ("changed", "f", "f", false),
        ("untracked", "u", "u", false),
        ("ignored", "u", "u", true),
        ("ignored folder where a file goes", "d", "d/keep", true),
        ("ignored file where a folder goes", "d/x", "d", true),
        ("untracked folder where a file goes", "d", "d/keep", false),
    ];
    for (case, theirs, mine, ignored) in cases {
        let repo = Repo::new();
        repo.branch("other", &[(theirs, "theirs\n")], 2000);
        if ignored {
            repo.write(".git/info/exclude", "u\nd\n");
        }
        repo.write(mine, "mine\n");
        repo.refused("other", case);
    }
}

#[test]
fn many_files_in_the_way_give_a_short_reason() {
    let repo = Repo::new();
    let names: Vec<String> = (0..300).map(|i| format!("file-{i:04}")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "theirs")).collect();
    repo.branch("other", &files, 2000);
    for name in &names {
        repo.write(name, "mine");
    }
    repo.refused("other", "300 files");
}

#[test]
fn an_operation_in_progress_or_a_locked_index_refuses() {
    for operation in ["merge", "rebase", "cherry-pick", "revert"] {
        let repo = Repo::new();
        repo.branch("side", &[("f", "side\n")], 2000);
        repo.branch("other", &[], 3000);
        repo.write("f", "trunk\n");
        repo.commit("trunk", 4000);
        let args: &[&str] = match operation {
            "revert" => &["revert", "side"],
            _ => &[operation, "side"],
        };
        assert!(!run(&repo.root, args, 5000).status.success(), "{operation}");
        repo.refused("other", operation);
        // Also with the conflict resolved.
        repo.write("f", "resolved\n");
        repo.git(&["add", "f"]);
        repo.refused("other", operation);
    }
    let repo = Repo::new();
    repo.branch("other", &[("f", "theirs\n")], 2000);
    repo.write(".git/index.lock", "");
    repo.refused("other", "index lock");
}

#[test]
fn only_an_existing_local_branch_is_taken() {
    let repo = Repo::new();
    repo.branch("other", &[], 2000);
    repo.git(&["switch", "-q", "other"]);
    repo.git(&["switch", "-q", "trunk"]);
    repo.git(&["tag", "v1"]);
    repo.git(&["update-ref", "refs/remotes/origin/far", "trunk"]);
    repo.git(&["config", "remote.origin.url", "nowhere"]);
    let spec = "+refs/heads/*:refs/remotes/origin/*";
    repo.git(&["config", "remote.origin.fetch", spec]);
    repo.git(&["update-ref", "refs/heads/-x", "trunk"]);
    let id = repo.git(&["rev-parse", "other"]);
    let long = "n".repeat(100_000);
    for name in [
        "",
        "-",
        "-x",
        "--detach",
        "-c",
        "@{-1}",
        "@",
        "HEAD",
        "refs/heads/other",
        "heads/other",
        "other~0",
        "other^",
        "other ",
        "other\n",
        "Other",
        "trunk\nother",
        "oth*",
        &id,
        "v1",
        "far",
        "origin/far",
        &long,
    ] {
        repo.refused(name, name.get(..20).unwrap_or(name));
    }
}

#[test]
fn hooks_run_to_their_end_and_a_failing_one_is_told_apart() {
    let repo = Repo::new();
    repo.branch("other", &[("f", "theirs\n")], 2000);
    repo.hook("sleep 3; echo ran > .git/ran");
    assert_eq!(repo.switch("other"), Ok(()));
    assert_eq!(repo.read(".git/ran"), "ran\n");

    // A failing hook, after more output than any pipe holds.
    repo.hook("i=0; while [ $i -lt 20000 ]; do echo 0123456789; i=$((i+1)); done; exit 3");
    repo.switched_with_error("trunk");
    assert_eq!(repo.read("f"), "one\n");
    // The same failing hook, but nothing to switch to.
    let err = repo.switch("trunk").expect_err("the hook still fails");
    assert!(!err.starts_with("switched"), "{err}");

    // A process the hook leaves behind holds git's pipes.
    repo.hook("sleep 20 &");
    let start = Instant::now();
    assert_eq!(repo.switch("other"), Ok(()));
    assert!(start.elapsed() < Duration::from_secs(10));
}

/// Another program holds a file open, so git cannot replace it.
#[cfg(windows)]
#[test]
fn a_switch_that_leaves_a_file_behind_is_not_a_success() {
    use std::os::windows::fs::OpenOptionsExt;
    let repo = Repo::new();
    repo.branch("other", &[("f", "theirs\n")], 2000);
    // Others may read the file, but not write or delete it.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(repo.root.join("f"))
        .expect("open");
    repo.switched_with_error("other");
    drop(held);
    assert_eq!(repo.read("f"), "one\n");
}

// Attacks.

#[test]
fn whatever_git_decides_the_users_bytes_stay() {
    type Setup = fn(&Repo);
    // The file the branch writes, the user's file, how it got there, and whether git must refuse.
    let cases: [(&str, &str, Setup, bool); 8] = [
        ("f", "f", |r| r.write("f", "mine\n"), true),
        (
            "f",
            "f",
            |r| {
                r.write("f", "mine\n");
                r.git(&["add", "f"]);
            },
            true,
        ),
        (
            "n",
            "n",
            |r| {
                r.write("n", "mine\n");
                r.git(&["add", "n"]);
            },
            true,
        ),
        (
            "f",
            "f",
            |r| {
                r.git(&["update-index", "--assume-unchanged", "f"]);
                r.write("f", "mine\n");
            },
            true,
        ),
        (
            "f",
            "f",
            |r| {
                r.git(&["update-index", "--skip-worktree", "f"]);
                r.write("f", "mine\n");
            },
            true,
        ),
        // Refused only where file names ignore case.
        ("U", "u", |r| r.write("u", "mine\n"), false),
        (
            "d",
            "d/a/b/c",
            |r| {
                r.write(".git/info/exclude", "d\n");
                r.write("d/a/b/c", "mine\n");
            },
            true,
        ),
        (
            "d",
            "d/kept",
            |r| {
                r.write(".git/info/exclude", "d\n");
                fs::create_dir(r.root.join("d")).expect("folder");
                let out = run(&r.root.join("d"), &["init", "-q"], 1000);
                assert!(out.status.success());
                r.write("d/kept", "mine\n");
            },
            true,
        ),
    ];
    let mut ran = 0;
    for (theirs, mine, setup, must_refuse) in cases {
        let repo = Repo::new();
        repo.branch("other", &[(theirs, "theirs\n")], 2000);
        setup(&repo);
        let before = (repo.state(), repo.refs());
        let got = repo.switch("other");
        assert_eq!(repo.read(mine), "mine\n", "{ran} {theirs}: {got:?}");
        assert!(!must_refuse || got.is_err(), "{ran} {theirs}");
        if let Err(err) = got {
            assert!(!err.starts_with("switched"), "{ran}: {err}");
            assert_eq!((repo.state(), repo.refs()), before, "{ran}: {err}");
        }
        ran += 1;
    }
    assert_eq!(ran, 8);
}

#[test]
fn odd_branch_names_land_on_exactly_that_branch() {
    let repo = Repo::new();
    repo.git(&["tag", "v1"]);
    let id = repo.git(&["rev-parse", "HEAD"]);
    let names = [
        "x",
        "heads/x",
        "refs/heads/x",
        "tags/v1",
        "v1",
        "origin/x",
        "a.b",
        &id,
        "HEAD",
        "@",
    ];
    repo.git(&["update-ref", "refs/remotes/origin/x", "trunk"]);
    for name in names {
        let tree = repo.git(&["write-tree"]);
        let tip = repo.git(&["commit-tree", "-p", "trunk", "-m", name, &tree]);
        repo.git(&["update-ref", &format!("refs/heads/{name}"), &tip]);
    }
    let mut ran = 0;
    for name in names {
        repo.git(&["symbolic-ref", "HEAD", "refs/heads/trunk"]);
        // Git takes these two for the current commit.
        if name == "HEAD" || name == "@" {
            repo.refused(name, name);
        } else {
            assert_eq!(repo.switch(name), Ok(()), "{name}");
            assert_eq!(repo.head(), format!("refs/heads/{name}"), "{name}");
        }
        ran += 1;
    }
    assert_eq!(ran, 10);
}

#[test]
fn a_branch_without_commits_loses_nothing() {
    let repo = Repo::new();
    repo.git(&["switch", "-q", "--orphan", "fresh"]);
    repo.write("staged", "mine\n");
    repo.git(&["add", "staged"]);
    repo.write("loose", "mine\n");
    assert_eq!(repo.names(10), ["trunk"]);
    assert!(!repo.find("trunk").current);
    repo.write("f", "mine\n");
    repo.refused("trunk", "untracked file from an orphan");
    fs::remove_file(repo.root.join("f")).expect("remove");
    assert_eq!(repo.switch("trunk"), Ok(()));
    for mine in ["staged", "loose"] {
        assert_eq!(repo.read(mine), "mine\n");
    }
}

#[test]
fn only_a_line_that_begins_with_error_spoils_a_clean_exit() {
    let repo = Repo::new();
    repo.branch("other", &[], 2000);
    let cases = [
        ("echo 'error: x'", true),
        ("echo fine; echo 'error: x'", true),
        ("printf 'error: x\\r\\n'", true),
        ("exit 1", true),
        ("echo 'an error: x'", false),
        ("echo ' error: x'", false),
        ("echo 'Error: x'", false),
        ("echo 'warning: error: x'", false),
        ("echo 'fatal: x'", false),
        ("echo", false),
        ("test \"$LC_ALL\" = C || echo 'error: translated'", false),
    ];
    let mut on = "trunk";
    let mut ran = 0;
    for (hook, fails) in cases {
        on = if on == "trunk" { "other" } else { "trunk" };
        repo.hook(hook);
        if fails {
            repo.switched_with_error(on);
        } else {
            assert_eq!(repo.switch(on), Ok(()), "{hook}");
        }
        assert_eq!(repo.head(), format!("refs/heads/{on}"), "{hook}");
        ran += 1;
    }
    assert_eq!(ran, 11);
}

#[test]
fn a_folder_that_only_one_branch_has() {
    let repo = Repo::new();
    repo.branch("extra", &[("sub/deep/x", "x\n")], 2000);
    let sub = repo.root.join("sub/deep");
    repo.git(&["switch", "-q", "extra"]);
    assert_eq!(switch_branch(&sub, "trunk"), Ok(()));
    assert_eq!(repo.head(), "refs/heads/trunk");

    repo.git(&["switch", "-q", "extra"]);
    repo.hook("exit 1");
    let err = switch_branch(&sub, "trunk").expect_err("the hook fails");
    assert!(err.starts_with("switched"), "{err}");
    assert!(!sub.exists());
}

#[test]
fn a_bisect_does_not_stop_a_switch() {
    let repo = Repo::new();
    repo.branch("other", &[], 2000);
    repo.git(&["bisect", "start"]);
    assert_eq!(repo.switch("other"), Ok(()));
    assert_eq!(repo.head(), "refs/heads/other");
}

#[test]
fn a_patch_being_applied_refuses() {
    let repo = Repo::new();
    repo.branch("side", &[("f", "side\n")], 2000);
    repo.branch("other", &[], 3000);
    let patch = repo.root.with_file_name("patch");
    let text = repo.git(&["format-patch", "-1", "--stdout", "side"]);
    fs::write(&patch, text + "\n").expect("patch");
    repo.write("f", "trunk\n");
    repo.commit("trunk", 4000);
    let patch = patch.to_str().expect("utf-8");
    assert!(!run(&repo.root, &["am", patch], 5000).status.success());
    repo.refused("other", "am");
}

#[test]
fn subjects_and_names_come_through_as_they_are() {
    let repo = Repo::new();
    let long = "s".repeat(5000);
    let cases = [
        ("empty", "", ""),
        ("odd", "100% | %00 \t \u{e9}", "100% | %00 \t \u{e9}"),
        ("lines", "one\ntwo\n\nbody", "one two"),
        ("crlf", "one\r\n\r\nbody", "one"),
        ("long", &long, &long),
    ];
    let tree = repo.git(&["write-tree"]);
    for (name, message, _) in cases {
        let tip = repo.git(&["commit-tree", "-m", message, &tree]);
        repo.git(&["update-ref", &format!("refs/heads/{name}"), &tip]);
    }
    assert_eq!(repo.list(100).len(), 6);
    for (name, _, subject) in cases {
        assert_eq!(repo.find(name).subject, subject, "{name}");
    }
}

#[test]
fn a_deleted_worktree_still_holds_its_branch() {
    let repo = Repo::new();
    repo.branch("held", &[], 2000);
    let other = repo.root.with_file_name("gone");
    let path = other.to_str().expect("utf-8");
    repo.git(&["worktree", "add", "-q", path, "held"]);
    fs::remove_dir_all(&other).expect("remove");
    assert!(repo.find("held").elsewhere.is_some());
    repo.refused("held", "held by a deleted worktree");
}

#[test]
fn the_reason_names_the_file_in_the_way() {
    let repo = Repo::new();
    let name = "gr\u{fc}n \u{65e5}";
    repo.branch("other", &[(name, "theirs\n")], 2000);
    repo.write(name, "mine\n");
    let err = repo.switch("other").expect_err("in the way");
    assert!(err.contains(name), "{err}");
    assert!(!err.starts_with("switched"), "{err}");
}
