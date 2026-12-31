//! "commit" records what is staged the way "git commit" does.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use arvine_mux::commit::{commit, Committed};
use tempfile::TempDir;

type Setup<'a> = &'a dyn Fn(&Path) -> PathBuf;
type Change<'a> = (&'a str, &'a dyn Fn(&Path));
type Snapshot = (String, String, Vec<(PathBuf, Vec<u8>)>);

fn base() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("commit-{}", std::process::id()))
}

/// The library's git inherits this process's environment, so it is set once for the whole
/// binary, before any test runs git. Every test wants the same values.
fn environment() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let base = base();
        fs::create_dir_all(base.join("tmp")).unwrap();
        fs::write(base.join("gitconfig"), "").unwrap();
        std::env::set_var("GIT_CONFIG_GLOBAL", base.join("gitconfig"));
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        std::env::set_var("GIT_AUTHOR_DATE", "2001-02-03T04:05:06Z");
        std::env::set_var("GIT_COMMITTER_DATE", "2001-02-03T04:05:06Z");
        for name in ["TMP", "TEMP", "TMPDIR"] {
            std::env::set_var(name, base.join("tmp"));
        }
    });
}

/// "commit", one call at a time, so that the private temp folder can be checked after it.
fn committed(cwd: &Path, message: &str) -> Result<Committed, String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let got = commit(cwd, message);
    let left: Vec<_> = fs::read_dir(base().join("tmp"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "files left behind: {left:?}");
    got
}

fn run(dir: &Path, args: &[&str]) -> std::process::Output {
    let mut git = Command::new("git");
    git.arg("-C").arg(dir).args(args).output().unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = run(dir, args);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn put(dir: &Path, name: &str, text: &str) {
    fs::write(dir.join(name), text).unwrap();
}

/// An empty repository in "r" of a new folder.
fn empty() -> (TempDir, PathBuf) {
    environment();
    let temp = tempfile::tempdir_in(base()).unwrap();
    let repo = temp.path().join("r");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "t"]);
    git(&repo, &["config", "user.email", "t@t"]);
    (temp, repo)
}

fn add(repo: &Path, name: &str, text: &str) {
    put(repo, name, text);
    git(repo, &["add", name]);
}

fn save(repo: &Path, name: &str, text: &str) {
    add(repo, name, text);
    git(repo, &["commit", "-q", "-m", name]);
}

/// A repository with one commit and one staged change.
fn staged() -> (TempDir, PathBuf) {
    let (temp, repo) = empty();
    save(&repo, "a", "one\n");
    add(&repo, "a", "two\n");
    (temp, repo)
}

