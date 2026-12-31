//! Taking back the last commit, against real git in temporary folders.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use arvine_mux::undo_commit::{undo_commit, undoable, Undoable};

type Files = BTreeMap<PathBuf, Vec<u8>>;
/// The refs, what HEAD is, the index and the files.
type State = (String, String, Vec<u8>, Files);
type Step = fn(&Path);

const MESSAGE: &str = "Grüße, 世界\n\nsecond line\n# not a comment\n\nSigned-off-by: t <t@t>";

fn run(dir: &Path, args: &[&str]) -> Output {
    let mut git = Command::new("git");
    git.arg("-C").arg(dir).args(args).env("GIT_EDITOR", ":");
    git.output().unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = run(dir, args);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn put(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

fn commit(dir: &Path, name: &str, text: &str, message: &str) -> String {
    put(dir, name, text);
    git(dir, &["add", name]);
    git(
        dir,
        &["commit", "-q", "--cleanup=whitespace", "-m", message],
    );
    git(dir, &["rev-parse", "HEAD"])
}

/// A repository without commits, on the branch "trunk".
fn empty() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("repo");
    std::fs::create_dir(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    git(&dir, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    for [key, value] in [
        ["user.name", "t"],
        ["user.email", "t@t"],
        ["commit.gpgsign", "false"],
        ["tag.gpgsign", "false"],
        ["core.hooksPath", ".git/hooks"],
        ["core.autocrlf", "false"],
    ] {
        git(&dir, &["config", key, value]);
    }
    (temp, dir)
}

/// Two commits on "trunk".
fn repo() -> (tempfile::TempDir, PathBuf) {
    let (temp, dir) = empty();
    commit(&dir, "a", "one\n", "one");
    commit(&dir, "a", "two\n", MESSAGE);
    (temp, dir)
}

fn made(dir: &Path) -> Undoable {
    undoable(dir).unwrap()
}

fn state(dir: &Path) -> State {
    let refs = git(dir, &["for-each-ref", "--format=%(refname) %(objectname)"]);
    let branch = run(dir, &["symbolic-ref", "-q", "HEAD"]).stdout;
    let at = run(dir, &["rev-parse", "-q", "--verify", "HEAD"]).stdout;
    let head = format!(
        "{} {}",
        String::from_utf8_lossy(&branch),
        String::from_utf8_lossy(&at)
    );
    let index = git(dir, &["rev-parse", "--git-path", "index"]);
    let index = std::fs::read(dir.join(index)).unwrap_or_default();
    let mut files = Files::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() && !path.ends_with(".git") {
            let bytes = std::fs::read(&path).unwrap();
            files.insert(path, bytes);
        }
    }
    (refs, head, index, files)
}

fn refused(dir: &Path, made: &Undoable, case: &str) {
    let before = state(dir);
    let got = undo_commit(dir, made);
    assert!(got.is_err(), "{case}: {got:?}");
    assert_eq!(state(dir), before, "{case}");
}

#[test]
fn the_commit_is_taken_back_and_nothing_else_changes() {
    let (_temp, dir) = repo();
    let first = git(&dir, &["rev-parse", "HEAD^"]);
    let tree = git(&dir, &["rev-parse", "HEAD^{tree}"]);
    let got = made(&dir);
    assert_eq!(got.commit, git(&dir, &["rev-parse", "HEAD"]));
    assert_eq!(got.branch.as_deref(), Some("trunk"));
    put(&dir, "b", "staged\r\n");
    git(&dir, &["add", "b"]);
    put(&dir, "a", "edited\n");
    put(&dir, "c", "untracked");
    let (_, _, index, files) = state(&dir);

    assert_eq!(undo_commit(&dir, &got).as_deref(), Ok(MESSAGE));

    assert_eq!(git(&dir, &["rev-parse", "trunk"]), first);
    assert_eq!(git(&dir, &["symbolic-ref", "HEAD"]), "refs/heads/trunk");
    let after = state(&dir);
    assert_eq!((after.2, after.3), (index, files));
    refused(&dir, &got, "a second time");

    git(&dir, &["rm", "-q", "--cached", "b"]);
    assert_eq!(git(&dir, &["write-tree"]), tree);
    git(&dir, &["commit", "-q", "-m", "again"]);
    assert_eq!(git(&dir, &["rev-parse", "HEAD^{tree}"]), tree);
}

#[test]
fn two_commits_are_taken_back_one_after_the_other_from_a_subfolder() {
    let (_temp, dir) = repo();
    let root = git(&dir, &["rev-parse", "HEAD^"]);
    commit(&dir, "a", "three\n", "three");
    std::fs::create_dir(dir.join("sub")).unwrap();
    let sub = dir.join("sub");
    assert_eq!(undo_commit(&sub, &made(&sub)).as_deref(), Ok("three"));
    assert_eq!(undo_commit(&sub, &made(&sub)).as_deref(), Ok(MESSAGE));
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), root);
    assert_eq!(git(&dir, &["show", ":a"]), "three");
}

