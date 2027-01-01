//! Undo of the last commit or discard on the staging page, against real repositories.

use std::path::Path;
use std::time::Instant;

use arvine::gui::stage_commit::{Sent, MAX_MESSAGE};
use arvine::gui::stage_page::undo::{made_by, run_keeping, run_undo, warning, UndoJob};
use arvine::gui::stage_page::{load, Act, Choice, Page, Side, Target};
use arvine_mux::commit::{commit, Committed};
use arvine_mux::discarded::LIMIT;

type Reply = Result<Option<String>, String>;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn put(dir: &Path, name: &str, bytes: impl AsRef<[u8]>) {
    std::fs::write(dir.join(name), bytes).expect("write");
}

fn got(dir: &Path, name: &str) -> Option<Vec<u8>> {
    std::fs::read(dir.join(name)).ok()
}

/// Lines 1 to 30, with the named ones changed.
fn numbered(changed: &[usize]) -> String {
    let line = |i| match changed.contains(&i) {
        true => format!("new {i}\n"),
        false => format!("{i}\n"),
    };
    (1..=30).map(line).collect()
}

/// "a" has changes in two places, "b" one, "gone" is deleted, "d" is untracked.
fn repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    git(dir, &["init", "-q"]);
    for (key, value) in [
        ("core.autocrlf", "false"),
        ("core.hooksPath", ".git/none"),
        ("user.name", "t"),
        ("user.email", "t@t"),
        ("commit.gpgsign", "false"),
    ] {
        git(dir, &["config", key, value]);
    }
    for name in ["a", "b", "gone"] {
        put(dir, name, numbered(&[]));
    }
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "base"]);
    put(dir, "a", numbered(&[2, 4, 20]));
    put(dir, "b", numbered(&[5]));
    std::fs::remove_file(dir.join("gone")).expect("remove");
    put(dir, "d", "one\ntwo\n");
    tmp
}

fn read(page: &mut Page) {
    let (number, cwd, before, choice) = page.start_load(Instant::now()).expect("a place");
    assert!(page.loaded(number, load(&cwd, &before, choice)));
}

fn go(page: &mut Page, tab: u64, dir: &Path) {
    page.go(Some((tab, dir.to_path_buf())));
    read(page);
}

fn open(dir: &Path) -> Page {
    let mut page = Page::default();
    go(&mut page, 1, dir);
    page
}

fn pick(page: &mut Page, side: Side, path: &str) {
    page.choose(Choice {
        side,
        path: path.into(),
    });
    read(page);
}

fn act(page: &mut Page, act: Act, target: Target) -> bool {
    let job = page.press(act, target).expect("offered");
    let done = run_keeping(&job);
    let ok = done.is_ok();
    assert!(page.acted_keeping(job.number, done));
    read(page);
    ok
}

fn discard(page: &mut Page, path: &str) {
    pick(page, Side::Unstaged, path);
    assert!(act(page, Act::Discard, Target::File));
}

fn send(page: &mut Page, message: &str) -> Sent {
    let tab = page.tab().expect("tab");
    page.messages.focus(tab);
    page.messages.paste(message);
    page.start_commit().expect("can commit")
}

fn answer(page: &mut Page, sent: &Sent, done: Result<Committed, String>) {
    let made = done.as_ref().ok().and_then(|c| made_by(&sent.cwd, c));
    page.committed(sent, done);
    page.offer_commit(sent, made);
    read(page);
}

/// Stages "b" and commits it through the page.
fn commit_b(page: &mut Page, message: &str) {
    pick(page, Side::Unstaged, "b");
    assert!(act(page, Act::Stage, Target::File));
    let sent = send(page, message);
    let done = commit(&sent.cwd, &sent.message);
    assert!(done.is_ok(), "{done:?}");
    answer(page, &sent, done);
}

fn undo(page: &mut Page) -> Reply {
    let job = page.press_undo().expect("offered");
    let done = run_undo(&job);
    assert!(page.undone(&job, done.clone()));
    read(page);
    done
}

fn head(dir: &Path) -> String {
    git(dir, &["rev-parse", "HEAD"])
}

fn said(page: &Page, tab: u64) -> Option<Result<String, String>> {
    page.messages.outcome(tab).cloned()
}

