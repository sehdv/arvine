//! A commit, a branch switch and an undo that Arvine starts never overlap in one worktree.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Barrier;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use arvine_mux::branches::switch_branch;
use arvine_mux::commit::{commit, Committed};
use arvine_mux::undo_commit::{undo_commit, undoable};

fn git(dir: &Path, args: &[&str]) -> String {
    let done = Command::new("git").arg("-C").arg(dir).args(args).output();
    let done = done.unwrap();
    assert!(done.status.success(), "git {args:?}: {done:?}");
    String::from_utf8_lossy(&done.stdout).trim_end().to_string()
}

/// A repository on "main" with two commits, a branch "other" at the same commit, a subfolder
/// and one staged file. Its hooks are kept outside it.
struct Repo {
    root: tempfile::TempDir,
    top: PathBuf,
}

impl Repo {
    fn new() -> Self {
        Self::named("repo")
    }

    fn named(name: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let top = root.path().join(name);
        let hooks = root.path().join("hooks");
        fs::create_dir_all(top.join("sub")).unwrap();
        fs::create_dir(&hooks).unwrap();
        git(&top, &["init", "-q"]);
        git(&top, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        for [key, value] in [
            ["user.name", "t"],
            ["user.email", "t@t"],
            ["commit.gpgsign", "false"],
            ["core.hooksPath", &slashes(&hooks)],
        ] {
            git(&top, &["config", key, value]);
        }
        let repo = Repo { root, top };
        for name in ["one", "two"] {
            stage(&repo.top, &format!("sub/{name}"));
            git(&repo.top, &["commit", "-q", "-m", name]);
        }
        git(&repo.top, &["branch", "other"]);
        stage(&repo.top, "staged");
        repo
    }

    fn hook(&self, name: &str, body: &str) {
        let file = self.root.path().join("hooks").join(name);
        fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// Makes "name" write a sign and then wait to be released, for a minute at most.
    fn holding_hook(&self, name: &str, only_if: &str) {
        let sign = slashes(&self.root.path().join("sign"));
        let release = slashes(&self.root.path().join("release"));
        self.hook(
            name,
            &format!(
                "{only_if}\n: > '{sign}'\ni=0\n\
                 while [ ! -e '{release}' ] && [ $i -lt 1200 ]; do sleep 0.05; i=$((i+1)); done"
            ),
        );
    }

    /// Runs "action" on its own thread and returns once its hook holds it.
    fn hold<T: Send + std::fmt::Debug + 'static>(
        &self,
        action: impl FnOnce() -> T + Send + 'static,
    ) -> JoinHandle<T> {
        let running = thread::spawn(action);
        let deadline = Instant::now() + Duration::from_secs(60);
        while !self.root.path().join("sign").exists() {
            if running.is_finished() {
                panic!("ended before its hook ran: {:?}", running.join());
            }
            assert!(Instant::now() < deadline, "the hook never ran");
            thread::sleep(Duration::from_millis(5));
        }
        running
    }

    fn release<T>(&self, running: JoinHandle<T>) -> T {
        assert!(
            !running.is_finished(),
            "a refused call waited for the holder"
        );
        fs::write(self.root.path().join("release"), "").unwrap();
        running.join().unwrap()
    }

    /// A commit held by its pre-commit hook. Only worktrees with a ".hold" file are held.
    fn held_commit(&self) -> JoinHandle<Result<(), String>> {
        self.holding_hook("pre-commit", "[ -e .hold ] || exit 0");
        fs::write(self.top.join(".hold"), "").unwrap();
        let top = self.top.clone();
        self.hold(move || commit(&top, "held").map(drop))
    }
}

fn slashes(path: &Path) -> String {
    path.to_str().unwrap().replace('\\', "/")
}

fn stage(top: &Path, name: &str) {
    fs::write(top.join(name), name).unwrap();
    git(top, &["add", name]);
}

/// Everything a refused call must leave alone.
fn state(top: &Path) -> [String; 4] {
    [
        git(top, &["symbolic-ref", "HEAD"]),
        git(top, &["rev-parse", "HEAD"]),
        git(top, &["status", "--porcelain"]),
        git(top, &["diff", "--cached", "--raw"]),
    ]
}

/// Switch, commit and undo in "dir" are all refused, name what runs and change nothing.
fn all_refused(top: &Path, dir: &Path, running: &str) {
    let made = undoable(top).unwrap();
    let before = state(top);
    for (call, got) in [
        ("switch", switch_branch(dir, "other").err()),
        ("commit", commit(dir, "second").map(drop).err()),
        ("undo", undo_commit(dir, &made).map(drop).err()),
    ] {
        let error = got.unwrap_or_else(|| panic!("{call} in {dir:?} was not refused"));
        assert!(error.to_lowercase().contains(running), "{call}: {error}");
    }
    assert_eq!(state(top), before, "{dir:?}");
}

#[test]
fn a_running_commit_refuses_every_spelling_of_its_worktree() {
    let repo = Repo::new();
    let top = repo.top.clone();
    let mut spellings = vec![
        top.clone(),
        top.join("sub"),
        top.join("sub").join(".."),
        PathBuf::from(format!("{}/", slashes(&top))),
    ];
    #[cfg(windows)]
    spellings.push(PathBuf::from(top.to_str().unwrap().to_uppercase()));
    #[cfg(unix)]
    {
        let link = repo.root.path().join("link");
        std::os::unix::fs::symlink(&top, &link).unwrap();
        spellings.push(link);
    }

    let running = repo.held_commit();
    for dir in &spellings {
        all_refused(&top, dir, "commit");
    }
    repo.release(running).unwrap();

    assert_eq!(git(&top, &["symbolic-ref", "--short", "HEAD"]), "main");
    assert_eq!(git(&top, &["log", "-1", "--format=%s", "main"]), "held");
    assert_eq!(git(&top, &["log", "-1", "--format=%s", "other"]), "two");
    assert_eq!(switch_branch(&top, "other"), Ok(()));
}

#[test]
fn a_running_switch_refuses_and_then_gives_the_turn_back() {
    let repo = Repo::new();
    repo.holding_hook("post-checkout", "");
    let top = repo.top.clone();
    let running = repo.hold(move || switch_branch(&top, "other"));
    // HEAD has moved already, so go by what is there now.
    let made = undoable(&repo.top).unwrap();
    let before = state(&repo.top);
    for got in [
        commit(&repo.top, "second").map(drop),
        undo_commit(&repo.top, &made).map(drop),
        switch_branch(&repo.top.join("sub"), "main"),
    ] {
        let error = got.unwrap_err();
        assert!(error.to_lowercase().contains("switch"), "{error}");
    }
    assert_eq!(state(&repo.top), before);
    assert_eq!(repo.release(running), Ok(()));
    assert!(commit(&repo.top, "after").is_ok());
}

#[test]
fn other_worktrees_and_repositories_are_not_refused() {
    let repo = Repo::new();
    let linked = repo.root.path().join("linked");
    git(
        &repo.top,
        &["worktree", "add", "-q", "-b", "side", &slashes(&linked)],
    );
    let other = Repo::new();

    let running = repo.held_commit();
    for top in [&linked, &other.top] {
        stage(top, "more");
        assert!(commit(top, "there").is_ok(), "{top:?}");
        let made = undoable(top).unwrap();
        assert!(undo_commit(top, &made).is_ok(), "{top:?}");
        git(top, &["branch", "-f", "next", "HEAD"]);
        assert_eq!(switch_branch(top, "next"), Ok(()), "{top:?}");
    }
    repo.release(running).unwrap();
}

#[test]
fn errors_of_bad_requests_stay_as_they_are_while_a_commit_runs() {
    let repo = Repo::new();
    let plain = tempfile::tempdir().unwrap();
    let bad = |top: &Path| {
        let made = undoable(top).unwrap();
        [
            commit(top, "  ").map(drop),
            switch_branch(top, "nope"),
            switch_branch(top, "HEAD"),
            commit(plain.path(), "m").map(drop),
            switch_branch(plain.path(), "main"),
            undo_commit(plain.path(), &made).map(drop),
        ]
    };
    let idle = bad(&repo.top);
    assert!(idle.iter().all(Result::is_err), "{idle:?}");
    let running = repo.held_commit();
    assert_eq!(bad(&repo.top), idle);
    repo.release(running).unwrap();
}

#[test]
fn every_failure_gives_the_turn_back() {
    let repo = Repo::new();
    let top = &repo.top;
    // Each of these fails after it took the turn; the next one must not find it taken.
    let free = || {
        assert_eq!(switch_branch(top, "other"), Ok(()));
        assert_eq!(switch_branch(top, "main"), Ok(()));
    };

    repo.hook("pre-commit", "echo refused by the hook >&2; exit 1");
    let error = commit(top, "m").unwrap_err();
    assert!(error.contains("refused by the hook"), "{error}");
    free();

    repo.hook("pre-commit", "exit 0");
    git(top, &["reset", "-q"]);
    assert!(commit(top, "m").is_err(), "nothing is staged");
    free();

    let mut stale = undoable(top).unwrap();
    stale.commit = git(top, &["rev-parse", "HEAD^"]);
    assert!(undo_commit(top, &stale).is_err());
    free();

    repo.hook("post-checkout", "exit 1");
    let error = switch_branch(top, "other").unwrap_err();
    assert!(error.starts_with("switched"), "{error}");
    repo.hook("post-checkout", "exit 0");
    free();

    // Git itself refuses: the switch would overwrite an untracked file.
    stage(top, "clash");
    git(top, &["commit", "-q", "-m", "clash"]);
    assert_eq!(switch_branch(top, "other"), Ok(()));
    fs::write(top.join("clash"), "mine").unwrap();
    assert!(switch_branch(top, "main").is_err());
    stage(top, "next");
    assert!(commit(top, "after").is_ok());
}

/// Every way to write the folder of "top", and of its subfolder.
fn spellings(repo: &Repo, ascii: bool) -> Vec<PathBuf> {
    let top = &repo.top;
    let text = slashes(top);
    let mut all = vec![
        top.clone(),
        top.join("sub"),
        top.join("sub").join(".."),
        top.join(".").join("sub").join("."),
        PathBuf::from(format!("{text}/")),
        PathBuf::from(format!("{text}//sub/../")),
    ];
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let cmd = |line: String| {
            let done = Command::new("cmd").raw_arg(line).output().unwrap();
            assert!(done.status.success(), "{done:?}");
            String::from_utf8_lossy(&done.stdout).trim().to_string()
        };
        let back = text.replace('/', "\\");
        all.push(PathBuf::from(&back));
        all.push(PathBuf::from(format!("{back}\\sub\\")));
        all.push(PathBuf::from(back.to_uppercase()));
        all.push(PathBuf::from(back.to_lowercase()));
        all.push(fs::canonicalize(top).unwrap());
        let junction = repo.root.path().join("junction");
        let link = junction.to_str().unwrap().replace('/', "\\");
        cmd(format!("/d /c mklink /J \"{link}\" \"{back}\""));
        all.push(junction.join("sub"));
        all.push(junction);
        // The 8.3 name, which is the long one where the disk keeps none.
        if ascii {
            let short = cmd(format!("/d /c for %I in (\"{back}\") do @echo %~sI"));
            all.push(PathBuf::from(short));
        }
    }
    #[cfg(unix)]
    {
        let _ = ascii;
        let link = repo.root.path().join("link");
        std::os::unix::fs::symlink(top, &link).unwrap();
        all.push(link.join("sub"));
        all.push(link);
    }
    all
}