#[test]
fn a_detached_head_moves_alone() {
    let (_temp, dir) = repo();
    let tip = git(&dir, &["rev-parse", "trunk"]);
    git(&dir, &["checkout", "-q", "--detach"]);
    let got = made(&dir);
    assert_eq!(got.branch, None);
    assert!(undo_commit(&dir, &got).is_ok());
    let parent = git(&dir, &["rev-parse", "trunk^"]);
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), parent);
    assert_eq!(git(&dir, &["rev-parse", "trunk"]), tip);
    assert!(!run(&dir, &["symbolic-ref", "-q", "HEAD"]).status.success());
}

#[test]
fn a_linked_worktree_moves_only_its_own_branch() {
    let (_temp, dir) = repo();
    git(&dir, &["worktree", "add", "-q", "-b", "side", "../linked"]);
    let linked = dir.join("../linked");
    let tip = git(&dir, &["rev-parse", "trunk"]);
    commit(&linked, "a", "side\n", "side");
    let main = state(&dir);
    assert_eq!(undo_commit(&linked, &made(&linked)).as_deref(), Ok("side"));
    assert_eq!(git(&dir, &["rev-parse", "side"]), tip);
    assert_eq!(git(&dir, &["rev-parse", "trunk"]), tip);
    assert_eq!(state(&dir).2, main.2);
}

#[test]
fn the_first_commit_leaves_the_branch_without_commits() {
    let (_temp, dir) = empty();
    assert_eq!(undoable(&dir), None);
    let id = commit(&dir, "a", "one\n", MESSAGE);
    let (_, _, index, files) = state(&dir);
    assert_eq!(undo_commit(&dir, &made(&dir)).as_deref(), Ok(MESSAGE));
    assert_eq!(undoable(&dir), None);
    assert_eq!(git(&dir, &["symbolic-ref", "HEAD"]), "refs/heads/trunk");
    assert_eq!(git(&dir, &["for-each-ref"]), "");
    let after = state(&dir);
    assert_eq!((after.2, after.3), (index, files));
    assert_eq!(git(&dir, &["diff", "--cached", "--name-only"]), "a");
    // What the doc comment says about the reflogs.
    assert!(!dir.join(".git/logs/refs/heads/trunk").exists());
    let head = std::fs::read_to_string(dir.join(".git/logs/HEAD")).unwrap();
    assert!(head.contains(&id), "{head}");
}

#[test]
fn a_replaced_parent_is_not_followed() {
    let (_temp, dir) = repo();
    let parent = git(&dir, &["rev-parse", "HEAD^"]);
    let tip = git(&dir, &["rev-parse", "HEAD"]);
    git(&dir, &["replace", "--graft", &tip]);
    assert_eq!(undo_commit(&dir, &made(&dir)).as_deref(), Ok(MESSAGE));
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), parent);

    // The older way to say the same, a file that lists a commit without its parents.
    let (_temp, dir) = repo();
    let parent = git(&dir, &["rev-parse", "HEAD^"]);
    let tip = git(&dir, &["rev-parse", "HEAD"]);
    put(&dir, ".git/info/grafts", &format!("{tip}\n"));
    assert_eq!(undo_commit(&dir, &made(&dir)).as_deref(), Ok(MESSAGE));
    assert_eq!(
        run(&dir, &["rev-parse", "HEAD"]).stdout,
        format!("{parent}\n").as_bytes()
    );
}