#[test]
fn a_commit_is_taken_back_and_its_message_returns() {
    for message in ["subject", "subject\n\nbody one\nbody two"] {
        let tmp = repo();
        let dir = tmp.path();
        let before = head(dir);
        let mut page = open(dir);
        commit_b(&mut page, message);
        assert_eq!(page.undo_label().as_deref(), Some("Undo commit"));
        assert_eq!(page.messages.text(1), "");
        let line = said(&page, 1);
        assert!(undo(&mut page).is_ok());
        assert_eq!(head(dir), before);
        assert_eq!(git(dir, &["diff", "--cached", "--name-only"]), "b");
        assert_eq!(page.messages.text(1), message);
        let now = said(&page, 1);
        assert!(matches!(now, Some(Ok(_))) && now != line, "{now:?}");
        assert!(page.undo_label().is_none() && page.press_undo().is_none());
        assert!(page.note().is_none());
    }
}

#[test]
fn every_kind_of_discard_is_taken_back() {
    let cases: [(&str, Target); 5] = [
        ("a", Target::File),
        ("a", Target::Hunk(1)),
        ("a", Target::Marked),
        ("d", Target::File),
        ("gone", Target::File),
    ];
    for (path, target) in cases {
        let tmp = repo();
        let dir = tmp.path();
        let before = got(dir, path);
        let mut page = open(dir);
        pick(&mut page, Side::Unstaged, path);
        if target == Target::Marked {
            page.mark(0, 1, false);
        }
        assert!(act(&mut page, Act::Discard, target), "{path} {target:?}");
        assert_ne!(got(dir, path), before, "{path} {target:?}");
        let label = page.undo_label().expect("offered");
        assert!(label.starts_with("Undo discard of ") && label.ends_with(path));
        assert_eq!(undo(&mut page), Ok(None), "{path} {target:?}");
        assert_eq!(got(dir, path), before, "{path} {target:?}");
        assert!(page.undo_label().is_none() && page.note().is_none());
    }
}

#[test]
fn nothing_is_offered_without_something_to_take_back() {
    let tmp = repo();
    let dir = tmp.path();
    let mut page = open(dir);
    assert!(page.undo_label().is_none() && page.press_undo().is_none());
    pick(&mut page, Side::Unstaged, "b");
    assert!(act(&mut page, Act::Stage, Target::File));
    assert!(page.undo_label().is_none(), "stage");
    pick(&mut page, Side::Staged, "b");
    assert!(act(&mut page, Act::Unstage, Target::File));
    assert!(page.undo_label().is_none(), "unstage");
    pick(&mut page, Side::Unstaged, "a");
    put(dir, "a", numbered(&[9]));
    assert!(!act(&mut page, Act::Discard, Target::File));
    assert!(page.undo_label().is_none(), "refused");

    put(dir, "big", vec![0; LIMIT as usize + 1]);
    read(&mut page);
    discard(&mut page, "big");
    assert_eq!(got(dir, "big"), None, "discarded all the same");
    assert!(page.undo_label().is_none(), "too large");

    pick(&mut page, Side::Unstaged, "b");
    assert!(act(&mut page, Act::Stage, Target::File));
    let sent = send(&mut page, "no");
    answer(&mut page, &sent, Err("hook said no".into()));
    assert!(page.undo_label().is_none(), "failed commit");

    let made = commit(dir, "mine").expect("commit");
    assert!(made_by(dir, &made).is_some());
    git(dir, &["commit", "-qm", "theirs", "--allow-empty"]);
    assert!(made_by(dir, &made).is_none(), "HEAD moved on");
}