#[test]
fn no_spelling_of_an_odd_folder_name_gets_past_a_running_commit() {
    let mut tried = 0;
    for (name, ascii) in [
        ("a long repository name", true),
        ("r\u{e9}po \u{fc}n\u{ef} \u{6e2c}", false),
    ] {
        let repo = Repo::named(name);
        let all = spellings(&repo, ascii);
        let running = repo.held_commit();
        for dir in &all {
            all_refused(&repo.top, dir, "commit");
            tried += 1;
        }
        // Inside ".git" there is nothing to switch, held or not.
        let before = state(&repo.top);
        assert!(switch_branch(&repo.top.join(".git"), "other").is_err());
        assert_eq!(state(&repo.top), before);
        repo.release(running).unwrap();
    }
    let wanted = if cfg!(windows) { 14 + 13 } else { 8 + 8 };
    assert_eq!(tried, wanted);
}

#[test]
fn a_commit_in_a_linked_worktree_leaves_the_main_one_and_a_nested_one_free() {
    let repo = Repo::new();
    let linked = repo.root.path().join("linked");
    git(
        &repo.top,
        &["worktree", "add", "-q", "-b", "side", &slashes(&linked)],
    );
    // A repository of its own inside the worktree.
    let nested = repo.top.join("nested");
    git(&repo.top, &["init", "-q", "nested"]);
    for [key, value] in [["user.name", "t"], ["user.email", "t@t"]] {
        git(&nested, &["config", key, value]);
    }

    repo.holding_hook("pre-commit", "[ -e .hold ] || exit 0");
    fs::write(linked.join(".hold"), "").unwrap();
    stage(&linked, "there");
    let held = linked.clone();
    let running = repo.hold(move || commit(&held, "held").map(drop));

    assert!(switch_branch(&linked, "other").is_err());
    stage(&nested, "inner");
    assert!(commit(&nested, "inner").is_ok());
    assert!(commit(&repo.top, "here").is_ok());
    assert_eq!(switch_branch(&repo.top, "other"), Ok(()));
    repo.release(running).unwrap();
    assert_eq!(git(&linked, &["log", "-1", "--format=%s", "side"]), "held");
}

