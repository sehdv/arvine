use super::*;

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn put(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).expect("write");
}

fn got(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).expect("read")
}

/// Lines 1 to 30, with the named ones changed.
fn numbered(changed: &[usize]) -> String {
    let line = |i| match changed.contains(&i) {
        true => format!("new {i}\n"),
        false => format!("{i}\n"),
    };
    (1..=30).map(line).collect()
}

/// "a" has changes in two places, "b" and "c" one each, "d" is untracked.
fn repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    git(dir, &["init", "-q"]);
    git(dir, &["config", "core.autocrlf", "false"]);
    for name in ["a", "b", "c"] {
        put(dir, name, &numbered(&[]));
    }
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "base"]);
    put(dir, "a", &numbered(&[2, 4, 20]));
    put(dir, "b", &numbered(&[5]));
    put(dir, "c", &numbered(&[6]));
    put(dir, "d", "one\ntwo\n");
    tmp
}

fn read(page: &mut Page) {
    let (number, cwd, before, choice) = page.start_load(Instant::now()).expect("a place");
    assert!(page.loaded(number, load(&cwd, &before, choice)));
}

fn open(dir: &Path) -> Page {
    let mut page = Page::default();
    page.go(Some((1, dir.to_path_buf())));
    read(&mut page);
    page
}

fn choice(side: Side, path: &str) -> Choice {
    Choice {
        side,
        path: path.into(),
    }
}

fn pick(page: &mut Page, side: Side, path: &str) {
    page.choose(choice(side, path));
    read(page);
}

fn act(page: &mut Page, act: Act, target: Target) -> Result<(), String> {
    let job = page.press(act, target).expect("offered");
    let done = run(&job);
    assert!(page.acted(job.number, done.clone()));
    read(page);
    done
}

fn lists(staged: &[&str], unstaged: &[&str]) -> Changed {
    let files = |names: &[&str]| {
        let file = |n: &&str| ChangedFile {
            path: n.to_string(),
            old_path: None,
            kind: Kind::Modified,
        };
        names.iter().map(file).collect::<Vec<_>>()
    };
    Changed {
        staged: files(staged),
        unstaged: files(unstaged),
        staged_total: staged.len(),
        unstaged_total: unstaged.len(),
    }
}

#[test]
fn the_choice_stays_or_goes_to_its_neighbour() {
    use Side::{Staged as S, Unstaged as U};
    let old = lists(&["s"], &["a", "b", "c"]);
    type Case<'a> = (
        Option<(Side, &'a str)>,
        &'a [&'a str],
        &'a [&'a str],
        Option<(Side, &'a str)>,
    );
    let cases: [Case; 10] = [
        (None, &["s"], &["a"], Some((U, "a"))),
        (None, &["s"], &[], Some((S, "s"))),
        (None, &[], &[], None),
        (Some((U, "b")), &["s"], &["a", "b", "c"], Some((U, "b"))),
        (Some((U, "b")), &["b"], &["a", "c"], Some((U, "c"))),
        (Some((U, "c")), &["c"], &["a", "b"], Some((U, "b"))),
        (Some((U, "a")), &[], &["c"], Some((U, "c"))),
        (Some((U, "a")), &["a", "s"], &[], Some((S, "a"))),
        (Some((S, "s")), &[], &["s"], Some((U, "s"))),
        (Some((U, "a")), &[], &[], None),
    ];
    for (before, staged, unstaged, want) in cases {
        let to = |c: Option<(Side, &str)>| c.map(|(side, path)| choice(side, path));
        let new = lists(staged, unstaged);
        let next = next_choice(&old, &new, to(before).as_ref());
        assert_eq!(next, to(want), "{before:?} {staged:?} {unstaged:?}");
    }
}

#[test]
fn what_each_row_offers() {
    use Act::{Discard, Stage, Unstage};
    use Kind::*;
    for kind in [Added, Deleted, Modified, Renamed, TypeChanged, Untracked] {
        for whole in [true, false] {
            assert_eq!(offered(Side::Staged, kind, whole), [Unstage]);
            let want: &[Act] = match (kind, whole) {
                (Added, _) | (Untracked, false) => &[Stage],
                _ => &[Stage, Discard],
            };
            assert_eq!(
                offered(Side::Unstaged, kind, whole),
                want,
                "{kind:?} {whole}"
            );
        }
    }
    for side in [Side::Staged, Side::Unstaged] {
        assert!(offered(side, Conflicted, true).is_empty());
    }
}