#[test]
fn only_the_newest_one_is_kept_and_other_actions_drop_it() {
    let tmp = repo();
    let dir = tmp.path();
    let mut page = open(dir);
    discard(&mut page, "d");
    discard(&mut page, "a");
    assert!(page.undo_label().expect("newer").ends_with(" a"));

    // Cancel of the question keeps the older one.
    pick(&mut page, Side::Unstaged, "b");
    let job = page.press(Act::Discard, Target::File).expect("offered");
    assert!(
        page.undo_label().is_none(),
        "not while the question is open"
    );
    assert!(page.press_undo().is_none());
    page.cancel(job.number);
    read(&mut page);
    assert!(page.undo_label().expect("kept").ends_with(" a"));

    commit_b(&mut page, "newer");
    assert_eq!(page.undo_label().as_deref(), Some("Undo commit"));
    discard(&mut page, "gone");
    assert!(page.undo_label().expect("discard").ends_with("gone"));

    // A started action drops it, also when it is refused.
    put(dir, "new", "1\n");
    read(&mut page);
    pick(&mut page, Side::Unstaged, "new");
    put(dir, "new", "2\n");
    assert!(!act(&mut page, Act::Stage, Target::File));
    assert!(page.undo_label().is_none(), "refused");

    discard(&mut page, "new");
    assert!(page.undo_label().is_some());
    put(dir, "c", "c\n");
    read(&mut page);
    pick(&mut page, Side::Unstaged, "c");
    assert!(act(&mut page, Act::Stage, Target::File));
    assert!(page.undo_label().is_none(), "another action");

    put(dir, "e", "e\n");
    read(&mut page);
    discard(&mut page, "e");
    let sent = send(&mut page, "started");
    assert!(page.undo_label().is_none() && page.press_undo().is_none());
    answer(&mut page, &sent, Err("no".into()));
    assert!(page.undo_label().is_none(), "a commit was started");
}

#[test]
fn another_tab_or_folder_drops_it_and_late_answers_offer_nothing() {
    let (tmp, other) = (repo(), repo());
    let dir = tmp.path();
    for (tab, folder) in [(2, dir), (1, other.path()), (2, other.path())] {
        put(dir, "d", "one\n");
        let mut page = open(dir);
        discard(&mut page, "d");
        go(&mut page, tab, folder);
        assert!(page.undo_label().is_none() && page.press_undo().is_none());
        go(&mut page, 1, dir);
        assert!(page.undo_label().is_none(), "it does not come back");

        // The discard ends on another page.
        put(dir, "d", "one\n");
        read(&mut page);
        pick(&mut page, Side::Unstaged, "d");
        let job = page.press(Act::Discard, Target::File).expect("offered");
        go(&mut page, tab, folder);
        assert!(!page.acted_keeping(job.number, run_keeping(&job)));
        assert!(page.undo_label().is_none());

        // The commit ends on another page.
        put(dir, "b", format!("{tab} {}\n", folder.display()));
        go(&mut page, 1, dir);
        pick(&mut page, Side::Unstaged, "b");
        assert!(act(&mut page, Act::Stage, Target::File));
        let sent = send(&mut page, "late");
        go(&mut page, tab, folder);
        let done = commit(&sent.cwd, &sent.message);
        answer(&mut page, &sent, done);
        assert!(page.undo_label().is_none(), "{tab} {folder:?}");
    }
}

#[test]
fn the_buttons_are_inert_while_an_undo_runs() {
    let tmp = repo();
    let dir = tmp.path();
    let mut page = open(dir);
    pick(&mut page, Side::Unstaged, "b");
    assert!(act(&mut page, Act::Stage, Target::File));
    page.messages.focus(1);
    page.messages.paste("typed");

    pick(&mut page, Side::Unstaged, "d");
    let job = page.press(Act::Discard, Target::File).expect("offered");
    assert!(page.acted_keeping(job.number, run_keeping(&job)));
    assert!(
        page.undo_label().is_some(),
        "shown while the lists are read"
    );
    assert!(page.press_undo().is_none(), "but inert");
    read(&mut page);
    pick(&mut page, Side::Unstaged, "a");

    let job = page.press_undo().expect("offered");
    assert_eq!(got(dir, "d"), None, "the page itself touches no file");
    assert!(page.undo_label().is_none());
    assert!(page.press_undo().is_none(), "pressed twice");
    assert!(page.press(Act::Stage, Target::File).is_none());
    assert!(!page.can_commit() && page.start_commit().is_none());
    assert!(!page.due(true, Instant::now()), "nothing is read");
    let done = run_undo(&job);
    assert!(page.undone(&job, done));
    assert!(page.press_undo().is_none(), "taken back");
    assert!(page.press(Act::Stage, Target::File).is_none(), "rereads");
    assert!(page.due(true, Instant::now()));
    read(&mut page);
    assert!(page.press(Act::Stage, Target::File).is_some());
}