#[test]
fn whatever_makes_an_action_fail_the_turn_is_free_after_it() {
    type Case = fn(&Repo) -> bool;
    fn lock(repo: &Repo, name: &str) -> PathBuf {
        let file = repo.top.join(".git").join(name);
        fs::write(&file, git(&repo.top, &["rev-parse", "HEAD"]) + "\n").unwrap();
        file
    }
    fn undo_fails(repo: &Repo) -> bool {
        let made = undoable(&repo.top).unwrap();
        undo_commit(&repo.top, &made).is_err()
    }
    // Each returns whether the action failed, and leaves nothing in the way behind.
    let cases: [(&str, Case); 9] = [
        ("commit during a merge", |repo| {
            let mark = lock(repo, "MERGE_HEAD");
            let failed = commit(&repo.top, "m").is_err();
            fs::remove_file(mark).unwrap();
            failed
        }),
        ("commit on a locked index", |repo| {
            let mark = lock(repo, "index.lock");
            let failed = commit(&repo.top, "m").is_err();
            fs::remove_file(mark).unwrap();
            failed
        }),
        ("switch on a locked index", |repo| {
            let mark = lock(repo, "index.lock");
            let failed = switch_branch(&repo.top, "other").is_err();
            fs::remove_file(mark).unwrap();
            failed
        }),
        ("switch to a branch in use", |repo| {
            let linked = slashes(&repo.root.path().join("linked"));
            git(&repo.top, &["worktree", "add", "-q", &linked, "other"]);
            let failed = switch_branch(&repo.top, "other").is_err();
            git(&repo.top, &["worktree", "remove", &linked]);
            failed
        }),
        ("undo during a merge", |repo| {
            let mark = lock(repo, "MERGE_HEAD");
            let failed = undo_fails(repo);
            fs::remove_file(mark).unwrap();
            failed
        }),
        ("undo of a pushed commit", |repo| {
            git(
                &repo.top,
                &["update-ref", "refs/remotes/origin/main", "HEAD"],
            );
            undo_fails(repo)
        }),
        ("undo of a tagged commit", |repo| {
            git(&repo.top, &["tag", "v1"]);
            undo_fails(repo)
        }),
        ("undo of a first commit, detached", |repo| {
            git(&repo.top, &["checkout", "-q", "--detach", "HEAD^"]);
            undo_fails(repo)
        }),
        ("undo of a merge commit", |repo| {
            let args = [
                "commit-tree",
                "HEAD^{tree}",
                "-p",
                "HEAD",
                "-p",
                "HEAD^",
                "-m",
                "m",
            ];
            let merge = git(&repo.top, &args);
            git(&repo.top, &["update-ref", "HEAD", &merge]);
            undo_fails(repo)
        }),
    ];
    for (name, case) in cases {
        let repo = Repo::new();
        assert!(case(&repo), "{name} did not fail");
        assert_eq!(switch_branch(&repo.top, "other"), Ok(()), "after {name}");
    }
}

