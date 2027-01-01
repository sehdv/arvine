//! Attack tests of the staging page: the choice, the marks, what a button may do, late
//! answers and real repositories.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use arvine::gui::stage_page::{
    cut_middle, load, next_choice, offered, run, unshown, Act, Choice, Loaded, Page, Side, Target,
};
use arvine_mux::stage::LineKind;
use arvine_mux::stage_list::{Changed, ChangedFile, Kind};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.quotepath=false"])
        .args(args)
        .output()
        .expect("git");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn put(dir: &Path, name: &str, bytes: &[u8]) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("folders");
    std::fs::write(path, bytes).expect("write");
}

fn init(dir: &Path) {
    git(dir, &["init", "-q"]);
    git(dir, &["config", "core.autocrlf", "false"]);
}

fn numbered(changed: &[usize], end: &str) -> Vec<u8> {
    let line = |i| match changed.contains(&i) {
        true => format!("new {i}{end}"),
        false => format!("{i}{end}"),
    };
    (1..=30).map(line).collect::<String>().into_bytes()
}

/// Every file of a working tree with its bytes.
type Tree = BTreeMap<String, Vec<u8>>;
/// The kinds of the lines of each hunk.
type Hunks = Vec<Vec<LineKind>>;
/// A hunk and a line of it.
type At = (usize, usize);
/// The hunk and the lines that are marked.
type Marked = (usize, Vec<usize>);

const ODD: &str = "sub/ünï cödé.txt";

/// One repository with every kind of change the page lists.
fn zoo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    init(dir);
    for name in [
        "mod.txt",
        ODD,
        "gone.txt",
        "staged.txt",
        "removed.txt",
        "kept.txt",
        "moved.txt",
    ] {
        // Each moved file needs bytes of its own, or git may pair a rename with another one.
        let own: &[usize] = if name == "moved.txt" { &[11] } else { &[] };
        put(dir, name, &numbered(own, "\n"));
    }
    put(dir, "crlf.txt", &numbered(&[], "\r\n"));
    put(dir, "no nl.txt", b"a\nb\nc");
    put(dir, "bin.dat", &[0, 1, 2]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "base"]);

    put(dir, "staged.txt", &numbered(&[3], "\n"));
    put(dir, "added.txt", b"one\ntwo\n");
    git(dir, &["add", "staged.txt", "added.txt"]);
    git(dir, &["rm", "-q", "removed.txt"]);
    git(dir, &["rm", "-q", "--cached", "kept.txt"]);
    git(dir, &["mv", "moved.txt", "renamed.txt"]);

    put(dir, "mod.txt", &numbered(&[2, 4, 20], "\n"));
    put(dir, "crlf.txt", &numbered(&[2, 20], "\r\n"));
    put(dir, "no nl.txt", b"a\nb\nC");
    put(dir, ODD, &numbered(&[7], "\n"));
    put(dir, "staged.txt", &numbered(&[3, 25], "\n"));
    put(dir, "bin.dat", &[0, 9, 9]);
    put(dir, "new.txt", b"one\ntwo\n");
    put(dir, "ita.txt", b"one\ntwo\n");
    git(dir, &["add", "-N", "ita.txt"]);
    put(dir, "empty.txt", b"");
    std::fs::remove_file(dir.join("gone.txt")).expect("remove");
    tmp
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("folder");
    for entry in std::fs::read_dir(from).expect("read") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copy");
        }
    }
}