#[test]
fn a_refused_undo_says_why_and_can_be_tried_again() {
    let tmp = repo();
    let dir = tmp.path();
    let mut page = open(dir);
    discard(&mut page, "a");
    put(dir, "a", "edited since\n");
    assert!(undo(&mut page).is_err());
    assert_eq!(got(dir, "a"), Some(b"edited since\n".to_vec()));
    assert!(page.note().is_some_and(|why| why.contains("changed")));
    assert!(page.undo_label().is_some(), "still offered");
    put(dir, "a", numbered(&[]));
    assert_eq!(undo(&mut page), Ok(None));
    assert_eq!(got(dir, "a"), Some(numbered(&[2, 4, 20]).into_bytes()));
    assert!(page.note().is_none() && page.undo_label().is_none());

    commit_b(&mut page, "tagged");
    let (made, line) = (head(dir), said(&page, 1));
    git(dir, &["tag", "v1"]);
    assert!(undo(&mut page).is_err());
    assert_eq!(head(dir), made);
    assert_eq!((page.messages.text(1), said(&page, 1)), ("", line));
    assert!(page.note().is_some() && page.undo_label().is_some());
    git(dir, &["tag", "-d", "v1"]);
    assert!(undo(&mut page).is_ok());
    assert_eq!(page.messages.text(1), "tagged");
}

/// A commit, its undo pressed but not answered.
fn pending(dir: &Path) -> (Page, UndoJob) {
    let mut page = open(dir);
    commit_b(&mut page, "mine");
    let job = page.press_undo().expect("offered");
    (page, job)
}

#[test]
fn a_late_answer_changes_only_the_field_it_came_from() {
    let (tmp, other) = (repo(), repo());
    for (tab, folder) in [(2, tmp.path()), (2, other.path()), (1, other.path())] {
        for refused in [false, true] {
            let dir = repo();
            let (mut page, job) = pending(dir.path());
            let folder = if folder == tmp.path() {
                dir.path()
            } else {
                folder
            };
            go(&mut page, tab, folder);
            let done = match refused {
                true => Err("late".to_string()),
                false => run_undo(&job),
            };
            assert!(!page.undone(&job, done));
            assert!(page.note().is_none() && page.undo_label().is_none());
            assert!(page.due(true, Instant::now()) || page.start_load(Instant::now()).is_some());
            let want = if refused { "" } else { "mine" };
            assert_eq!(page.messages.text(1), want, "{tab} {refused}");
            if tab != 1 {
                assert_eq!(page.messages.text(tab), "");
                assert!(said(&page, tab).is_none());
            }
        }
    }
}

#[test]
fn the_message_fills_only_an_empty_field_and_is_cut() {
    let long = "é".repeat(MAX_MESSAGE + 5);
    let cases = [
        ("", "back", "back".to_string()),
        ("typed", "back", "typed".to_string()),
        (" ", "back", " ".to_string()),
        ("", long.as_str(), "é".repeat(MAX_MESSAGE)),
    ];
    for (typed, message, want) in cases {
        let tmp = repo();
        let (mut page, job) = pending(tmp.path());
        page.messages.focus(1);
        page.messages.paste(typed);
        assert!(page.undone(&job, Ok(Some(message.to_string()))));
        assert_eq!(page.messages.text(1), want);
    }
}

#[test]
fn a_newer_commit_line_is_not_replaced() {
    for finished in [false, true] {
        let tmp = repo();
        let dir = tmp.path();
        let (mut page, job) = pending(dir);
        go(&mut page, 2, dir);
        go(&mut page, 1, dir);
        put(dir, "a", "newer\n");
        read(&mut page);
        pick(&mut page, Side::Unstaged, "a");
        assert!(act(&mut page, Act::Stage, Target::File));
        let sent = send(&mut page, "newer");
        if finished {
            let done = commit(&sent.cwd, &sent.message);
            answer(&mut page, &sent, done);
        }
        let line = said(&page, 1);
        assert!(!page.undone(&job, Ok(Some("mine".into()))));
        assert_eq!(said(&page, 1), line, "{finished}");
    }
}

