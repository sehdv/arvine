use super::*;

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .expect("git");
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {why}");
}

fn put(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).expect("write");
}

/// "m" is changed, "s" is changed and staged, "u" is untracked.
fn repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    git(dir, &["init", "-q"]);
    put(dir, "m", "one\n");
    put(dir, "s", "one\n");
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "base"]);
    put(dir, "m", "two\n");
    put(dir, "s", "two\n");
    git(dir, &["add", "s"]);
    put(dir, "u", "new\n");
    tmp
}

fn read(page: &mut Page) {
    let (number, cwd, before, choice) = page.start_load(Instant::now()).expect("a place");
    assert!(page.loaded(number, load(&cwd, &before, choice)));
}

fn choice(side: Side, path: &str) -> Choice {
    let path = path.into();
    Choice { side, path }
}

/// A page whose chosen file and diff are read.
fn open(dir: &Path, side: Side, path: &str) -> Page {
    let mut page = Page::default();
    page.go(Some((1, dir.to_path_buf())));
    read(&mut page);
    page.choose(choice(side, path));
    read(&mut page);
    page
}

/// Each offered action of each kind of file, on the whole file and on a hunk.
const OFFERED: [(Side, &str, Act, Target); 6] = [
    (Side::Unstaged, "m", Act::Stage, Target::File),
    (Side::Unstaged, "m", Act::Discard, Target::File),
    (Side::Unstaged, "m", Act::Discard, Target::Hunk(0)),
    (Side::Staged, "s", Act::Unstage, Target::File),
    (Side::Staged, "s", Act::Unstage, Target::Hunk(0)),
    (Side::Unstaged, "u", Act::Discard, Target::File),
];

#[test]
fn ready_is_exactly_when_a_press_gives_a_job() {
    let tmp = repo();
    for (side, path, act, target) in OFFERED {
        for diff in ["none", "error", "loaded"] {
            for hold in [Hold::Free, Hold::Acting, Hold::Rereading] {
                for committing in [false, true] {
                    let case = format!("{path} {act:?} {target:?} {diff} {hold:?} {committing}");
                    let mut page = open(tmp.path(), side, path);
                    match diff {
                        "none" => page.diff = None,
                        "error" => page.diff = Some(Err("no".into())),
                        _ => {}
                    }
                    page.hold = hold;
                    if committing {
                        page.messages.send(1, tmp.path().to_path_buf());
                    }
                    let expected = diff == "loaded" && hold == Hold::Free && !committing;
                    let request = page.request;
                    assert_eq!(page.ready(), expected, "{case}");
                    assert_eq!(page.press(act, target).is_some(), expected, "{case}");
                    if !expected {
                        assert!(page.hold == hold && page.request == request, "{case}");
                    }
                }
            }
        }
    }
}

#[test]
fn ready_follows_the_page_from_choosing_to_the_new_lists() {
    let tmp = repo();
    let mut page = open(tmp.path(), Side::Unstaged, "m");
    assert!(page.ready());

    // Another file: not ready until its diff is read, and the early press is not kept.
    page.choose(choice(Side::Unstaged, "u"));
    assert!(!page.ready());
    assert!(page.press(Act::Discard, Target::File).is_none());
    read(&mut page);
    assert!(page.ready() && page.hold == Hold::Free);

    let job = page.press(Act::Discard, Target::File).expect("a new press");
    assert!(!page.ready(), "a question is open");
    page.cancel(job.number);
    assert!(page.ready());

    let job = page.press(Act::Stage, Target::File).expect("offered");
    assert!(page.acted(job.number, Ok(())));
    assert!(!page.ready(), "the lists are old");
    read(&mut page);
    assert!(page.ready());
}

#[test]
fn a_ready_page_still_refuses_what_it_does_not_offer() {
    let tmp = repo();
    let mut page = open(tmp.path(), Side::Unstaged, "m");
    assert!(page.press(Act::Unstage, Target::File).is_none());
    assert!(page.press(Act::Discard, Target::Marked).is_none());
    assert!(page.press(Act::Discard, Target::Hunk(9)).is_none());
    assert!(page.ready() && page.hold == Hold::Free);
}