#[test]
fn no_hook_runs() {
    let (_temp, dir) = repo();
    let got = made(&dir);
    let hook = dir.join(".git/hooks/reference-transaction");
    std::fs::write(&hook, "#!/bin/sh\necho ran >> ran\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&hook, mode).unwrap();
    }
    assert!(undo_commit(&dir, &got).is_ok());
    assert!(!dir.join("ran").exists());
}

#[test]
fn a_head_that_is_no_longer_the_commit_made_is_left_alone() {
    let cases: [(&str, Step); 4] = [
        ("amended", |d| {
            git(d, &["commit", "-q", "--amend", "-m", "amended"]);
        }),
        ("committed past", |d| {
            commit(d, "a", "three\n", "three");
        }),
        ("another branch", |d| {
            git(d, &["checkout", "-q", "-b", "other"]);
        }),
        ("detached", |d| {
            git(d, &["checkout", "-q", "--detach"]);
        }),
    ];
    for (case, change) in cases {
        let (_temp, dir) = repo();
        let got = made(&dir);
        change(&dir);
        refused(&dir, &got, case);
    }
}

#[test]
fn a_commit_that_others_may_have_is_left_alone() {
    let cases: [(&str, Step); 6] = [
        ("pushed", |d| {
            git(d, &["push", "-q", "far", "trunk"]);
        }),
        ("remote ahead", |d| {
            commit(d, "a", "three\n", "three");
            git(d, &["push", "-q", "far", "trunk"]);
            git(d, &["reset", "-q", "--keep", "HEAD^"]);
        }),
        ("tag", |d| {
            git(d, &["tag", "v1"]);
        }),
        ("annotated tag", |d| {
            git(d, &["tag", "-a", "-m", "v1", "v1"]);
        }),
        ("tag on a descendant", |d| {
            commit(d, "a", "three\n", "three");
            git(d, &["tag", "v1"]);
            git(d, &["reset", "-q", "--keep", "HEAD^"]);
        }),
        ("merge commit", |d| {
            git(d, &["checkout", "-q", "-b", "other", "HEAD^"]);
            commit(d, "b", "b\n", "b");
            git(d, &["checkout", "-q", "trunk"]);
            git(d, &["merge", "-q", "--no-ff", "--no-edit", "other"]);
        }),
    ];
    for (case, share) in cases {
        let (temp, dir) = repo();
        git(temp.path(), &["init", "-q", "--bare", "far.git"]);
        git(&dir, &["remote", "add", "far", "../far.git"]);
        share(&dir);
        refused(&dir, &made(&dir), case);
    }
}

#[test]
fn nothing_moves_while_git_is_busy() {
    // "other" and "trunk" change the same line.
    let cases: [(&str, Step); 6] = [
        ("rebase", |d| {
            run(d, &["rebase", "-q", "-x", "false", "HEAD^"]);
        }),
        ("merge", |d| {
            run(d, &["merge", "-q", "--no-commit", "-s", "ours", "other"]);
        }),
        ("cherry-pick", |d| {
            run(d, &["cherry-pick", "other"]);
        }),
        ("revert", |d| {
            run(d, &["revert", "--no-edit", "HEAD^"]);
        }),
        ("conflicts", |d| {
            put(d, "a", "stashed\n");
            git(d, &["stash", "-q"]);
            commit(d, "a", "three\n", "three");
            run(d, &["stash", "pop", "-q"]);
        }),
        ("locked ref", |d| {
            put(d, ".git/refs/heads/trunk.lock", "");
        }),
    ];
    for (case, start) in cases {
        let (_temp, dir) = repo();
        git(&dir, &["checkout", "-q", "-b", "other", "HEAD^"]);
        commit(&dir, "a", "other\n", "other");
        git(&dir, &["checkout", "-q", "trunk"]);
        start(&dir);
        refused(&dir, &made(&dir), case);
    }
}