#[test]
fn marks_take_changed_lines_of_one_hunk() {
    let tmp = repo();
    let mut page = open(tmp.path());
    // Hunk 0 is "1 -2 +new2 3 -4 +new4 5 6 7": changed at 1, 2, 4 and 5.
    type Click = (usize, usize, bool);
    type Marking = (&'static [Click], usize, &'static [usize]);
    let cases: [Marking; 9] = [
        (&[(0, 1, false)], 0, &[1]),
        (&[(0, 1, false), (0, 1, false)], 0, &[]),
        (&[(0, 1, false), (0, 5, true)], 0, &[1, 2, 4, 5]),
        (&[(0, 5, false), (0, 0, true)], 0, &[1, 2, 4, 5]),
        (&[(0, 4, false), (0, 6, true)], 0, &[4, 5]),
        (&[(0, 0, false)], 0, &[]),
        (&[(0, 3, true)], 0, &[]),
        (&[(0, 1, false), (1, 3, true)], 1, &[3]),
        (&[(0, 1, false), (7, 1, false), (0, 99, false)], 0, &[1]),
    ];
    for (clicks, hunk, lines) in cases {
        pick(&mut page, Side::Unstaged, "b");
        pick(&mut page, Side::Unstaged, "a");
        for &(h, l, shift) in clicks {
            page.mark(h, l, shift);
        }
        let (got_hunk, got) = page.marks();
        let got: Vec<usize> = got.iter().copied().collect();
        assert_eq!(got, lines, "{clicks:?}");
        if !lines.is_empty() {
            assert_eq!(got_hunk, hunk, "{clicks:?}");
        }
    }
    page.mark(0, 2, false);
    read(&mut page);
    assert_eq!(page.marks().1.len(), 1, "an unchanged diff keeps the marks");
    put(tmp.path(), "a", &numbered(&[2, 4]));
    read(&mut page);
    assert!(page.marks().1.is_empty(), "a changed diff drops them");
}