fn hook(repo: &Path, folder: &str, name: &str, body: &str) {
    let folder = repo.join(folder);
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join(name);
    fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn head(repo: &Path) -> String {
    let out = run(repo, &["rev-parse", "-q", "--verify", "HEAD"]);
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// The index, what is not staged, and every file of the working tree.
fn snapshot(repo: &Path) -> Snapshot {
    fn walk(dir: &Path, found: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with(".git") {
                continue;
            }
            if path.is_dir() {
                walk(&path, found);
            } else {
                found.push((path.clone(), fs::read(&path).unwrap()));
            }
        }
    }
    let mut files = Vec::new();
    walk(repo, &mut files);
    files.sort();
    let index = git(repo, &["ls-files", "-s"]);
    (index, git(repo, &["diff"]), files)
}

/// Commits in one copy with "commit" and in another with git, and compares.
fn same_as_git(label: &str, setup: Setup, message: &str) {
    let (_one, one) = empty();
    let (_two, two) = empty();
    let (ours, theirs) = (setup(&one), setup(&two));
    let file = theirs.join("../message");
    fs::write(&file, message).unwrap();
    git(&theirs, &["commit", "-q", "-F", file.to_str().unwrap()]);
    fs::remove_file(&file).unwrap();

    let (_, _, files) = snapshot(&ours);
    let unstaged = git(&ours, &["diff"]);
    let got = committed(&ours, message).unwrap_or_else(|e| panic!("{label}: {e}"));

    for args in [["cat-file", "commit", "HEAD"], ["ls-files", "-s", "--"]] {
        assert_eq!(git(&ours, &args), git(&theirs, &args), "{label}");
    }
    assert_eq!(snapshot(&ours).2, files, "{label}");
    assert_eq!(git(&ours, &["diff"]), unstaged, "{label}");
    assert_eq!(
        got.id,
        git(&ours, &["rev-parse", "--short", "HEAD"]),
        "{label}"
    );
    let body = git(&ours, &["log", "-1", "--format=%B"]);
    assert_eq!(Some(got.summary.as_str()), body.lines().next(), "{label}");
    let branch = git(&ours, &["branch", "--show-current"]);
    let branch = (!branch.is_empty()).then_some(branch);
    assert_eq!(got.branch, branch, "{label}");
}

#[test]
fn a_message_is_recorded_as_git_records_it() {
    let long = "long line of words\n".repeat(600);
    let huge = "x".repeat(100_000);
    for message in [
        "plain",
        "# not a comment\n# nor this\n\nbody\n# last",
        "say \"hi\" and 'bye' %PATH% $HOME `x` \\ &",
        "\u{fc}n\u{ef}code \u{2014} \u{4e2d} \u{1f389}\n\n\u{e9}",
        "subject\r\n\r\nbody\r\nmore\r\n",
        "-m is not a flag",
        "--amend",
        "\n\n  subject  \n\n\n\nbody   \n\n",
        "subject\nsecond line of it\n\nSigned-off-by: a <a@b>",
        &long,
        &huge,
    ] {
        let setup = |repo: &Path| {
            save(repo, "a", "one\n");
            add(repo, "a", "two\n");
            repo.to_path_buf()
        };
        same_as_git(
            &message.chars().take(40).collect::<String>(),
            &setup,
            message,
        );
    }
}

#[test]
fn comment_lines_stay_whatever_the_cleanup_setting_says() {
    for mode in ["strip", "verbatim", "scissors", "default"] {
        let (_temp, repo) = staged();
        git(&repo, &["config", "commit.cleanup", mode]);
        let got = committed(&repo, "# subject  \n\n# body").unwrap();
        assert_eq!(got.summary, "# subject", "{mode}");
        let body = git(&repo, &["log", "-1", "--format=%B"]);
        assert_eq!(body, "# subject\n\n# body", "{mode}");
    }
}

#[test]
fn each_kind_of_repository_state_commits_as_git_does() {
    let states: [(&str, Setup); 9] = [
        ("first commit", &|repo| {
            add(repo, "a", "one\n");
            put(repo, "untracked", "u");
            repo.to_path_buf()
        }),
        ("detached", &|repo| {
            save(repo, "a", "one\n");
            git(repo, &["checkout", "-q", "--detach"]);
            add(repo, "a", "two\n");
            repo.to_path_buf()
        }),
        ("subfolder", &|repo| {
            save(repo, "a", "one\n");
            fs::create_dir(repo.join("sub")).unwrap();
            add(repo, "a", "two\n");
            git(repo, &["config", "diff.relative", "true"]);
            repo.join("sub")
        }),
        ("linked worktree", &|repo| {
            save(repo, "a", "one\n");
            git(repo, &["worktree", "add", "-q", "-b", "side", "../wt"]);
            let tree = repo.join("../wt");
            add(&tree, "a", "two\n");
            tree
        }),
        ("partial stage", &|repo| {
            save(repo, "a", "one\n");
            add(repo, "a", "two\n");
            put(repo, "a", "three\n");
            put(repo, "new", "n\r\n");
            repo.to_path_buf()
        }),
        ("rename", &|repo| {
            save(repo, "a", "one\n");
            git(repo, &["mv", "a", "b c"]);
            repo.to_path_buf()
        }),
        ("delete", &|repo| {
            save(repo, "a", "one\n");
            git(repo, &["rm", "-q", "a"]);
            repo.to_path_buf()
        }),
        ("squash merge", &|repo| {
            save(repo, "a", "one\n");
            git(repo, &["checkout", "-q", "-b", "side"]);
            save(repo, "b", "b\n");
            git(repo, &["checkout", "-q", "main"]);
            git(repo, &["merge", "-q", "--squash", "side"]);
            repo.to_path_buf()
        }),
        ("empty new file", &|repo| {
            save(repo, "a", "one\n");
            add(repo, "empty", "");
            repo.to_path_buf()
        }),
    ];
    for (label, setup) in states {
        same_as_git(label, setup, "message");
    }
}

/// "a" on "main" and on "side" differ; "main" is checked out.
fn diverged(repo: &Path) {
    save(repo, "a", "one\n");
    git(repo, &["checkout", "-q", "-b", "side"]);
    save(repo, "a", "side\n");
    save(repo, "s", "s\n");
    git(repo, &["checkout", "-q", "main"]);
    save(repo, "a", "main\n");
}

/// Stops on the conflict in "a"; with "solve", stages a solution.
fn stopped(repo: &Path, args: &[&str], solve: bool) {
    diverged(repo);
    assert!(!run(repo, args).status.success(), "{args:?}");
    if solve {
        add(repo, "a", "solved\n");
    }
}

#[test]
fn a_state_git_should_not_commit_from_is_refused_and_left_alone() {
    let states: [Change; 15] = [
        ("empty repository", &|_| {}),
        ("clean", &|r| save(r, "a", "one\n")),
        ("only unstaged and untracked", &|r| {
            save(r, "a", "one\n");
            put(r, "a", "two\n");
            put(r, "new", "n");
        }),
        ("only intent to add", &|r| {
            save(r, "a", "one\n");
            put(r, "new", "n\n");
            git(r, &["add", "-N", "new"]);
        }),
        ("merge conflict", &|r| stopped(r, &["merge", "side"], false)),
        ("merge solved", &|r| stopped(r, &["merge", "side"], true)),
        ("merge not committed", &|r| {
            save(r, "a", "one\n");
            git(r, &["checkout", "-q", "-b", "side"]);
            save(r, "s", "s\n");
            git(r, &["checkout", "-q", "main"]);
            git(r, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
        }),
        ("rebase", &|r| stopped(r, &["rebase", "side"], true)),
        ("rebase by patches", &|r| {
            stopped(r, &["rebase", "--apply", "side"], true)
        }),
        ("am", &|r| {
            diverged(r);
            let patch = git(r, &["format-patch", "-1", "side~1", "--stdout"]);
            put(r, "../patch", &(patch + "\n"));
            assert!(!run(r, &["am", "../patch"]).status.success());
            add(r, "a", "solved\n");
        }),
        ("cherry-pick", &|r| {
            stopped(r, &["cherry-pick", "side~1"], true)
        }),
        ("revert", &|r| {
            save(r, "a", "one\n");
            save(r, "a", "two\n");
            save(r, "a", "three\n");
            assert!(!run(r, &["revert", "--no-edit", "HEAD~1"]).status.success());
            add(r, "a", "solved\n");
        }),
        ("several picks, one committed by hand", &|r| {
            stopped(r, &["cherry-pick", "side~1", "side"], true);
            git(r, &["commit", "-q", "-m", "by hand"]);
            add(r, "b", "b\n");
        }),
        ("conflict from a stash", &|r| {
            save(r, "a", "one\n");
            put(r, "a", "stashed\n");
            git(r, &["stash", "-q"]);
            save(r, "a", "two\n");
            assert!(!run(r, &["stash", "pop"]).status.success());
        }),
        ("unchanged after staging", &|r| {
            save(r, "a", "one\n");
            add(r, "a", "two\n");
            add(r, "a", "one\n");
        }),
    ];
    for (label, setup) in states {
        let (_temp, repo) = empty();
        setup(&repo);
        hook(&repo, ".git/hooks", "pre-commit", "echo ran > .git/ran");
        let before = (head(&repo), snapshot(&repo));
        let got = committed(&repo, "message");
        assert!(got.is_err(), "{label}: {got:?}");
        assert!(!got.unwrap_err().is_empty(), "{label}");
        assert_eq!((head(&repo), snapshot(&repo)), before, "{label}");
        assert!(!repo.join(".git/ran").exists(), "{label}");
    }
}

#[test]
fn a_blank_message_is_refused_before_any_hook() {
    let (_temp, repo) = staged();
    hook(&repo, ".git/hooks", "pre-commit", "echo ran > .git/ran");
    let before = head(&repo);
    for message in ["", " ", "\n\n", " \t\r\n ", "\u{a0}\u{3000}"] {
        assert!(committed(&repo, message).is_err(), "{message:?}");
    }
    assert_eq!(head(&repo), before);
    assert!(!repo.join(".git/ran").exists());
}

#[test]
fn a_folder_outside_any_repository_is_an_error() {
    environment();
    let temp = tempfile::tempdir_in(base()).unwrap();
    for cwd in [temp.path().to_path_buf(), temp.path().join("missing")] {
        assert!(committed(&cwd, "m").is_err(), "{cwd:?}");
    }
}

#[test]
fn the_users_hooks_run() {
    let names = [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
    ];
    for folder in [".git/hooks", "own hooks"] {
        let (_temp, repo) = staged();
        if folder != ".git/hooks" {
            git(&repo, &["config", "core.hooksPath", folder]);
        }
        for name in names {
            let mut body = format!("echo {name} >> .git/ran");
            if name == "commit-msg" {
                body += "\nprintf 'rewritten\\nrest\\n' > \"$1\"";
            }
            hook(&repo, folder, name, &body);
        }
        let got = committed(&repo, "typed").unwrap();
        assert_eq!(got.summary, "rewritten", "{folder}");
        let ran = fs::read_to_string(repo.join(".git/ran")).unwrap();
        assert_eq!(ran.lines().collect::<Vec<_>>(), names, "{folder}");
    }
}

#[test]
fn a_failing_hook_gives_its_output_and_nothing_is_committed() {
    let loud = "i=0; while [ $i -lt 400 ]; do echo \"noise line $i\"; i=$((i+1)); done\n\
                printf '\\033[31mred\\033[0m\\a\\r\\n'; echo THE-END >&2; exit 1";
    for name in ["pre-commit", "prepare-commit-msg", "commit-msg"] {
        for (body, said) in [
            ("echo broken; exit 1", "broken"),
            (loud, "THE-END"),
            ("exit 3", ""),
        ] {
            let (_temp, repo) = staged();
            put(&repo, "a", "three\n");
            put(&repo, "new", "n");
            hook(&repo, ".git/hooks", name, body);
            let before = (head(&repo), snapshot(&repo));
            let error = committed(&repo, "m").unwrap_err();
            assert!(error.contains(said), "{name}: {error}");
            assert!(!error.trim().is_empty(), "{name}");
            assert!(error.chars().count() <= 2000, "{name}");
            let control = |c: char| c.is_control() && c != '\n';
            assert!(!error.contains(control), "{name}: {error:?}");
            assert_eq!((head(&repo), snapshot(&repo)), before, "{name}");
        }
    }
}

#[test]
fn what_a_failing_hook_staged_stays() {
    let (_temp, repo) = staged();
    let body = "echo h > h; git add h; exit 1";
    hook(&repo, ".git/hooks", "pre-commit", body);
    let before = head(&repo);
    assert!(committed(&repo, "m").is_err());
    assert_eq!(head(&repo), before);
    assert!(git(&repo, &["ls-files"]).contains('h'));
}

#[test]
fn a_missing_identity_gives_gits_own_error() {
    let (_temp, repo) = staged();
    git(&repo, &["config", "--unset", "user.name"]);
    git(&repo, &["config", "--unset", "user.email"]);
    git(&repo, &["config", "user.useConfigOnly", "true"]);
    let before = head(&repo);
    let error = committed(&repo, "m").unwrap_err();
    assert!(error.contains("user.email"), "{error}");
    assert_eq!(head(&repo), before);
}

#[test]
fn a_commit_is_signed_when_the_user_asks_for_it_and_not_made_when_signing_fails() {
    let good = "cat > /dev/null\necho '[GNUPG:] SIG_CREATED D' >&2\n\
                printf '%s\\n' '-----BEGIN PGP SIGNATURE-----' fake '-----END PGP SIGNATURE-----'";
    for (body, signs) in [(good, true), ("cat > /dev/null; exit 1", false)] {
        let (_temp, repo) = staged();
        hook(&repo, ".git", "signer", body);
        let signer = repo.join(".git/signer");
        let signer = signer.to_str().unwrap().replace('\\', "/");
        git(&repo, &["config", "gpg.program", &signer]);
        git(&repo, &["config", "commit.gpgsign", "true"]);
        let before = head(&repo);
        let got = committed(&repo, "m");
        assert_eq!(got.is_ok(), signs, "{got:?}");
        assert_eq!(head(&repo) != before, signs);
        let raw = git(&repo, &["cat-file", "commit", "HEAD"]);
        assert_eq!(raw.contains("BEGIN PGP SIGNATURE"), signs, "{raw}");
    }
}

#[test]
fn no_editor_and_no_terminal_prompt_can_open() {
    let (_temp, repo) = staged();
    git(
        &repo,
        &["config", "core.editor", "echo open > .git/opened;"],
    );
    git(&repo, &["config", "commit.verbose", "true"]);
    git(&repo, &["config", "commit.status", "true"]);
    let body = "echo \"$GIT_EDITOR $GIT_TERMINAL_PROMPT\" > .git/env";
    hook(&repo, ".git/hooks", "pre-commit", body);
    assert_eq!(committed(&repo, "m").unwrap().summary, "m");
    let seen = fs::read_to_string(repo.join(".git/env")).unwrap();
    assert_eq!(seen.trim(), ": 0");
    assert!(!repo.join(".git/opened").exists());
}

#[test]
fn a_process_a_hook_leaves_behind_does_not_hold_up_the_commit() {
    for name in ["pre-commit", "post-commit"] {
        let (_temp, repo) = staged();
        hook(&repo, ".git/hooks", name, "sleep 120 &");
        let start = Instant::now();
        committed(&repo, "m").unwrap();
        let took = start.elapsed();
        eprintln!("{name} took {took:?}");
        assert!(took < Duration::from_secs(90), "{name}: {took:?}");
    }
    let (_temp, repo) = staged();
    hook(
        &repo,
        ".git/hooks",
        "pre-commit",
        "sleep 120 & echo said; exit 1",
    );
    let start = Instant::now();
    assert_eq!(committed(&repo, "m").unwrap_err(), "said");
    assert!(start.elapsed() < Duration::from_secs(90));
}

// Attack on the finished unit.

/// An empty repository with the given folder name and further "init" arguments.
fn init(name: &str, args: &[&str]) -> (TempDir, PathBuf) {
    environment();
    let temp = tempfile::tempdir_in(base()).unwrap();
    let repo = temp.path().join(name);
    fs::create_dir(&repo).unwrap();
    git(&repo, &[&["init", "-q", "-b", "main"][..], args].concat());
    git(&repo, &["config", "user.name", "t"]);
    git(&repo, &["config", "user.email", "t@t"]);
    (temp, repo)
}

#[test]
fn an_operation_in_progress_is_seen_however_refs_are_stored() {
    let mut cases = 0;
    for format in ["files", "reftable"] {
        let format = format!("--ref-format={format}");
        for args in [
            &["merge", "side"][..],
            &["rebase", "side"],
            &["cherry-pick", "side~1"],
            &["cherry-pick", "side~1", "side"],
            &["revert", "--no-edit", "HEAD~1"],
        ] {
            let (_temp, repo) = init("r", &[&format]);
            if args[0] == "revert" {
                for text in ["one\n", "two\n", "three\n"] {
                    save(&repo, "a", text);
                }
                assert!(!run(&repo, args).status.success());
                add(&repo, "a", "solved\n");
            } else {
                stopped(&repo, args, true);
            }
            let before = (head(&repo), snapshot(&repo));
            let got = committed(&repo, "m");
            assert!(got.is_err(), "{format} {args:?}: {got:?}");
            assert_eq!((head(&repo), snapshot(&repo)), before, "{args:?}");
            cases += 1;
        }
    }
    assert_eq!(cases, 10);
}

#[test]
fn a_finished_or_given_up_operation_does_not_block() {
    let finished: [Change; 7] = [
        ("merge given up", &|r| {
            stopped(r, &["merge", "side"], false);
            git(r, &["merge", "--abort"]);
        }),
        ("rebase given up", &|r| {
            stopped(r, &["rebase", "side"], false);
            git(r, &["rebase", "--abort"]);
        }),
        ("rebase finished", &|r| {
            diverged(r);
            git(r, &["rebase", "-q", "-X", "theirs", "side"]);
        }),
        ("pick given up", &|r| {
            stopped(r, &["cherry-pick", "side~1"], false);
            git(r, &["cherry-pick", "--abort"]);
        }),
        ("pick committed by hand", &|r| {
            stopped(r, &["cherry-pick", "side~1"], true);
            git(r, &["commit", "-q", "-m", "by hand"]);
        }),
        ("last of several committed by hand", &|r| {
            diverged(r);
            git(r, &["checkout", "-q", "-b", "pick", "side~2"]);
            save(r, "z", "z\n");
            git(r, &["checkout", "-q", "main"]);
            assert!(!run(r, &["cherry-pick", "pick", "side~1"]).status.success());
            add(r, "a", "solved\n");
            git(r, &["commit", "-q", "-m", "by hand"]);
        }),
        ("merge committed by hand", &|r| {
            stopped(r, &["merge", "side"], true);
            git(r, &["commit", "-q", "-m", "by hand"]);
        }),
    ];
    for (label, setup) in finished {
        let (_temp, repo) = empty();
        setup(&repo);
        add(&repo, "later", "l\n");
        let got = committed(&repo, "later");
        assert!(got.is_ok(), "{label}: {got:?}");
    }
}

#[test]
fn a_linked_worktree_has_its_own_state() {
    for in_main in [true, false] {
        let (_temp, repo) = empty();
        diverged(&repo);
        git(&repo, &["worktree", "add", "-q", "-b", "other", "../wt"]);
        let tree = repo.join("../wt");
        let (busy, free) = if in_main {
            (&repo, &tree)
        } else {
            (&tree, &repo)
        };
        assert!(!run(busy, &["merge", "side"]).status.success());
        add(busy, "a", "solved\n");
        add(free, "f", "f\n");
        assert!(committed(busy, "m").is_err(), "{in_main}");
        let got = committed(free, "m");
        assert!(got.is_ok(), "{in_main}: {got:?}");
    }
}

#[test]
fn settings_that_change_what_git_prints_do_not_change_the_commit() {
    let settings = [
        ["diff.external", "false"],
        ["diff.noprefix", "true"],
        ["diff.ignoreSubmodules", "all"],
        ["status.showUntrackedFiles", "no"],
        ["log.showSignature", "true"],
        ["log.decorate", "full"],
        ["format.pretty", "oneline"],
        ["core.abbrev", "16"],
        ["i18n.logOutputEncoding", "latin1"],
        ["color.ui", "always"],
    ];
    let changes: [Change; 4] = [
        ("text", &|r| add(r, "a", "two\n")),
        ("mode only", &|r| {
            git(r, &["update-index", "--chmod=+x", "a"]);
        }),
        ("submodule only", &|r| {
            let id = head(r);
            let entry = format!("160000,{id},sub");
            git(r, &["update-index", "--add", "--cacheinfo", &entry]);
            fs::create_dir(r.join("sub")).unwrap();
        }),
        ("a file named HEAD", &|r| add(r, "HEAD", "h\n")),
    ];
    for (label, change) in changes {
        let (_temp, repo) = init("r \u{fc}", &[]);
        save(&repo, "a", "one\n");
        for [key, value] in settings {
            git(&repo, &["config", key, value]);
        }
        change(&repo);
        let got = committed(&repo, "s\u{fc}bject\n\nbody");
        let got = got.unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(got.summary, "s\u{fc}bject", "{label}");
        assert!(head(&repo).starts_with(&got.id), "{label}");
        assert_eq!(got.branch.as_deref(), Some("main"), "{label}");
    }
}

#[test]
fn a_branch_name_is_reported_as_git_prints_it() {
    for name in [
        "feature/x",
        "\u{fc}n\u{ef}",
        "refs/heads/x",
        "heads/x",
        "-x-",
    ] {
        let (_temp, repo) = staged();
        let full = format!("refs/heads/{name}");
        git(&repo, &["update-ref", &full, "HEAD"]);
        git(&repo, &["symbolic-ref", "HEAD", &full]);
        git(&repo, &["tag", "main"]);
        let got = committed(&repo, "m").unwrap();
        assert_eq!(got.branch.as_deref(), Some(name));
    }
}

#[test]
fn a_message_git_itself_refuses_or_takes_gets_the_same_answer() {
    let mut cases = 0;
    for message in [
        "Signed-off-by: a <a@b>",
        "a\0b",
        "\u{feff}",
        "#",
        "\"",
        "a\rb",
        "@file",
    ] {
        let (_one, ours) = staged();
        let (_two, theirs) = staged();
        let file = theirs.join("../message");
        fs::write(&file, message).unwrap();
        let git_took = run(&theirs, &["commit", "-q", "-F", file.to_str().unwrap()]);
        fs::remove_file(&file).unwrap();
        let got = committed(&ours, message);
        assert_eq!(
            got.is_ok(),
            git_took.status.success(),
            "{message:?}: {got:?}"
        );
        assert_eq!(head(&ours), head(&theirs), "{message:?}");
        cases += 1;
    }
    assert_eq!(cases, 7);
}

#[test]
fn a_held_index_is_gits_error_and_the_lock_stays() {
    let (_temp, repo) = staged();
    let before = head(&repo);
    put(&repo, ".git/index.lock", "");
    let error = committed(&repo, "m").unwrap_err();
    assert!(error.contains("index.lock"), "{error}");
    assert!(repo.join(".git/index.lock").exists());
    assert_eq!(head(&repo), before);
}

#[test]
fn a_folder_without_a_working_tree_is_an_error() {
    let (_temp, repo) = staged();
    git(&repo, &["clone", "-q", "--bare", ".", "../bare"]);
    for cwd in [repo.join(".git"), repo.join("../bare")] {
        assert!(committed(&cwd, "m").is_err(), "{cwd:?}");
    }
}

#[test]
fn hooks_run_for_a_commit_from_a_subfolder() {
    let (_temp, repo) = staged();
    git(&repo, &["config", "core.hooksPath", "hooks"]);
    hook(&repo, "hooks", "pre-commit", "echo ran > .git/ran");
    fs::create_dir(repo.join("sub")).unwrap();
    committed(&repo.join("sub"), "m").unwrap();
    assert!(repo.join(".git/ran").exists());
}

#[test]
fn long_hook_output_keeps_exactly_its_end() {
    let mut cases = 0;
    for length in [1, 1999, 2000, 2001, 100_000] {
        for unit in ["x", "\u{e9}", "\u{1f389}"] {
            let noise: String = unit.repeat(length - 1) + "E";
            let (_temp, repo) = staged();
            put(&repo, ".git/noise", &noise);
            hook(&repo, ".git/hooks", "pre-commit", "cat .git/noise; exit 1");
            let error = committed(&repo, "m").unwrap_err();
            let skip = length.saturating_sub(2000);
            let want: String = noise.chars().skip(skip).collect();
            assert_eq!(error, want, "{length} {unit}");
            cases += 1;
        }
    }
    assert_eq!(cases, 15);
}

#[test]
fn hook_output_from_a_redirect_to_a_stream_by_name_on_is_reported() {
    for stream in ["/dev/stderr", "/dev/stdout"] {
        let (_temp, repo) = staged();
        let body =
            format!("echo first; echo second > {stream}; echo third >&2; echo fourth; exit 1");
        hook(&repo, ".git/hooks", "pre-commit", &body);
        let error = committed(&repo, "m").unwrap_err();
        // The redirect empties what came before, and what follows may run into its line.
        assert!(error.starts_with("second"), "{stream}: {error:?}");
        assert!(error.ends_with("third\nfourth"), "{stream}: {error:?}");
    }
}

#[test]
fn a_hook_that_writes_to_a_stream_by_name_does_not_fail_for_it() {
    for stream in ["/dev/stderr", "/dev/stdout"] {
        let (_temp, repo) = staged();
        let body = format!("echo said > {stream}");
        hook(&repo, ".git/hooks", "pre-commit", &body);
        let got = committed(&repo, "m");
        assert!(got.is_ok(), "{stream}: {got:?}");
    }
}