/// The bytes of every file of the working tree.
fn tree(dir: &Path) -> Tree {
    fn walk(top: &Path, dir: &Path, out: &mut Tree) {
        for entry in std::fs::read_dir(dir).expect("read") {
            let path = entry.expect("entry").path();
            if path.ends_with(".git") {
                continue;
            }
            if path.is_dir() {
                walk(top, &path, out);
            } else {
                let name = path.strip_prefix(top).expect("inside");
                let name = name.to_string_lossy().replace('\\', "/");
                out.insert(name, std::fs::read(&path).expect("file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn index(dir: &Path) -> BTreeMap<String, String> {
    let listed = git(dir, &["ls-files", "-s", "-z"]);
    let entries = listed.split('\0').filter_map(|e| e.split_once('\t'));
    entries
        .map(|(meta, name)| (name.into(), meta.into()))
        .collect()
}

fn differing<V: PartialEq>(a: &BTreeMap<String, V>, b: &BTreeMap<String, V>) -> Vec<String> {
    let mut names: Vec<String> = a.keys().chain(b.keys()).cloned().collect();
    names.sort();
    names.dedup();
    names.retain(|n| a.get(n) != b.get(n));
    names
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

/// A page on one file, read once.
fn shown(dir: &Path, side: Side, path: &str) -> Page {
    let mut page = Page::default();
    page.go(Some((1, dir.to_path_buf())));
    let (number, cwd, before, _) = page.start_load(Instant::now()).expect("a place");
    let loaded = load(&cwd, &before, Some(choice(side, path)));
    assert!(page.loaded(number, loaded));
    page
}

/// The kinds of the lines of the diff on screen.
fn kinds(page: &Page) -> Hunks {
    let Some(Ok(diff)) = page.diff() else {
        return Vec::new();
    };
    let hunks = diff.hunks.iter();
    hunks
        .map(|h| h.lines.iter().map(|l| l.kind).collect())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Press {
    File,
    Hunk(usize),
    AllMarked(usize),
    OneMarked(usize),
}

fn mark_for(page: &mut Page, press: Press) -> Target {
    let changed = |h: usize| -> Vec<usize> {
        let lines = &kinds(page)[h];
        let changed = (0..lines.len()).filter(|&i| lines[i] != LineKind::Context);
        changed.collect()
    };
    match press {
        Press::File => Target::File,
        Press::Hunk(h) => Target::Hunk(h),
        Press::AllMarked(h) => {
            let lines = changed(h);
            page.mark(h, lines[0], false);
            page.mark(h, lines[lines.len() - 1], true);
            Target::Marked
        }
        Press::OneMarked(h) => {
            let first = changed(h)[0];
            page.mark(h, first, false);
            Target::Marked
        }
    }
}

struct Case {
    side: Side,
    file: ChangedFile,
    press: Press,
    act: Act,
}

/// Presses one button in a copy of the repository and says what was wrong with the outcome.
fn try_case(template: &Path, case: &Case) -> Vec<String> {
    let Case {
        side,
        file,
        press,
        act,
    } = case;
    let (side, press, act) = (*side, *press, *act);
    let name = format!("{side:?} {} {press:?} {act:?}", file.path);
    let mut failed = Vec::new();
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    copy(template, dir);
    let mut page = shown(dir, side, &file.path);
    let target = mark_for(&mut page, press);
    let (files_before, index_before) = (tree(dir), index(dir));
    let Some(job) = page.press(act, target) else {
        return vec![format!("{name}: inert")];
    };
    assert_eq!(job.question.is_some(), act == Act::Discard, "{name}");
    let done = run(&job);
    let files = differing(&files_before, &tree(dir));
    let entries = differing(&index_before, &index(dir));
    let mut own = vec![file.path.clone()];
    own.extend(file.old_path.clone());
    let (changed, untouched) = match act {
        Act::Discard => (&files, &entries),
        _ => (&entries, &files),
    };
    if !untouched.is_empty() {
        failed.push(format!("{name}: wrong side touched {untouched:?}"));
    }
    if !changed.iter().all(|n| own.contains(n)) {
        failed.push(format!("{name}: other files {changed:?}"));
    }
    if let Err(why) = &done {
        failed.push(format!("{name}: refused: {why:?} {changed:?}"));
    } else if changed.is_empty() && press == Press::File {
        failed.push(format!("{name}: nothing happened"));
    }
    assert!(page.acted(job.number, done), "{name}");
    failed
}

#[test]
fn every_offered_button_works_and_touches_only_its_own_side() {
    let template = zoo();
    let mut page = open(template.path());
    let (_, _, lists, _) = page.start_load(Instant::now()).expect("place");
    let sides = [
        (Side::Unstaged, &lists.unstaged),
        (Side::Staged, &lists.staged),
    ];
    let mut cases = Vec::new();
    for (side, files) in sides {
        for file in files {
            let page = shown(template.path(), side, &file.path);
            let mut presses = vec![Press::File];
            for h in 0..kinds(&page).len() {
                presses.extend([Press::Hunk(h), Press::AllMarked(h), Press::OneMarked(h)]);
            }
            for press in presses {
                for &act in offered(side, file.kind, press == Press::File) {
                    cases.push(Case {
                        side,
                        file: file.clone(),
                        press,
                        act,
                    });
                }
            }
        }
    }
    assert_eq!(cases.len(), 95);
    // Every case starts git several times, so they are shared among threads.
    let failed: Vec<String> = std::thread::scope(|scope| {
        let template = template.path();
        let workers: Vec<_> = cases
            .chunks(cases.len().div_ceil(6))
            .map(|some| {
                scope.spawn(move || some.iter().flat_map(|c| try_case(template, c)).collect())
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| -> Vec<String> { w.join().expect("worker") })
            .collect()
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn the_neighbour_rule_over_every_pair_of_lists() {
    let names = ["a", "b", "c", "d"];
    let list = |mask: usize| -> Vec<ChangedFile> {
        let picked = (0..4).filter(|i| mask & (1 << i) != 0);
        let file = |i: usize| ChangedFile {
            path: names[i].into(),
            old_path: None,
            kind: Kind::Modified,
        };
        picked.map(file).collect()
    };
    let lists = |staged, unstaged| Changed {
        staged: list(staged),
        unstaged: list(unstaged),
        ..Changed::default()
    };
    let has = |mask: usize, i: usize| mask & (1 << i) != 0;
    let first = |mask: usize| (0..4).find(|&i| has(mask, i)).map(|i| names[i]);
    let mut ran = 0;
    for old_side in 0..16 {
        for new_side in 0..16 {
            for new_other in 0..16 {
                for side in [Side::Staged, Side::Unstaged] {
                    let other = match side {
                        Side::Staged => Side::Unstaged,
                        Side::Unstaged => Side::Staged,
                    };
                    let of = |mine, theirs| match side {
                        Side::Staged => lists(mine, theirs),
                        Side::Unstaged => lists(theirs, mine),
                    };
                    let (old, new) = (of(old_side, 0), of(new_side, new_other));
                    for chosen in (0..4).filter(|&i| has(old_side, i)) {
                        ran += 1;
                        let both = |i: &usize| has(old_side, *i) && has(new_side, *i);
                        let near = (chosen..4).find(both).or((0..chosen).rev().find(both));
                        let want = near
                            .map(|i| names[i])
                            .or(first(new_side))
                            .map(|p| choice(side, p))
                            .or(first(new_other).map(|p| choice(other, p)));
                        let was = choice(side, names[chosen]);
                        let got = next_choice(&old, &new, Some(&was));
                        assert_eq!(got, want, "{was:?} {old_side} {new_side} {new_other}");
                    }
                }
            }
        }
    }
    assert_eq!(ran, 32 * 16 * 16 * 2);
}

#[test]
fn every_pair_of_clicks_marks_only_changed_lines_of_one_hunk() {
    let tmp = zoo();
    let mut page = open(tmp.path());
    pick(&mut page, Side::Unstaged, "mod.txt");
    let hunks = kinds(&page);
    assert_eq!(hunks.len(), 2);
    let (_, cwd, before, chosen) = page.start_load(Instant::now()).expect("place");
    let read_once = load(&cwd, &before, chosen);
    let lists = read_once.lists.expect("lists");
    let diff = read_once.diff.expect("chosen").expect("diff");
    // Leaves the file and comes back with the same answer, without starting git again.
    let fresh = |page: &mut Page| {
        page.choose(choice(Side::Unstaged, "new.txt"));
        assert!(page.marks().1.is_empty(), "a new pick starts clean");
        page.choose(choice(Side::Unstaged, "mod.txt"));
        let (number, ..) = page.start_load(Instant::now()).expect("place");
        let again = Loaded {
            lists: Ok(lists.clone()),
            choice: Some(choice(Side::Unstaged, "mod.txt")),
            diff: Some(Ok(diff.clone())),
        };
        assert!(page.loaded(number, again));
    };
    let clicks: Vec<At> = (0..hunks.len())
        .flat_map(|h| (0..=hunks[h].len()).map(move |l| (h, l)))
        .collect();
    let changed = |h: usize, l: usize| hunks[h].get(l).is_some_and(|&k| k != LineKind::Context);
    let mut ran = 0;
    for &(h1, l1) in &clicks {
        for &(h2, l2) in &clicks {
            for shift in [false, true] {
                ran += 1;
                fresh(&mut page);
                page.mark(h1, l1, false);
                page.mark(h2, l2, shift);
                let want: Marked = if shift && h1 == h2 && changed(h1, l1) {
                    let range = l1.min(l2)..=l1.max(l2);
                    (h1, range.filter(|&l| changed(h1, l)).collect())
                } else if changed(h2, l2) {
                    let again = (h1, l1) == (h2, l2);
                    (h2, if again { vec![] } else { vec![l2] })
                } else if changed(h1, l1) {
                    (h1, vec![l1])
                } else {
                    (0, vec![])
                };
                let (hunk, lines) = page.marks();
                let got: Vec<usize> = lines.iter().copied().collect();
                let case = format!("({h1},{l1}) then ({h2},{l2}) shift {shift}");
                assert_eq!(got, want.1, "{case}");
                assert!(got.is_empty() || hunk == want.0, "{case}");
            }
        }
    }
    assert_eq!(ran, clicks.len() * clicks.len() * 2);
    assert!(ran > 500, "{ran}");
}

#[test]
fn one_press_holds_every_button_until_the_lists_are_back() {
    let tmp = zoo();
    let targets = [
        Target::File,
        Target::Hunk(0),
        Target::Hunk(1),
        Target::Marked,
    ];
    let acts = [Act::Stage, Act::Unstage, Act::Discard];
    let inert = |page: &mut Page, why: &str| {
        for target in targets {
            for act in acts {
                assert!(
                    page.press(act, target).is_none(),
                    "{why} {act:?} {target:?}"
                );
            }
        }
    };
    let mut page = open(tmp.path());
    pick(&mut page, Side::Unstaged, "mod.txt");
    page.mark(0, 1, false);
    let job = page.press(Act::Discard, Target::Marked).expect("offered");
    inert(&mut page, "while asking");
    page.refresh();
    assert!(
        !page.due(true, Instant::now()),
        "nothing is read while asking"
    );
    page.cancel(job.number + 1);
    inert(&mut page, "a stale cancel frees nothing");
    assert!(
        !page.acted(job.number - 1, Ok(())),
        "a stale end frees nothing"
    );
    assert!(page.acted(job.number, Err("no".into())));
    inert(&mut page, "before the lists are back");
    assert!(!page.acted(job.number, Ok(())), "an action ends once");
    let (number, cwd, before, chosen) = page.start_load(Instant::now()).expect("place");
    inert(&mut page, "while reading again");
    assert!(page.loaded(number, load(&cwd, &before, chosen)));
    assert_eq!(page.note(), Some("no"));
    assert!(page.press(Act::Stage, Target::File).is_some());

    // A refresh that was under way when the button was pressed is thrown away.
    let mut page = open(tmp.path());
    let (number, cwd, before, chosen) = page.start_load(Instant::now()).expect("place");
    let job = page
        .press(Act::Stage, Target::File)
        .expect("still live while refreshing");
    assert!(!page.loaded(number, load(&cwd, &before, chosen)));
    assert!(page.current(job.number));
    // A yes that comes for another folder is not acted on.
    page.go(Some((1, tmp.path().join("sub"))));
    assert!(!page.current(job.number));
    assert!(!page.acted(job.number, Ok(())));
}

#[test]
fn the_page_reads_on_a_new_place_focus_time_and_nothing_else() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut page = Page::default();
    for focus in [false, true] {
        assert!(!page.due(focus, at(0)));
        assert!(page.start_load(at(0)).is_none());
    }
    page.go(Some((1, PathBuf::from("x"))));
    let (number, ..) = page.start_load(at(0)).expect("place");
    let empty = Loaded {
        lists: Ok(Changed::default()),
        choice: None,
        diff: None,
    };
    assert!(page.loaded(number, empty));
    for (ms, focus, want) in [
        (0, false, false),
        (29_999, false, false),
        (30_000, false, true),
        (1, true, true),
    ] {
        assert_eq!(page.due(focus, at(ms)), want, "{ms} {focus}");
    }
    page.go(Some((1, PathBuf::from("x"))));
    assert!(!page.due(false, at(1)), "the same place again");
    page.go(Some((2, PathBuf::from("x"))));
    assert!(page.due(false, at(1)), "another tab on the same folder");
}

#[test]
fn a_folder_git_cannot_read_gives_one_line() {
    let plain = tempfile::tempdir().expect("tempdir");
    for dir in [plain.path().to_path_buf(), plain.path().join("not there")] {
        let mut page = open(&dir);
        let why = page.error().expect("a reason");
        assert!(!why.is_empty() && !why.contains('\n'), "{why:?}");
        assert!(page.diff().is_none());
        assert!(page.press(Act::Stage, Target::File).is_none());
    }
}

#[test]
fn a_conflict_is_listed_with_a_reason_that_hides_nothing() {
    let name = "a\u{202e}txt.cod";
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    init(dir);
    let commit = |text: &str, message: &str| {
        put(dir, name, text.as_bytes());
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", message]);
    };
    commit("base\n", "base");
    git(dir, &["checkout", "-qb", "other"]);
    commit("theirs\n", "theirs");
    git(dir, &["checkout", "-q", "-"]);
    commit("ours\n", "ours");
    let merge = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "merge",
            "other",
        ])
        .output()
        .expect("git");
    assert!(!merge.status.success(), "a conflict");

    let mut page = open(dir);
    assert_eq!(page.choice(), Some(&choice(Side::Unstaged, name)));
    let why = match page.diff() {
        Some(Err(why)) => why.clone(),
        other => panic!("{other:?}"),
    };
    assert!(why.contains("conflict"), "{why:?}");
    assert!(!why.contains('\u{202e}'), "{why:?}");
    for act in [Act::Stage, Act::Unstage, Act::Discard] {
        assert!(page.press(act, Target::File).is_none(), "{act:?}");
    }
}

#[test]
fn a_hidden_character_in_a_name_is_shown_in_the_question() {
    let name = "a\u{202e}txt.cod";
    let tmp = tempfile::tempdir().expect("tempdir");
    init(tmp.path());
    put(tmp.path(), name, b"x\n");
    let mut page = open(tmp.path());
    let job = page.press(Act::Discard, Target::File).expect("offered");
    let question = job.question.expect("asks");
    assert!(!question.contains('\u{202e}'), "{question:?}");
    assert!(question.contains("txt.cod"), "{question:?}");
    assert_eq!(job.path, name, "git gets the real name");
}

#[test]
fn a_new_repository_a_subfolder_and_converted_line_endings() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    init(dir);
    git(dir, &["config", "core.autocrlf", "true"]);
    put(dir, "top.txt", b"one\r\ntwo\r\n");
    put(dir, "sub/in.txt", b"in\r\n");
    // No commit yet, and the tab sits in a subfolder.
    let mut page = open(&dir.join("sub"));
    assert_eq!(page.error(), None);
    let act = |page: &mut Page, act, target| {
        let job = page.press(act, target).expect("offered");
        let done = run(&job);
        assert_eq!(done, Ok(()), "{act:?} {target:?}");
        assert!(page.acted(job.number, done));
        read(page);
    };
    pick(&mut page, Side::Unstaged, "top.txt");
    page.mark(0, 0, false);
    act(&mut page, Act::Stage, Target::Marked);
    assert_eq!(git(dir, &["show", ":top.txt"]), "one\n");
    pick(&mut page, Side::Staged, "top.txt");
    act(&mut page, Act::Unstage, Target::Hunk(0));
    assert!(index(dir).is_empty());
    pick(&mut page, Side::Unstaged, "top.txt");
    act(&mut page, Act::Stage, Target::File);
    git(dir, &["commit", "-qm", "top"]);
    put(dir, "top.txt", b"one\r\nTWO\r\n");
    read(&mut page);
    pick(&mut page, Side::Unstaged, "top.txt");
    act(&mut page, Act::Discard, Target::Hunk(0));
    assert_eq!(
        std::fs::read(dir.join("top.txt")).expect("top"),
        b"one\r\ntwo\r\n"
    );
    assert!(dir.join("sub/in.txt").exists());
}

#[test]
fn long_diffs_and_files_without_lines() {
    let tmp = zoo();
    put(tmp.path(), "long.txt", "x\n".repeat(20_001).as_bytes());
    let mut page = open(tmp.path());
    let cases = [
        (Side::Unstaged, "long.txt", Some("20001")),
        (Side::Unstaged, "bin.dat", Some("Binary")),
        (Side::Unstaged, "empty.txt", Some("")),
        (Side::Staged, "renamed.txt", Some("moved.txt")),
        (Side::Unstaged, "mod.txt", None),
        (Side::Unstaged, "no nl.txt", None),
    ];
    for (side, path, want) in cases {
        pick(&mut page, side, path);
        let diff = page.diff().and_then(|d| d.as_ref().ok()).expect(path);
        let why = unshown(diff);
        match want {
            Some(part) => assert!(why.expect(path).contains(part), "{path}"),
            None => assert_eq!(why, None, "{path}"),
        }
    }
}

#[test]
fn a_cut_name_keeps_both_ends() {
    let letters: Vec<char> = "abcdefgh/ijäöü漢字 .rs".chars().cycle().take(60).collect();
    let mut ran = 0;
    for length in 0..letters.len() {
        let name: String = letters[..length].iter().collect();
        for max in 0..=64 {
            ran += 1;
            let cut = cut_middle(&name, max);
            let shown: Vec<char> = cut.chars().collect();
            assert_eq!(shown.len(), length.min(max), "{name} {max}");
            if length <= max {
                assert_eq!(cut, name);
            } else if max > 0 {
                let dots = shown.iter().position(|&c| c == '…').expect("marked");
                assert!(name.starts_with(&shown[..dots].iter().collect::<String>()));
                assert!(name.ends_with(&shown[dots + 1..].iter().collect::<String>()));
                assert!((shown.len() - dots - 1).abs_diff(dots) <= 1, "{name} {max}");
            }
        }
    }
    assert_eq!(ran, 60 * 65);
}