#[test]
fn outside_a_work_tree_there_is_nothing_to_take_back() {
    let (temp, dir) = repo();
    let got = made(&dir);
    git(temp.path(), &["clone", "-q", "--bare", "repo", "bare.git"]);
    let plain = temp.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    for place in [plain, temp.path().join("bare.git"), dir.join("gone")] {
        assert_eq!(undoable(&place), None, "{place:?}");
        assert!(undo_commit(&place, &got).is_err(), "{place:?}");
    }
    assert_eq!(made(&dir), got);
}

/// Undoes what "commit" made and checks that only the branch moved, to "parent".
fn taken_back(dir: &Path, parent: &str, case: &str) -> String {
    let (_, _, index, files) = state(dir);
    let got = undo_commit(dir, &made(dir));
    let message = got.unwrap_or_else(|e| panic!("{case}: {e}"));
    assert_eq!(git(dir, &["rev-parse", "HEAD"]), parent, "{case}");
    let after = state(dir);
    assert_eq!((after.2, after.3), (index, files), "{case}");
    message
}

/// The message as the commit object holds it.
fn recorded(dir: &Path) -> String {
    let out = run(dir, &["cat-file", "commit", "HEAD"]).stdout;
    let text = String::from_utf8(out).unwrap();
    let (_, message) = text.split_once("\n\n").unwrap();
    message.trim_end_matches('\n').to_string()
}

#[test]
fn every_message_the_window_records_comes_back_whole() {
    let huge = "long line 0123456789\n".repeat(20_000);
    let messages = [
        "x",
        "two\nlines",
        "\n\nblank lines around\n\n\n",
        "windows\r\nline\r\n\r\nendings\r\n",
        "  indented\n\ttab  \n\n\n\nmany gaps",
        "# hash first\n#second",
        "-d --help %H %P %n",
        "parent 0000000000000000000000000000000000000000",
        "émoji 🐄 und Ümlaut",
        &huge,
    ];
    let (_temp, dir) = repo();
    let parent = git(&dir, &["rev-parse", "HEAD"]);
    let mut seen = std::collections::HashSet::new();
    for message in messages {
        put(&dir, "a", &format!("{}\n", seen.len()));
        git(&dir, &["add", "a"]);
        arvine_mux::commit::commit(&dir, message).unwrap();
        let expected = recorded(&dir);
        let case: String = message.chars().take(40).collect();
        assert_eq!(taken_back(&dir, &parent, &case), expected, "{case}");
        // Committing what came back records the same message again.
        arvine_mux::commit::commit(&dir, &expected).unwrap();
        assert_eq!(recorded(&dir), expected, "{case}");
        git(&dir, &["reset", "-q", "--soft", &parent]);
        seen.insert(expected);
    }
    assert_eq!(seen.len(), 10);
}

#[test]
fn an_empty_message_comes_back_empty() {
    for first in [true, false] {
        let (_temp, dir) = empty();
        if !first {
            commit(&dir, "a", "one\n", "one");
        }
        put(&dir, "b", "b");
        git(&dir, &["add", "b"]);
        git(&dir, &["commit", "-q", "--allow-empty-message", "-m", ""]);
        let got = undo_commit(&dir, &made(&dir));
        assert_eq!(got.as_deref(), Ok(""), "first: {first}");
        assert_eq!(undoable(&dir).is_none(), first);
    }
}