#[test]
fn a_hidden_character_in_a_name_is_never_drawn_raw() {
    let long = format!("{}\u{202e}txt.exe", "n".repeat(90));
    for name in ["x\u{202e}gpj.txt", "z\u{200b}y", long.as_str()] {
        let tmp = repo();
        let mut page = open(tmp.path());
        put(tmp.path(), name, "1\n");
        read(&mut page);
        discard(&mut page, name);
        let label = page.undo_label().expect("offered");
        let raw = label.contains(['\u{202e}', '\u{200b}']);
        assert!(!raw && label.contains("U+20"), "{label}");
        assert!(label.chars().count() < 90, "{label}");
        // A refusal names the file too.
        put(tmp.path(), name, "edited\n");
        let why = undo(&mut page).expect_err("refused");
        let note = page.note().expect("note");
        assert_eq!(note, why);
        let raw = note.contains(['\u{202e}', '\u{200b}']);
        assert!(!raw && note.contains("U+20"), "{note}");
        std::fs::remove_file(tmp.path().join(name)).expect("remove");
        // Once the file is as the discard left it, it works again.
        read(&mut page);
        assert_eq!(undo(&mut page), Ok(None));
        assert_eq!(got(tmp.path(), name), Some(b"1\n".to_vec()));
    }
}

#[test]
fn the_question_names_the_limit() {
    let megabytes = (LIMIT / 1024 / 1024).to_string();
    assert!(warning().contains(&megabytes), "{}", warning());
}

/// Bytes and names the list above does not have, from the top folder and from one below it.
#[test]
fn a_discard_is_taken_back_for_any_bytes_name_and_tab_folder() {
    let limit = vec![0; LIMIT as usize];
    let crlf: &[u8] = b"one\r\ntwo\r\n";
    // Path, what HEAD holds (none: untracked), what stands there before the discard.
    type Case<'a> = (&'a str, Option<&'a [u8]>, &'a [u8]);
    let cases: [Case; 8] = [
        ("sub/deep/er/new", None, b"nested\n"),
        ("empty", None, b""),
        ("\u{fc} \u{65e5} name.txt", None, b"text\n"),
        ("exactly_the_limit", None, &limit),
        ("sub/crlf", Some(crlf), b"one\r\nTWO\r\n"),
        ("open_end", Some(b"one"), b"two"),
        ("binary", Some(b"\0\x01"), b"\0\xff\xfe"),
        ("emptied", Some(b"full\n"), b""),
    ];
    let mut ran = 0;
    for below in ["", "sub"] {
        for (path, head_bytes, before) in cases {
            let tmp = repo();
            let dir = tmp.path();
            std::fs::create_dir_all(dir.join("sub/deep/er")).expect("folders");
            put(dir, "sub/kept", "kept\n");
            git(dir, &["add", "sub/kept"]);
            if let Some(bytes) = head_bytes {
                put(dir, path, bytes);
                git(dir, &["add", path]);
            }
            git(dir, &["commit", "-qm", "more", "--", "sub/kept"]);
            if head_bytes.is_some() {
                git(dir, &["commit", "-qm", "one more", "--", path]);
            }
            put(dir, path, before);
            let mut page = Page::default();
            go(&mut page, 1, &dir.join(below));
            discard(&mut page, path);
            let after = got(dir, path);
            assert!(after.as_deref() != Some(before), "{below:?} {path}");
            assert!(page.undo_label().is_some(), "{below:?} {path}");
            assert_eq!(undo(&mut page), Ok(None), "{below:?} {path}");
            assert!(
                got(dir, path).as_deref() == Some(before),
                "{below:?} {path}"
            );
            assert!(page.press_undo().is_none());
            ran += 1;
        }
    }
    assert_eq!(ran, 16);
}

#[test]
fn a_commit_is_taken_back_wherever_head_stands() {
    let long = "\u{e9}".repeat(MAX_MESSAGE);
    let messages = [
        "gr\u{fc}n \u{65e5}\u{672c}",
        "a\n\n\nb",
        "  lead",
        "-m x",
        long.as_str(),
    ];
    let mut ran = 0;
    for setup in ["branch", "detached", "first", "below"] {
        for message in messages {
            let tmp = repo();
            let dir = tmp.path();
            match setup {
                "detached" => drop(git(dir, &["checkout", "-q", "--detach"])),
                "first" => drop(git(dir, &["update-ref", "-d", "HEAD"])),
                _ => {}
            }
            std::fs::create_dir(dir.join("sub")).expect("folder");
            let cwd = if setup == "below" {
                dir.join("sub")
            } else {
                dir.to_path_buf()
            };
            git(dir, &["add", "b"]);
            let index = git(dir, &["ls-files", "-s"]);
            let was = (setup != "first").then(|| head(dir));
            let mut page = Page::default();
            go(&mut page, 1, &cwd);
            let sent = send(&mut page, message);
            let done = commit(&sent.cwd, &sent.message);
            let recorded = done
                .as_ref()
                .map(|_| git(dir, &["log", "-1", "--format=%B"]));
            let recorded = recorded.expect("commit");
            answer(&mut page, &sent, done);
            assert_eq!(page.undo_label().as_deref(), Some("Undo commit"), "{setup}");
            assert!(undo(&mut page).is_ok(), "{setup} {:?}", page.note());
            let now = (setup != "first").then(|| head(dir));
            assert_eq!(now, was, "{setup}");
            assert_eq!(git(dir, &["ls-files", "-s"]), index, "{setup}");
            assert!(
                page.messages.text(1) == recorded.trim_end(),
                "{setup} {message:.20?}"
            );
            assert!(page.press_undo().is_none());
            ran += 1;
        }
    }
    assert_eq!(ran, 20);
}