#[test]
fn late_answers_are_thrown_away() {
    let (one, two) = (repo(), repo());
    let at = |id, dir: &tempfile::TempDir| Some((id, dir.path().to_path_buf()));
    type Change = Box<dyn Fn(&mut Page)>;
    type Named = (&'static str, Change);
    let changes: [Named; 4] = [
        (
            "tab",
            Box::new(move |p| p.go(Some((2, PathBuf::from("x"))))),
        ),
        ("folder", Box::new(|p| p.go(Some((1, PathBuf::from("y")))))),
        (
            "choice",
            Box::new(|p| p.choose(choice(Side::Unstaged, "c"))),
        ),
        (
            "newer load",
            Box::new(|p| drop(p.start_load(Instant::now()))),
        ),
    ];
    for (what, change) in changes {
        let mut page = Page::default();
        page.go(at(1, &one));
        let (number, cwd, before, choice) = page.start_load(Instant::now()).expect("place");
        change(&mut page);
        assert!(!page.loaded(number, load(&cwd, &before, choice)), "{what}");
        assert!(page.diff().is_none(), "{what}");
    }
    // There and back again.
    let mut page = Page::default();
    page.go(at(1, &one));
    let (number, cwd, before, chosen) = page.start_load(Instant::now()).expect("place");
    page.go(at(2, &two));
    page.go(at(1, &one));
    assert!(!page.loaded(number, load(&cwd, &before, chosen)));
}

#[test]
fn a_second_click_does_nothing_until_the_page_is_read_again() {
    let tmp = repo();
    let mut page = open(tmp.path());
    let job = page.press(Act::Stage, Target::File).expect("first click");
    let inert = |page: &mut Page| {
        assert!(page.press(Act::Stage, Target::File).is_none());
        assert!(page.press(Act::Discard, Target::Hunk(0)).is_none());
    };
    inert(&mut page);
    page.choose(choice(Side::Unstaged, "c"));
    assert_eq!(page.choice(), Some(&choice(Side::Unstaged, "a")));
    assert!(
        !page.due(true, Instant::now()),
        "nothing is read while acting"
    );
    assert!(page.acted(job.number, run(&job)));
    inert(&mut page);
    assert!(page.due(false, Instant::now()));
    read(&mut page);
    assert!(page.press(Act::Stage, Target::File).is_some());
}

#[test]
fn only_discard_asks_and_a_late_yes_is_dropped() {
    let tmp = repo();
    let dir = tmp.path();
    let mut page = open(dir);
    page.mark(0, 1, false);
    page.mark(0, 2, true);
    let cases = [
        (Target::File, "all"),
        (Target::Hunk(1), "2 changed lines"),
        (Target::Marked, "2 marked lines"),
    ];
    for (target, lost) in cases {
        let job = page.press(Act::Discard, target).expect("offered");
        let question = job.question.clone().expect("asks");
        assert!(
            question.contains(lost) && question.contains(" a"),
            "{question}"
        );
        page.cancel(job.number);
        read(&mut page);
        page.mark(0, 1, false);
        page.mark(0, 1, false);
        page.mark(0, 1, false);
        page.mark(0, 2, true);
    }
    assert_eq!(got(dir, "a"), numbered(&[2, 4, 20]));
    let job = page.press(Act::Stage, Target::File).expect("offered");
    assert_eq!(job.question, None);
    page.cancel(job.number);
    read(&mut page);
    let job = page.press(Act::Discard, Target::File).expect("offered");
    page.go(Some((2, dir.to_path_buf())));
    assert!(!page.current(job.number));
    pick(&mut page, Side::Unstaged, "d");
    let job = page.press(Act::Discard, Target::File).expect("offered");
    assert!(job.question.is_some_and(|q| q.starts_with("Delete")));
    assert!(page.press(Act::Discard, Target::Hunk(0)).is_none());
}

#[test]
fn stage_unstage_and_discard_in_a_real_repository() {
    let tmp = repo();
    let dir = tmp.path();
    let index = |path: &str| {
        let diff = arvine_mux::stage::staged(dir, path).expect("staged");
        let lines = diff.hunks.iter().flat_map(|h| &h.lines);
        let added = lines.filter(|l| l.kind == LineKind::Added);
        added.map(|l| l.text.clone()).collect::<Vec<_>>()
    };
    let mut page = open(dir);
    page.mark(0, 2, false);
    act(&mut page, Act::Stage, Target::Marked).expect("lines");
    assert_eq!(index("a"), ["new 2"]);
    act(&mut page, Act::Stage, Target::Hunk(1)).expect("hunk");
    assert_eq!(index("a"), ["new 2", "new 20"]);
    act(&mut page, Act::Stage, Target::File).expect("file");
    assert_eq!(index("a"), ["new 2", "new 4", "new 20"]);
    assert_eq!(
        page.choice(),
        Some(&choice(Side::Unstaged, "b")),
        "the neighbour"
    );

    pick(&mut page, Side::Staged, "a");
    act(&mut page, Act::Unstage, Target::Hunk(1)).expect("hunk");
    assert_eq!(index("a"), ["new 2", "new 4"]);
    act(&mut page, Act::Unstage, Target::File).expect("file");
    assert!(index("a").is_empty());

    pick(&mut page, Side::Unstaged, "a");
    page.mark(0, 1, false);
    page.mark(0, 2, true);
    act(&mut page, Act::Discard, Target::Marked).expect("lines");
    assert_eq!(got(dir, "a"), numbered(&[4, 20]));
    act(&mut page, Act::Discard, Target::Hunk(1)).expect("hunk");
    assert_eq!(got(dir, "a"), numbered(&[4]));

    // The file changes after it was shown.
    put(dir, "a", &numbered(&[4, 9]));
    assert!(act(&mut page, Act::Discard, Target::File).is_err());
    assert!(page.note().is_some());
    assert_eq!(got(dir, "a"), numbered(&[4, 9]));
    act(&mut page, Act::Discard, Target::File).expect("file");
    assert_eq!(got(dir, "a"), numbered(&[]));
    assert_eq!(page.note(), None);
    pick(&mut page, Side::Unstaged, "d");
    act(&mut page, Act::Discard, Target::File).expect("untracked");
    assert!(!dir.join("d").exists());
}

#[test]
fn when_the_page_reads_again() {
    let now = Instant::now();
    let later = |s| now + std::time::Duration::from_secs(s);
    let mut page = Page::default();
    assert!(!page.due(true, now), "no tab");
    page.go(Some((1, PathBuf::from("x"))));
    assert!(page.due(false, now));
    let (number, ..) = page.start_load(now).expect("place");
    assert!(!page.due(true, later(60)), "one load at a time");
    let failed = Loaded {
        lists: Err("no repository".into()),
        choice: None,
        diff: None,
    };
    assert!(page.loaded(number, failed));
    assert_eq!(page.error(), Some("no repository"));
    for (focus, seconds, want) in [(false, 1, false), (true, 1, true), (false, 30, true)] {
        assert_eq!(page.due(focus, later(seconds)), want, "{focus} {seconds}");
    }
    page.go(Some((1, PathBuf::from("y"))));
    assert!(page.due(false, now), "another folder");
}

#[test]
fn files_that_cannot_be_shown_say_why() {
    let tmp = repo();
    let dir = tmp.path();
    std::fs::write(dir.join("bin"), [0u8, 1, 2]).expect("write");
    put(dir, "big", &"x\n".repeat(MAX_LINES + 1));
    put(dir, "fits", &"x\n".repeat(MAX_LINES));
    put(dir, "empty", "");
    let mut page = open(dir);
    for (path, shown) in [
        ("bin", false),
        ("big", false),
        ("fits", true),
        ("empty", false),
        ("a", true),
    ] {
        pick(&mut page, Side::Unstaged, path);
        let diff = page.diff().and_then(|d| d.as_ref().ok()).expect(path);
        assert_eq!(unshown(diff).is_none(), shown, "{path}");
        if !shown {
            assert!(page.press(Act::Stage, Target::Hunk(0)).is_none(), "{path}");
        }
    }
    pick(&mut page, Side::Unstaged, "big");
    act(&mut page, Act::Stage, Target::File).expect("the whole file still moves");
}

#[test]
fn heights_give_the_diff_its_rows_and_shrink_the_lists_first() {
    // Room, rows of both lists, least diff, fixed blocks; then both lists and the diff.
    for (room, rows, diff_min, fixed, lists, diff) in [
        (0.0, [6, 6], 96.0, 0.0, [44.0, 44.0], 96.0),
        (192.0, [6, 6], 96.0, 0.0, [44.0, 44.0], 96.0),
        (193.0, [6, 6], 96.0, 0.0, [44.5, 44.5], 96.0),
        (292.0, [6, 6], 96.0, 0.0, [94.0, 94.0], 96.0),
        (392.0, [6, 6], 96.0, 0.0, [144.0, 144.0], 96.0),
        (432.0, [6, 6], 96.0, 0.0, [164.0, 164.0], 96.0),
        (1000.0, [6, 6], 96.0, 0.0, [164.0, 164.0], 664.0),
        (432.0, [500, 500], 96.0, 0.0, [164.0, 164.0], 96.0),
        (0.0, [0, 0], 96.0, 0.0, [20.0, 20.0], 96.0),
        (500.0, [0, 0], 96.0, 0.0, [20.0, 20.0], 356.0 + 96.0),
        (300.0, [1, 6], 96.0, 0.0, [44.0, 152.0], 96.0),
        (300.0, [6, 1], 96.0, 0.0, [152.0, 44.0], 96.0),
        (150.0, [0, 3], 96.0, 0.0, [20.0, 44.0], 96.0),
        (180.0, [0, 3], 96.0, 0.0, [20.0, 56.0], 96.0),
        (320.0, [3, 6], 96.0, 0.0, [92.0, 124.0], 96.0),
        (420.0, [6, 6], 96.0, 28.0, [144.0, 144.0], 96.0),
        (492.0, [6, 6], 96.0, 60.0, [164.0, 164.0], 96.0),
        (360.0, [6, 6], 24.0, 0.0, [164.0, 164.0], 24.0),
        (-50.0, [1, 1], 96.0, 0.0, [44.0, 44.0], 96.0),
        (f32::NAN, [1, 1], 96.0, 0.0, [44.0, 44.0], 96.0),
    ] {
        let got = split(room, rows, diff_min, fixed);
        assert_eq!(got, (lists, diff), "{room} {rows:?} {diff_min} {fixed}");
    }
}

#[test]
fn heights_fill_the_room_and_never_shrink_as_it_grows() {
    let counts = [0, 1, 3, 6, usize::MAX];
    let mut ran = 0;
    for rows in counts.iter().flat_map(|&a| counts.map(|b| [a, b])) {
        let least = rows.map(|n| if n == 0 { 20.0 } else { 44.0 });
        let natural = rows.map(|n| 20.0 + 24.0 * n.min(6) as f32);
        for (diff_min, fixed) in [(24.0, 0.0), (96.0, 0.0), (96.0, 28.0), (96.0, 60.0)] {
            let minimum = least[0] + least[1] + 8.0 + fixed + diff_min;
            let mut before = ([0.0f32; 2], 0.0f32);
            for room in 0..2000 {
                let room = room as f32;
                let (lists, diff) = split(room, rows, diff_min, fixed);
                let at = format!("{room} {rows:?} {diff_min} {fixed}");
                let used = lists[0] + lists[1] + diff + 8.0 + fixed;
                assert!((used - room.max(minimum)).abs() < 0.01, "{at}: {used}");
                let both = lists.iter().zip(before.0).zip(least.iter().zip(&natural));
                for ((&now, was), (&low, &high)) in both {
                    assert!(now >= low && now <= high && now >= was, "{at}");
                }
                assert_eq!(
                    lists,
                    shared_by_hand(room - 8.0 - fixed - diff_min, rows),
                    "{at}"
                );
                ran += 1;
                assert!(diff >= diff_min && diff >= before.1, "{at}");
                assert!(diff == diff_min || lists == natural, "{at}");
                before = (lists, diff);
            }
        }
    }
    assert_eq!(ran, 5 * 5 * 4 * 2000);
}

/// The same sharing done the slow way: half a pixel to the list that has got less.
fn shared_by_hand(room: f32, rows: [usize; 2]) -> [f32; 2] {
    let natural = rows.map(|n| 20.0 + 24.0 * n.min(6) as f32);
    let least = rows.map(|n| if n == 0 { 20.0 } else { 44.0 });
    let [mut a, mut b] = least;
    let mut left = room - a - b;
    while left >= 0.5 && (a < natural[0] || b < natural[1]) {
        if a < natural[0] && (b >= natural[1] || a - least[0] <= b - least[1]) {
            a += 0.5;
        } else {
            b += 0.5;
        }
        left -= 0.5;
    }
    [a, b]
}

#[test]
fn names_are_cut_in_the_middle() {
    let cases = [
        ("short", 8, "short"),
        ("exactly8", 8, "exactly8"),
        ("src/very/long/name.rs", 9, "src/…e.rs"),
        ("äöüäöüäöü", 5, "äö…öü"),
        ("abc", 1, "…"),
        ("abc", 0, ""),
    ];
    for (text, max, want) in cases {
        assert_eq!(cut_middle(text, max), want);
    }
}

#[test]
fn rows_number_both_sides() {
    let tmp = repo();
    let page = open(tmp.path());
    let diff = page.diff().and_then(|d| d.as_ref().ok()).expect("diff");
    let rows = rows(diff);
    let lines: usize = diff.hunks.iter().map(|h| h.lines.len()).sum();
    assert_eq!(rows.len(), diff.hunks.len() + lines);
    assert_eq!(rows[0].line, None);
    let numbers: Vec<_> = rows[1..4].iter().map(|r| (r.old, r.new)).collect();
    assert_eq!(
        numbers,
        [(Some(1), Some(1)), (Some(2), None), (None, Some(2))]
    );
}

#[test]
fn the_commit_field_takes_its_room_from_the_lists_first() {
    // Its height with one line, and with six lines and a failure of eight.
    let (least, most) = (52.0, 304.0);
    for (commit, marked, fixed) in [
        (0.0, false, 0.0),
        (0.0, true, 28.0),
        (least, false, 56.0),
        (least, true, 84.0),
        (most, false, 308.0),
        (most, true, 336.0),
    ] {
        assert_eq!(fixed_height(commit, marked), fixed, "{commit} {marked}");
    }
    for (room, commit, marked, lists, diff) in [
        (0.0, least, false, [44.0, 44.0], 96.0),
        (600.0, least, false, [164.0, 164.0], 208.0),
        (0.0, most, true, [44.0, 44.0], 96.0),
        (300.0, most, false, [44.0, 44.0], 96.0),
        (600.0, most, false, [94.0, 94.0], 96.0),
        (600.0, most, true, [80.0, 80.0], 96.0),
        (1000.0, most, true, [164.0, 164.0], 328.0),
    ] {
        let got = split(room, [6, 6], 96.0, fixed_height(commit, marked));
        assert_eq!(got, (lists, diff), "{room} {commit} {marked}");
    }
}