#[test]
fn user_settings_change_nothing() {
    let cases = [
        ["log.showSignature", "true"],
        ["log.decorate", "full"],
        ["i18n.logOutputEncoding", "ISO-8859-1"],
        ["format.pretty", "oneline"],
        ["color.ui", "always"],
        ["core.abbrev", "4"],
        ["core.logAllRefUpdates", "false"],
        ["core.warnAmbiguousRefs", "true"],
        ["log.date", "relative"],
    ];
    for [key, value] in cases {
        let (_temp, dir) = repo();
        git(&dir, &["config", key, value]);
        let parent = git(&dir, &["rev-parse", "HEAD^"]);
        assert_eq!(taken_back(&dir, &parent, key), MESSAGE, "{key}");
    }
}

#[test]
fn what_does_not_share_the_commit_is_no_reason_to_refuse() {
    let cases: [(&str, Step); 9] = [
        ("tag on the parent", |d| {
            git(d, &["tag", "v0", "HEAD^"]);
        }),
        ("tag of a tree", |d| {
            git(d, &["tag", "tree", "HEAD^{tree}"]);
        }),
        ("annotated tag of a blob", |d| {
            git(d, &["tag", "-a", "-m", "b", "blob", "HEAD:a"]);
        }),
        ("another local branch", |d| {
            git(d, &["branch", "keep"]);
        }),
        ("remote at the parent", |d| {
            git(d, &["update-ref", "refs/remotes/origin/trunk", "HEAD^"]);
        }),
        ("stale index lock", |d| {
            put(d, ".git/index.lock", "");
        }),
        ("packed refs", |d| {
            git(d, &["pack-refs", "--all"]);
        }),
        ("a file named like the commit", |d| {
            let id = git(d, &["rev-parse", "HEAD"]);
            put(d, &id, "");
        }),
        ("a tag named like the branch", |d| {
            git(d, &["tag", "trunk", "HEAD^"]);
        }),
    ];
    for (case, prepare) in cases {
        let (_temp, dir) = repo();
        let parent = git(&dir, &["rev-parse", "HEAD^"]);
        prepare(&dir);
        taken_back(&dir, &parent, case);
        assert_eq!(
            git(&dir, &["rev-parse", "trunk^{commit}^{tree}"]),
            git(&dir, &["rev-parse", &format!("{parent}^{{tree}}")]),
            "{case}"
        );
    }
}

#[test]
fn a_branch_with_an_unusual_name_moves() {
    let names = ["feat/a/b", "fé-ü-牛", "-", "refs/heads/x", "v1.0@x"];
    for name in names {
        let (_temp, dir) = repo();
        let full = format!("refs/heads/{name}");
        git(&dir, &["update-ref", &full, "HEAD"]);
        git(&dir, &["symbolic-ref", "HEAD", &full]);
        let parent = git(&dir, &["rev-parse", "HEAD^"]);
        assert_eq!(made(&dir).branch.as_deref(), Some(name));
        taken_back(&dir, &parent, name);
        assert_eq!(git(&dir, &["rev-parse", &full]), parent, "{name}");
    }
}

#[test]
fn a_first_commit_that_cannot_go_stays() {
    let cases: [(&str, Step); 3] = [
        ("detached", |d| {
            git(d, &["checkout", "-q", "--detach"]);
        }),
        ("tagged", |d| {
            git(d, &["tag", "v1"]);
        }),
        ("tracked", |d| {
            git(d, &["update-ref", "refs/remotes/origin/trunk", "HEAD"]);
        }),
    ];
    for (case, prepare) in cases {
        let (_temp, dir) = empty();
        commit(&dir, "a", "one\n", "one");
        prepare(&dir);
        refused(&dir, &made(&dir), case);
    }
}

#[test]
fn a_packed_first_commit_can_be_taken_back() {
    let (_temp, dir) = empty();
    commit(&dir, "a", "one\n", "one");
    git(&dir, &["pack-refs", "--all"]);
    assert_eq!(undo_commit(&dir, &made(&dir)).as_deref(), Ok("one"));
    assert_eq!(git(&dir, &["for-each-ref"]), "");
}