/// Each cause refuses, changes nothing and keeps the offer; without it the same press works.
#[test]
fn a_refused_commit_undo_changes_nothing_until_the_cause_is_gone() {
    let mut ran = 0;
    for cause in ["pushed", "moved", "switched", "merging", "no repository"] {
        let tmp = repo();
        let dir = tmp.path();
        let mut page = open(dir);
        commit_b(&mut page, "mine");
        let (made, line) = (head(dir), said(&page, 1));
        let branch = git(dir, &["symbolic-ref", "--short", "HEAD"]);
        match cause {
            "pushed" => drop(git(dir, &["update-ref", "refs/remotes/o/m", "HEAD"])),
            "moved" => drop(git(dir, &["commit", "-qm", "other", "--allow-empty"])),
            "switched" => drop(git(dir, &["checkout", "-qb", "side"])),
            "merging" => put(dir, ".git/MERGE_HEAD", format!("{made}\n")),
            _ => std::fs::rename(dir.join(".git"), dir.join("hidden")).expect("hide"),
        }
        let why = undo(&mut page).expect_err(cause);
        assert_eq!(page.note(), Some(why.as_str()), "{cause}");
        assert_eq!(said(&page, 1), line, "{cause}");
        assert_eq!(page.messages.text(1), "", "{cause}");
        assert!(page.undo_label().is_some(), "{cause}");
        match cause {
            "pushed" => drop(git(dir, &["update-ref", "-d", "refs/remotes/o/m"])),
            "moved" => drop(git(dir, &["reset", "-q", "--soft", &made])),
            "switched" => drop(git(dir, &["checkout", "-q", &branch])),
            "merging" => std::fs::remove_file(dir.join(".git/MERGE_HEAD")).expect("done"),
            _ => std::fs::rename(dir.join("hidden"), dir.join(".git")).expect("show"),
        }
        assert_eq!(head(dir), made, "{cause}");
        read(&mut page);
        assert!(undo(&mut page).is_ok(), "{cause} {:?}", page.note());
        assert_eq!(page.messages.text(1), "mine", "{cause}");
        assert!(page.note().is_none(), "{cause}");
        ran += 1;
    }
    assert_eq!(ran, 5);
}

#[test]
fn a_file_made_since_the_discard_is_never_overwritten() {
    let mut ran = 0;
    for path in ["d", "gone", "a"] {
        let tmp = repo();
        let dir = tmp.path();
        let mut page = open(dir);
        discard(&mut page, path);
        put(dir, path, "someone else\n");
        assert!(undo(&mut page).is_err(), "{path}");
        assert_eq!(got(dir, path), Some(b"someone else\n".to_vec()), "{path}");
        ran += 1;
    }
    assert_eq!(ran, 3);
}

/// Looking around is no action.
#[test]
fn looking_around_keeps_the_offer() {
    let tmp = repo();
    let dir = tmp.path();
    let mut page = open(dir);
    discard(&mut page, "d");
    pick(&mut page, Side::Unstaged, "a");
    page.mark(0, 1, false);
    page.mark(0, 4, true);
    page.refresh();
    go(&mut page, 1, dir);
    put(dir, "a", "changed in a terminal\n");
    read(&mut page);
    git(dir, &["commit", "-qm", "terminal", "--allow-empty"]);
    read(&mut page);
    assert!(page.undo_label().is_some());
    assert_eq!(undo(&mut page), Ok(None));
}