/// Starts all "actions" at the same moment and returns what each got.
fn at_once<T: Send>(actions: Vec<Box<dyn FnOnce() -> T + Send + '_>>) -> Vec<T> {
    let start = Barrier::new(actions.len());
    thread::scope(|scope| {
        let running: Vec<_> = actions
            .into_iter()
            .map(|action| {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    action()
                })
            })
            .collect();
        running.into_iter().map(|t| t.join().unwrap()).collect()
    })
}

#[test]
fn of_many_commits_at_once_one_is_made() {
    let repo = Repo::new();
    for round in 0..5 {
        stage(&repo.top, &format!("many{round}"));
        let count = || git(&repo.top, &["rev-list", "--count", "HEAD"]);
        let before: u32 = count().parse().unwrap();
        let mut actions: Vec<Box<dyn FnOnce() -> Result<Committed, String> + Send + '_>> =
            Vec::new();
        for _ in 0..8 {
            actions.push(Box::new(|| commit(&repo.top, "m")));
        }
        let got = at_once(actions);
        assert_eq!(got.iter().filter(|g| g.is_ok()).count(), 1, "{got:?}");
        assert_eq!(count(), (before + 1).to_string());
        for error in got.into_iter().filter_map(Result::err) {
            // Never git's own complaint about a lock.
            assert!(!error.contains("lock"), "{error}");
        }
    }
}