#[test]
fn a_shallow_end_is_not_taken_for_a_first_commit() {
    let (temp, dir) = repo();
    let url = format!("file://{}", dir.to_str().unwrap().replace('\\', "/"));
    git(
        temp.path(),
        &["clone", "-q", "--depth", "1", &url, "shallow"],
    );
    let shallow = temp.path().join("shallow");
    git(&shallow, &["remote", "remove", "origin"]);
    refused(&shallow, &made(&shallow), "the end of a shallow clone");

    // A commit made on top of that end has its parent here.
    for [key, value] in [["user.name", "t"], ["user.email", "t@t"]] {
        git(&shallow, &["config", key, value]);
    }
    git(&shallow, &["config", "commit.gpgsign", "false"]);
    let end = git(&shallow, &["rev-parse", "HEAD"]);
    commit(&shallow, "a", "three\n", "three");
    assert_eq!(taken_back(&shallow, &end, "on a shallow end"), "three");
}

#[test]
fn a_head_that_was_detached_and_is_on_a_branch_now_is_left_alone() {
    let (_temp, dir) = repo();
    git(&dir, &["checkout", "-q", "--detach"]);
    let got = made(&dir);
    git(&dir, &["checkout", "-q", "trunk"]);
    refused(&dir, &got, "on a branch now");
    git(&dir, &["checkout", "-q", "--orphan", "new"]);
    refused(&dir, &got, "on a branch without commits");
    assert_eq!(undoable(&dir), None);
}

#[test]
fn an_operation_without_conflicts_left_still_stops_it() {
    let cases = [
        ("cherry-pick", "other", "CHERRY_PICK_HEAD"),
        ("revert", "HEAD^", "REVERT_HEAD"),
    ];
    for (what, from, mark) in cases {
        let (_temp, dir) = repo();
        git(&dir, &["checkout", "-q", "-b", "other", "HEAD^"]);
        commit(&dir, "a", "other\n", "other");
        git(&dir, &["checkout", "-q", "trunk"]);
        run(&dir, &[what, from]);
        git(&dir, &["add", "-A"]);
        git(&dir, &["rev-parse", "--verify", mark]);
        assert_eq!(git(&dir, &["ls-files", "--unmerged"]), "", "{what}");
        refused(&dir, &made(&dir), what);
    }
}

#[test]
fn an_unreadable_index_and_an_octopus_are_refused() {
    let (_temp, dir) = repo();
    let got = made(&dir);
    put(&dir, ".git/index", "not an index");
    refused(&dir, &got, "broken index");

    let (_temp, dir) = repo();
    for name in ["b", "c"] {
        git(&dir, &["checkout", "-q", "-b", name, "trunk"]);
        commit(&dir, name, name, name);
    }
    git(&dir, &["checkout", "-q", "trunk"]);
    git(&dir, &["merge", "-q", "--no-ff", "--no-edit", "b", "c"]);
    refused(&dir, &made(&dir), "octopus");
}

#[test]
fn a_reftable_repository_behaves_the_same() {
    let (_temp, dir) = repo();
    // Git's usage text names the subcommand only where it has it.
    let help = run(&dir, &["refs", "-h"]);
    let help = [help.stdout, help.stderr].concat();
    let help = String::from_utf8_lossy(&help);
    if !help.contains("refs migrate") {
        // Written to the stream itself: the harness hides what "eprintln!" says on a pass.
        let why = format!("reftable not checked, git has no \"refs migrate\": {help}");
        std::io::Write::write_all(&mut std::io::stderr(), why.as_bytes()).unwrap();
        return;
    }
    git(&dir, &["refs", "migrate", "--ref-format=reftable"]);
    let parent = git(&dir, &["rev-parse", "HEAD^"]);
    assert_eq!(taken_back(&dir, &parent, "reftable"), MESSAGE);
    assert_eq!(taken_back_first(&dir), "one");
}

fn taken_back_first(dir: &Path) -> String {
    let message = undo_commit(dir, &made(dir)).unwrap();
    assert_eq!(undoable(dir), None);
    assert_eq!(git(dir, &["for-each-ref"]), "");
    message
}