/// A commit of another tab or folder counts exactly when it shares one of the two.
#[test]
fn only_a_commit_of_this_tab_or_folder_holds_the_buttons() {
    let (tmp, other) = (repo(), tempfile::tempdir().expect("tempdir"));
    let here = tmp.path().to_path_buf();
    let elsewhere = other.path().to_path_buf();
    let commits = [
        (1, &here, false),
        (1, &elsewhere, false),
        (2, &here, false),
        (2, &elsewhere, true),
    ];
    for (tab, cwd, ready) in commits {
        for done in [Err("refused".to_string()), Err(String::new())] {
            let case = format!("tab {tab} {cwd:?} {done:?}");
            let mut page = open(tmp.path(), Side::Unstaged, "m");
            let sent = page.messages.send(tab, cwd.clone());
            assert_eq!(page.ready(), ready, "{case}");
            assert_eq!(
                page.press(Act::Stage, Target::File).is_some(),
                ready,
                "{case}"
            );
            if !ready {
                page.committed(&sent, done);
                assert!(!page.ready(), "old lists: {case}");
                read(&mut page);
                assert!(page.ready(), "{case}");
            }
        }
    }
}

#[test]
fn marked_lines_follow_the_same_rule() {
    let tmp = repo();
    for hold in [Hold::Free, Hold::Acting, Hold::Rereading] {
        for committing in [false, true] {
            for (side, path, act) in [
                (Side::Unstaged, "m", Act::Stage),
                (Side::Unstaged, "m", Act::Discard),
                (Side::Staged, "s", Act::Unstage),
            ] {
                let case = format!("{path} {act:?} {hold:?} {committing}");
                let mut page = open(tmp.path(), side, path);
                page.mark(0, 0, false);
                assert_eq!(page.marks().1.len(), 1, "{case}");
                page.hold = hold;
                if committing {
                    page.messages.send(1, tmp.path().to_path_buf());
                }
                let expected = hold == Hold::Free && !committing;
                assert_eq!(page.ready(), expected, "{case}");
                assert_eq!(
                    page.press(act, Target::Marked).is_some(),
                    expected,
                    "{case}"
                );
            }
        }
    }
}

#[test]
fn a_late_answer_or_another_place_does_not_make_the_buttons_live() {
    let tmp = repo();
    let mut page = open(tmp.path(), Side::Unstaged, "m");
    page.choose(choice(Side::Unstaged, "m"));
    page.go(Some((1, tmp.path().to_path_buf())));
    assert!(page.ready(), "the same file and place again");

    let (number, cwd, before, chosen) = page.start_load(Instant::now()).expect("a place");
    let late = load(&cwd, &before, chosen);
    page.choose(choice(Side::Unstaged, "u"));
    assert!(!page.loaded(number, late));
    assert!(!page.ready());
    assert!(page.press(Act::Discard, Target::File).is_none());

    read(&mut page);
    page.go(Some((2, tmp.path().to_path_buf())));
    assert!(!page.ready(), "nothing of the new tab is read");
}

#[test]
fn a_refused_press_leaves_no_trace() {
    let tmp = repo();
    let mut page = open(tmp.path(), Side::Unstaged, "m");
    page.note = Some("why".into());
    page.diff = None;
    let (request, last) = (page.request, page.last);
    for act in [Act::Stage, Act::Unstage, Act::Discard] {
        for target in [Target::File, Target::Hunk(0), Target::Marked] {
            assert!(page.press(act, target).is_none(), "{act:?} {target:?}");
        }
    }
    assert!(page.request == request && page.last == last && page.hold == Hold::Free);
    assert_eq!(page.note(), Some("why"));
}

#[test]
fn a_failed_action_and_an_undo_end_with_live_buttons() {
    let tmp = repo();
    let mut page = open(tmp.path(), Side::Unstaged, "m");
    let job = page.press(Act::Stage, Target::File).expect("offered");
    assert!(page.acted(job.number, Err("locked".into())));
    assert!(!page.ready());
    read(&mut page);
    assert!(page.ready(), "after a failure");

    let job = page.press(Act::Discard, Target::File).expect("offered");
    let kept = undo::run_keeping(&job);
    assert!(page.acted_keeping(job.number, kept));
    read(&mut page);
    let back = page.press_undo().expect("an undo");
    assert!(!page.ready(), "the undo runs");
    assert!(page.undone(&back, undo::run_undo(&back)));
    assert!(!page.ready(), "the lists are old");
    read(&mut page);
    pick(&mut page, "m");
    assert!(page.ready(), "after the undo");
}

fn pick(page: &mut Page, path: &str) {
    page.choose(choice(Side::Unstaged, path));
    read(page);
}

/// Files whose diff has no lines to show keep their whole-file buttons live.
#[test]
fn a_loaded_diff_without_lines_is_ready() {
    let tmp = repo();
    put(tmp.path(), "bin", "a\0b");
    put(tmp.path(), "empty", "");
    for path in ["bin", "empty"] {
        let mut page = open(tmp.path(), Side::Unstaged, path);
        assert!(page.ready(), "{path}");
        assert!(
            page.press(Act::Discard, Target::Hunk(0)).is_none(),
            "{path}"
        );
        assert!(page.press(Act::Stage, Target::File).is_some(), "{path}");
    }
}