#[test]
fn a_commit_and_a_switch_at_once_never_mix() {
    let repo = Repo::new();
    let top = &repo.top;
    for round in 0..25 {
        stage(top, &format!("mix{round}"));
        let on = git(top, &["symbolic-ref", "--short", "HEAD"]);
        let to = if on == "main" { "other" } else { "main" };
        let before = git(top, &["rev-parse", "--short", &on]);
        type Got = (Option<Committed>, Result<(), String>);
        let got = at_once::<Got>(vec![
            Box::new(|| match commit(top, "m") {
                Ok(made) => (Some(made), Ok(())),
                Err(why) => (None, Err(why)),
            }),
            Box::new(move || (None, switch_branch(top, to))),
        ]);
        let [(made, commit_said), (_, switch_said)] = &got[..] else {
            panic!("two actions");
        };
        assert!(commit_said.is_ok() || switch_said.is_ok(), "{got:?}");
        for error in [commit_said, switch_said]
            .into_iter()
            .filter_map(|r| r.as_ref().err())
        {
            assert!(!error.contains("lock"), "{round}: {error}");
        }
        let now = git(top, &["symbolic-ref", "--short", "HEAD"]);
        assert_eq!(now, if switch_said.is_ok() { to } else { &on }, "{round}");
        if let Some(made) = made {
            let branch = made.branch.as_deref().unwrap();
            assert_eq!(
                git(top, &["rev-parse", "--short", branch]),
                made.id,
                "{round}"
            );
            // A commit made before the switch is on the branch it started on.
            if switch_said.is_err() {
                assert_eq!(branch, on);
                assert_ne!(made.id, before);
            }
        }
    }
}
