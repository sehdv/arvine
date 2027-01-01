//! The search of the commits section, driven without a window.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use arvine::gui::commits::search::{key_use, KeyUse, SearchJob, MAX_TEXT};
use arvine::gui::commits::{Commits, Job, Line, Loaded};
use arvine::shortcuts::is_leader;
use arvine::terminal_input::{map_keystroke, AppShortcut, InputAction};
use arvine_mux::git::FileDiffStat;
use arvine_mux::history::{Commit, CommitChanges};

type Found = Result<Vec<Commit>, String>;

fn id(n: usize) -> String {
    format!("{n:040x}")
}

fn commit(n: usize) -> Commit {
    Commit {
        id: id(n),
        short_id: format!("s{n}"),
        author: "ann".into(),
        time: 1_700_000_000,
        subject: format!("subject {n}"),
        merge: false,
    }
}

fn commits(ns: &[usize]) -> Vec<Commit> {
    ns.iter().map(|n| commit(*n)).collect()
}

fn found(ns: &[usize]) -> Found {
    Ok(commits(ns))
}

fn subjects(ns: &[usize]) -> Vec<String> {
    commits(ns).into_iter().map(|c| c.subject).collect()
}

struct Tab {
    ws: u64,
    dir: PathBuf,
    at: Instant,
    visible: bool,
}

impl Tab {
    fn new(ws: u64, dir: &str) -> Self {
        Self {
            ws,
            dir: dir.into(),
            at: Instant::now(),
            visible: true,
        }
    }

    fn sync(&self, c: &mut Commits) -> Vec<Job> {
        c.sync(
            Some((self.ws, self.dir.as_path())),
            Some((self.ws, self.at)),
            self.visible,
        )
    }

    fn refresh(&mut self) {
        self.at += Duration::from_secs(30);
    }

    /// The search job a render would start.
    fn search(&self, c: &mut Commits) -> Option<SearchJob> {
        drop(self.sync(c));
        c.search_job(self.visible)
    }
}

/// Ten newest commits, numbers 0 to 9, with the field clicked.
fn ready() -> (Commits, Tab) {
    let tab = Tab::new(1, "a");
    let mut c = Commits::default();
    list(&mut c, &tab, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    c.search.focus();
    (c, tab)
}

fn list(c: &mut Commits, tab: &Tab, ns: &[usize]) {
    let jobs = tab.sync(c);
    let job = jobs.iter().find(|j| matches!(j, Job::List { .. }));
    c.finish(job.expect("list job"), Loaded::List(found(ns)));
}

fn key(c: &mut Commits, key: &str, key_char: Option<&str>) -> Option<u64> {
    c.type_search(key, key_char, false)
}

/// Types `text` and returns the number of the last pause to wait for.
fn typed(c: &mut Commits, text: &str) -> Option<u64> {
    let mut last = None;
    for ch in text.chars() {
        let ch = ch.to_string();
        last = key(c, &ch, Some(&ch)).or(last);
    }
    last
}

/// Types `text`, lets the pause pass and returns the job.
fn asked(c: &mut Commits, tab: &Tab, text: &str) -> SearchJob {
    let pause = typed(c, text).expect("a pause");
    assert!(c.search.pause_over(pause));
    tab.search(c).expect("a search")
}

fn shown(c: &Commits, expanded: bool) -> Vec<String> {
    c.lines(expanded)
        .into_iter()
        .filter_map(|l| match l {
            Line::Commit(row) => Some(row.subject),
            _ => None,
        })
        .collect()
}

fn notes(c: &Commits) -> Vec<String> {
    c.lines(false)
        .into_iter()
        .filter_map(|l| match l {
            Line::Note { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn is_open(c: &Commits, n: usize) -> bool {
    c.lines(true)
        .into_iter()
        .any(|l| matches!(l, Line::Commit(row) if row.open && row.id == id(n)))
}

fn files(c: &Commits) -> usize {
    let lines = c.lines(false).into_iter();
    lines.filter(|l| matches!(l, Line::File(_))).count()
}

/// Opens commit `n` and loads one file, "f".
fn open(c: &mut Commits, tab: &Tab, n: usize) {
    c.toggle(&id(n));
    let jobs = tab.sync(c);
    let job = jobs.iter().find(|j| matches!(j, Job::Changes { .. }));
    let changes = CommitChanges {
        message: String::new(),
        files: vec![FileDiffStat {
            path: "f".into(),
            insertions: 1,
            deletions: 0,
        }],
        diff: Ok(String::new()),
    };
    c.finish(job.expect("changes job"), Loaded::Changes(Ok(changes)));
}

#[test]
fn a_search_starts_only_after_the_last_pause_or_enter_and_one_at_a_time() {
    let (mut c, tab) = ready();
    assert!(tab.search(&mut c).is_none(), "nothing typed");
    let first = typed(&mut c, "a").expect("a pause");
    assert!(tab.search(&mut c).is_none(), "no pause yet");
    let second = typed(&mut c, "b").expect("a pause");
    assert!(!c.search.pause_over(first), "an old pause");
    assert!(tab.search(&mut c).is_none());
    assert!(c.search.pause_over(second));
    let job = tab.search(&mut c).expect("a search");
    assert!(c.search.searching());
    assert!(tab.search(&mut c).is_none(), "asked already");

    // Edits during the run wait for it, also with Enter pressed twice.
    typed(&mut c, "c");
    key(&mut c, "enter", None);
    key(&mut c, "enter", None);
    assert!(tab.search(&mut c).is_none(), "one at a time");
    c.finish_search(&job, found(&[20]));
    let next = tab.search(&mut c).expect("the newer text");
    c.finish_search(&next, found(&[21]));
    assert!(tab.search(&mut c).is_none());
    assert!(!c.search.searching());
    key(&mut c, "enter", None);
    assert!(tab.search(&mut c).is_none(), "Enter on an answered text");

    // Enter does not wait.
    let (mut c, tab) = ready();
    typed(&mut c, "x");
    key(&mut c, "enter", None);
    assert!(tab.search(&mut c).is_some());
}

#[test]
fn spaces_alone_are_no_text_and_spaces_around_it_change_nothing() {
    let (mut c, tab) = ready();
    assert_eq!(typed(&mut c, "  "), None);
    key(&mut c, "space", None);
    key(&mut c, "enter", None);
    assert!(tab.search(&mut c).is_none());
    assert_eq!(c.search.text(), "   ");

    let job = asked(&mut c, &tab, "ab");
    c.finish_search(&job, found(&[20]));
    assert_eq!(typed(&mut c, " "), None);
    assert!(tab.search(&mut c).is_none());
    // A letter typed and taken back before the pause asks nothing either.
    typed(&mut c, "x");
    let pause = key(&mut c, "backspace", None).expect("a pause");
    assert!(c.search.pause_over(pause));
    assert!(tab.search(&mut c).is_none());
}

#[test]
fn hits_replace_the_newest_commits_all_of_them_without_show_all() {
    let many: Vec<usize> = (100..150).collect();
    let cases: [(Found, Vec<String>, usize, bool); 4] = [
        (found(&many), subjects(&many), 50, false),
        (found(&[70]), subjects(&[70]), 1, false),
        (found(&[]), Vec::new(), 0, true),
        (Err("fatal: boom".into()), Vec::new(), 0, true),
    ];
    for (answer, rows, count, noted) in cases {
        let (mut c, tab) = ready();
        assert!(!c.shows_hits());
        let job = asked(&mut c, &tab, "x");
        // The newest stay while the first search runs.
        assert_eq!((shown(&c, false).len(), c.count()), (5, 10));
        assert!(!c.shows_hits());
        let failed = answer.is_err();
        c.finish_search(&job, answer);
        assert!(c.shows_hits());
        assert_eq!(shown(&c, false), rows);
        assert_eq!(shown(&c, true), rows);
        assert_eq!(c.count(), count);
        assert_eq!(notes(&c).len(), usize::from(noted));
        if failed {
            assert_eq!(notes(&c), ["fatal: boom"]);
        } else if noted {
            assert_ne!(notes(&c), ["No commits yet"]);
        }
        // Emptied: the newest again, at once.
        key(&mut c, "escape", None);
        assert!(!c.shows_hits());
        assert_eq!((shown(&c, false).len(), c.count()), (5, 10));
    }
}

#[test]
fn an_open_commit_stays_while_the_rows_in_use_have_it() {
    let (mut c, mut tab) = ready();
    // Open in the newest and among the hits: stays. It shows its file, collapsed too.
    open(&mut c, &tab, 7);
    let job = asked(&mut c, &tab, "x");
    c.finish_search(&job, found(&[20, 21, 22, 23, 24, 25, 7]));
    assert!(is_open(&c, 7));
    assert_eq!(files(&c), 1, "a hit past the preview, collapsed");
    // Hits without it close it.
    key(&mut c, "backspace", None);
    let job = asked(&mut c, &tab, "y");
    assert!(is_open(&c, 7), "the last rows stay while it runs");
    c.finish_search(&job, found(&[20]));
    assert!(!is_open(&c, 7));
    assert_eq!(files(&c), 0);

    // A hit older than the newest ones opens, and a refresh of the newest keeps it.
    open(&mut c, &tab, 20);
    tab.refresh();
    list(&mut c, &tab, &[30, 31]);
    assert!(is_open(&c, 20));
    assert_eq!(files(&c), 1);
    // Back to the newest, which do not have it.
    key(&mut c, "escape", None);
    assert!(!is_open(&c, 20));
    assert_eq!(shown(&c, false), subjects(&[30, 31]));

    // Emptied with Backspace, and one the newest have stays open.
    let job = asked(&mut c, &tab, "z");
    c.finish_search(&job, found(&[31]));
    open(&mut c, &tab, 31);
    key(&mut c, "backspace", None);
    assert!(is_open(&c, 31));
}

#[test]
fn a_git_refresh_repeats_the_search_and_keeps_the_text_and_the_rows() {
    let (mut c, mut tab) = ready();
    let job = asked(&mut c, &tab, "x");
    c.finish_search(&job, found(&[20]));
    tab.refresh();
    let again = tab.search(&mut c).expect("repeated");
    assert_eq!(c.search.text(), "x");
    assert_eq!(shown(&c, false), subjects(&[20]));
    assert!(c.search.searching());
    // Another refresh during the run: this answer counts, then once more.
    tab.refresh();
    assert!(tab.search(&mut c).is_none());
    c.finish_search(&again, found(&[21, 20]));
    assert_eq!(shown(&c, false), subjects(&[21, 20]));
    let third = tab.search(&mut c).expect("repeated again");
    c.finish_search(&third, Err("fatal: boom".into()));
    assert!(tab.search(&mut c).is_none());
    // An error is tried again with the next refresh.
    tab.refresh();
    assert!(tab.search(&mut c).is_some());
}

#[test]
fn an_answer_for_an_older_text_is_dropped_in_every_order() {
    for list_first in [false, true] {
        let (mut c, mut tab) = ready();
        let job = asked(&mut c, &tab, "a");
        c.finish_search(&job, found(&[20]));
        let old = asked(&mut c, &tab, "b");
        tab.refresh();
        let jobs = tab.sync(&mut c);
        let pause = typed(&mut c, "c").expect("a pause");
        if list_first {
            c.finish(&jobs[0], Loaded::List(found(&[30])));
        }
        c.finish_search(&old, found(&[99]));
        if !list_first {
            c.finish(&jobs[0], Loaded::List(found(&[30])));
        }
        assert_eq!(shown(&c, true), subjects(&[20]), "{list_first}");
        assert!(tab.search(&mut c).is_none(), "its pause is not over");
        assert!(c.search.pause_over(pause));
        assert!(tab.search(&mut c).is_some());
    }

    // Back to the dropped text, it is asked again.
    let (mut c, tab) = ready();
    let old = asked(&mut c, &tab, "a");
    typed(&mut c, "b");
    c.finish_search(&old, found(&[99]));
    let pause = key(&mut c, "backspace", None).expect("a pause");
    assert!(c.search.pause_over(pause));
    assert!(tab.search(&mut c).is_some());
    assert!(!c.shows_hits());

    // Back to it before the answer arrives: the answer counts.
    let (mut c, tab) = ready();
    let job = asked(&mut c, &tab, "a");
    typed(&mut c, "b");
    key(&mut c, "backspace", None);
    c.finish_search(&job, found(&[42]));
    assert_eq!(shown(&c, false), subjects(&[42]));

    // Emptied: nothing late comes back.
    let (mut c, tab) = ready();
    let job = asked(&mut c, &tab, "a");
    key(&mut c, "escape", None);
    c.finish_search(&job, found(&[99]));
    assert!(!c.shows_hits());
    assert!(tab.search(&mut c).is_none());
}

#[test]
fn another_tab_or_folder_empties_the_search_and_drops_its_answer() {
    for (ws, dir) in [(2, "a"), (1, "b")] {
        let (mut c, tab) = ready();
        let done = asked(&mut c, &tab, "a");
        c.finish_search(&done, found(&[20]));
        let old = asked(&mut c, &tab, "b");
        let stale_pause = typed(&mut c, "c").expect("a pause");

        let other = Tab::new(ws, dir);
        list(&mut c, &other, &[50]);
        assert_eq!(c.search.text(), "");
        assert!(!c.search.focused() && !c.search.searching() && !c.shows_hits());

        c.search.focus();
        let pause = typed(&mut c, "n").expect("a pause");
        assert!(!c.search.pause_over(stale_pause));
        assert!(c.search.pause_over(pause));
        assert!(other.search(&mut c).is_none(), "the old one still runs");
        c.finish_search(&old, found(&[99]));
        assert_eq!(shown(&c, false), subjects(&[50]));
        assert!(other.search(&mut c).is_some());
    }
}

#[test]
fn hiding_the_page_releases_the_keys_and_keeps_the_text() {
    let (mut c, mut tab) = ready();
    typed(&mut c, "a");
    tab.visible = false;
    drop(tab.sync(&mut c));
    assert!(!c.search.focused());
    assert_eq!(c.search.text(), "a");
    assert!(c.search_job(false).is_none());
}

/// The hover-opened panel must not close under a field that takes what is typed:
/// the rest would go to the shell.
#[test]
fn the_panel_stays_while_a_field_in_it_or_a_reason_takes_the_keys() {
    let (mut c, mut tab) = ready();
    let stays = |c: &Commits| [false, true].map(|reason| c.keeps_panel(reason));
    let (held, free) = ([true, true], [false, true]);
    assert_eq!(stays(&Commits::default()), free);
    assert_eq!(stays(&c), held, "clicked");
    typed(&mut c, "ab");
    key(&mut c, "escape", None);
    assert_eq!(stays(&c), held, "emptied, still typing");
    key(&mut c, "escape", None);
    assert_eq!(stays(&c), free, "released by Escape");
    c.search.focus();
    typed(&mut c, "ab");
    assert!(c.search.release(), "a click elsewhere");
    assert_eq!(stays(&c), free, "the text left does not hold it");
    c.search.focus();
    tab.visible = false;
    drop(tab.sync(&mut c));
    assert_eq!(stays(&c), free, "another page");
    c.search.focus();
    drop(Tab::new(2, "b").sync(&mut c));
    assert_eq!(stays(&c), free, "another tab");
}

#[test]
fn escape_empties_then_releases_and_a_held_escape_does_not_release() {
    let (mut c, _tab) = ready();
    typed(&mut c, "ab");
    key(&mut c, "escape", None);
    assert_eq!((c.search.text(), c.search.focused()), ("", true));
    c.type_search("escape", None, true);
    assert!(c.search.focused(), "a repeat");
    key(&mut c, "escape", None);
    assert!(!c.search.focused());
    assert!(!c.search.release(), "released already");
}

#[test]
fn typed_and_pasted_text_is_one_clean_line_of_limited_length() {
    let long = "é".repeat(MAX_TEXT + 50);
    let full = "é".repeat(MAX_TEXT);
    for (paste, kept) in [
        ("fix", "fix"),
        ("first\nsecond", "first"),
        ("first\r\nsecond", "first"),
        ("\nsecond", ""),
        ("a\tb\0c\u{1b}[31m", "abc[31m"),
        ("a\u{202e}b\u{2066}c\u{200f}d\u{61c}e\u{2028}f", "abcdef"),
        ("$(rm -rf /) --all \\E .*", "$(rm -rf /) --all \\E .*"),
        (long.as_str(), full.as_str()),
    ] {
        let (mut c, _tab) = ready();
        let pause = c.paste_search(paste);
        assert_eq!(c.search.text(), kept, "{paste:?}");
        assert_eq!(pause.is_some(), !kept.is_empty(), "{paste:?}");
    }

    let (mut c, _tab) = ready();
    key(&mut c, "a", Some("a\u{202e}\nb"));
    assert_eq!(c.search.text(), "ab");
    typed(&mut c, &long);
    assert_eq!(c.search.text().chars().count(), MAX_TEXT);
    assert_eq!(c.paste_search("more"), None);
    assert_eq!(c.search.text().chars().count(), MAX_TEXT);
}

#[test]
fn shortcuts_pass_and_everything_else_stays_with_the_field() {
    use KeyUse::{Pass, Paste, Swallow, Type};
    // Key, its character, then control, shift, alt and the platform key.
    let none = [false; 4];
    let ctrl = [true, false, false, false];
    let shift = [false, true, false, false];
    let alt = [false, false, true, false];
    let cmd = [false, false, false, true];
    let both = [true, true, false, false];
    for (key, key_char, [control, shifted, alted, platform], want) in [
        ("a", Some("a"), none, Type),
        ("a", Some("A"), shift, Type),
        ("é", Some("é"), none, Type),
        ("space", Some(" "), none, Type),
        ("space", None, none, Type),
        ("enter", None, none, Type),
        ("enter", None, shift, Type),
        ("escape", None, none, Type),
        ("backspace", None, none, Type),
        ("space", None, ctrl, Pass),
        ("n", None, both, Pass),
        ("p", None, both, Pass),
        ("c", None, both, Pass),
        ("tab", None, ctrl, Pass),
        ("tab", None, both, Pass),
        ("pageup", None, shift, Pass),
        ("y", None, both, Paste),
        ("insert", None, shift, Paste),
        ("c", None, ctrl, Swallow),
        ("v", None, ctrl, Swallow),
        ("enter", None, ctrl, Swallow),
        ("backspace", None, ctrl, Swallow),
        ("a", Some("a"), alt, Swallow),
        ("v", Some("v"), cmd, Swallow),
        ("enter", None, cmd, Swallow),
        ("tab", Some("\t"), none, Swallow),
        ("up", None, none, Swallow),
        ("left", None, none, Swallow),
        ("delete", None, none, Swallow),
        ("f5", None, none, Swallow),
    ] {
        let got = key_use(key, key_char, control, shifted, alted, platform);
        assert_eq!(got, want, "{key} {control} {shifted} {alted} {platform}");
    }
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "user.name=Zoe", "-c", "user.email=zoe@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

#[test]
fn a_real_history_is_searched_through_the_job() {
    let dir = tempfile::tempdir().expect("tempdir");
    git(dir.path(), &["init", "-q"]);
    for message in ["add the parser", "fix the lexer", "Parser speed"] {
        git(
            dir.path(),
            &["commit", "-q", "--allow-empty", "-m", message],
        );
    }
    let tab = Tab::new(1, dir.path().to_str().expect("utf-8 path"));
    let mut c = Commits::default();
    for job in tab.sync(&mut c) {
        let loaded = job.run();
        c.finish(&job, loaded);
    }
    c.search.focus();
    let job = asked(&mut c, &tab, "parser");
    c.finish_search(&job, job.run());
    assert_eq!(shown(&c, false), ["Parser speed", "add the parser"]);
}

/// What the pane would get says what is typing: a glyph with no modifier, or with
/// Control and Alt, which is how AltGr arrives. Every mix of keys and modifiers.
#[test]
fn every_key_and_modifier_mix_keeps_typing_in_the_field_and_shortcuts_working() {
    let keys: [(&str, Option<&str>); 22] = [
        ("a", Some("a")),
        ("a", None),
        ("q", Some("@")),
        ("e", Some("€")),
        ("7", Some("{")),
        ("ß", Some("\\")),
        ("é", Some("é")),
        ("space", Some(" ")),
        ("space", None),
        ("enter", None),
        ("enter", Some("\n")),
        ("escape", None),
        ("backspace", None),
        ("tab", Some("\t")),
        ("up", None),
        ("delete", None),
        ("f5", None),
        ("insert", None),
        ("y", None),
        ("n", None),
        ("pageup", None),
        ("v", Some("v")),
    ];
    let mut run = 0;
    for (key, key_char) in keys {
        for bits in 0..16u8 {
            let [control, shift, alt, platform] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
            let got = key_use(key, key_char, control, shift, alt, platform);
            let pane = map_keystroke(key, key_char, control, shift, alt);
            let glyph = key_char.filter(|c| c.chars().all(|c| !c.is_control()));
            let named = matches!(key, "space" | "enter" | "backspace" | "escape");
            let want = match pane {
                InputAction::Shortcut(AppShortcut::PasteClipboard) => KeyUse::Paste,
                InputAction::Shortcut(_) => KeyUse::Pass,
                _ if is_leader(key, control, shift, alt) => KeyUse::Pass,
                _ if platform || control != alt => KeyUse::Swallow,
                _ if !control && named => KeyUse::Type,
                _ if glyph.is_some() => KeyUse::Type,
                _ => KeyUse::Swallow,
            };
            assert_eq!(got, want, "{key} {key_char:?} modifiers {bits:04b}");
            run += 1;
        }
    }
    assert_eq!(run, 22 * 16);
}

#[test]
fn a_held_escape_neither_empties_nor_releases() {
    // The repeats of the Escape that closed the palette or cancelled the leader.
    for text in ["", "a", "two words", "   "] {
        let (mut c, _tab) = ready();
        c.paste_search(text);
        assert_eq!(c.type_search("escape", None, true), None);
        assert_eq!((c.search.text(), c.search.focused()), (text, true));
    }
}

/// Unicode's Bidi_Control, the line and paragraph separators and the controls.
fn hidden(c: char) -> bool {
    let bidi = [
        0x61c, 0x200e, 0x200f, 0x202a, 0x202b, 0x202c, 0x202d, 0x202e, 0x2066, 0x2067, 0x2068,
        0x2069,
    ];
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') || bidi.contains(&u32::from(c))
}

#[test]
fn every_character_pasted_or_typed_is_kept_or_removed_by_its_kind() {
    let chars = (0..=0x3100).chain(0xfe00..=0xffff).chain(0x1f300..=0x1f3ff);
    let mut run = 0;
    for c in chars.filter_map(char::from_u32) {
        let text = format!("a{c}b");
        let kept = match c {
            '\n' | '\r' => "a".to_string(),
            c if hidden(c) => "ab".to_string(),
            _ => text.clone(),
        };
        let (mut pasted, _tab) = ready();
        pasted.paste_search(&text);
        assert_eq!(pasted.search.text(), kept, "pasted U+{:04X}", u32::from(c));
        let (mut typed, _tab) = ready();
        key(&mut typed, "a", Some(&text));
        let kept = if hidden(c) { "ab" } else { text.as_str() };
        assert_eq!(typed.search.text(), kept, "typed U+{:04X}", u32::from(c));
        run += 1;
    }
    assert!(run > 13_000, "{run}");
}

#[test]
fn the_text_never_passes_its_limit_however_it_arrives() {
    let mut run = 0;
    for unit in ["a", "é", "日", "🎉", "e\u{301}", " "] {
        for length in [0, 1, 199, 200, 201, 499, 500, 501, 5000] {
            let long: String = unit.chars().cycle().take(length).collect();
            let want: String = long.chars().take(MAX_TEXT).collect();
            let (mut c, _tab) = ready();
            c.paste_search(&long);
            assert_eq!(c.search.text(), want, "{unit:?} {length}");
            c.paste_search(&long);
            key(&mut c, "a", Some(&long));
            assert!(c.search.text().chars().count() <= MAX_TEXT);
            run += 1;
        }
    }
    assert_eq!(run, 54);
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).expect("fits") % n
    }
}

/// A search as it was asked: where, for what, and after how many refreshes.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Asked {
    dir: PathBuf,
    text: String,
    refresh: usize,
}

impl Asked {
    /// Commits that name the search. Commit 1 is among every answer of the newest too.
    fn answer(&self) -> Found {
        let subject = format!("{}|{}|{}", self.dir.display(), self.text, self.refresh);
        let mut hit = commit(100 + self.text.len());
        hit.subject.clone_from(&subject);
        let mut shared = commit(1);
        shared.subject = subject;
        Ok(vec![hit, shared])
    }
}

#[test]
fn random_typing_answers_refreshes_and_tabs_never_show_a_wrong_answer_or_get_stuck() {
    let (mut searches, mut taken, mut dropped) = (0, 0, 0);
    for seed in 0..600 {
        let mut random = Random(seed);
        let mut c = Commits::default();
        let mut tabs = [Tab::new(1, "a"), Tab::new(2, "b"), Tab::new(1, "c")];
        let mut now = 0;
        let mut refresh = 0;
        let mut newest: Vec<Job> = Vec::new();
        let mut running: Option<(SearchJob, Asked)> = None;
        let mut pauses: Vec<u64> = Vec::new();
        let mut ready_to_ask = false;
        let mut left_tab = false;
        for step in 0..300 {
            let context = format!("seed {seed} step {step}");
            let before = shown(&c, true);
            match random.below(14) {
                0 | 1 => {
                    let ch = ["a", "b", " "][random.below(3)];
                    c.search.focus();
                    if let Some(n) = key(&mut c, ch, Some(ch)) {
                        pauses.push(n);
                        ready_to_ask = false;
                    }
                }
                2 => {
                    if let Some(n) = key(&mut c, "backspace", None) {
                        pauses.push(n);
                        ready_to_ask = false;
                    }
                }
                3 => {
                    key(&mut c, "escape", None);
                }
                4 => {
                    if let Some(n) = c.paste_search("ab\nc") {
                        pauses.push(n);
                        ready_to_ask = false;
                    }
                }
                5 => {
                    key(&mut c, "enter", None);
                    ready_to_ask = true;
                }
                6 if !pauses.is_empty() => {
                    let n = pauses[random.below(pauses.len())];
                    ready_to_ask |= c.search.pause_over(n);
                }
                7 => {
                    refresh += 1;
                    tabs[now].refresh();
                }
                8 if random.below(4) == 0 => {
                    let next = random.below(3);
                    if next != now {
                        ready_to_ask = false;
                        left_tab = true;
                    }
                    now = next;
                }
                9 => tabs[now].visible = random.below(3) != 0,
                10 if !newest.is_empty() => {
                    let job = newest.remove(random.below(newest.len()));
                    let loaded = match &job {
                        Job::List { cwd, .. } => {
                            let mut list = commits(&[1, 2, 3]);
                            for commit in &mut list {
                                commit.subject = format!("new {}", cwd.display());
                            }
                            Loaded::List(Ok(list))
                        }
                        Job::Changes { .. } => Loaded::Changes(Err("x".into())),
                    };
                    c.finish(&job, loaded);
                }
                11 => {
                    if let Some((job, asked)) = running.take() {
                        let current = !left_tab && c.search.text().trim() == asked.text;
                        c.finish_search(&job, asked.answer());
                        if current {
                            let subjects = asked.answer().map(|hits| hits.len());
                            assert_eq!(shown(&c, true).len(), subjects.unwrap_or(0), "{context}");
                            taken += 1;
                        } else {
                            assert_eq!(shown(&c, true), before, "{context}: a late answer");
                            dropped += 1;
                        }
                    }
                }
                12 => c.toggle(&id(random.below(4))),
                _ => {}
            }
            newest.extend(tabs[now].sync(&mut c));
            if let Some(job) = c.search_job(tabs[now].visible) {
                assert!(running.is_none(), "{context}: two searches");
                assert!(ready_to_ask, "{context}: before the pause");
                let asked = Asked {
                    dir: tabs[now].dir.clone(),
                    text: c.search.text().trim().to_string(),
                    refresh,
                };
                assert!(!asked.text.is_empty(), "{context}: nothing to search");
                searches += 1;
                running = Some((job, asked));
                left_tab = false;
            }
            let dir = tabs[now].dir.display().to_string();
            let rows = shown(&c, true);
            if c.shows_hits() {
                assert!(!c.search.text().trim().is_empty(), "{context}");
                let of_dir = format!("{dir}|");
                assert!(rows.iter().all(|r| r.starts_with(&of_dir)), "{context}");
            } else {
                let of_dir = format!("new {dir}");
                assert!(rows.iter().all(|r| *r == of_dir), "{context}: {rows:?}");
                assert_eq!(c.count(), rows.len(), "{context}: {before:?}");
            }
        }
        // Everything settles on what the text, the tab and the last refresh ask for.
        tabs[now].visible = true;
        for n in pauses.drain(..) {
            c.search.pause_over(n);
        }
        let mut last = None;
        for _ in 0..20 {
            newest.extend(tabs[now].sync(&mut c));
            for job in newest.drain(..) {
                let loaded = match &job {
                    Job::List { .. } => Loaded::List(Ok(commits(&[1]))),
                    Job::Changes { .. } => Loaded::Changes(Err("x".into())),
                };
                c.finish(&job, loaded);
            }
            if let Some((job, asked)) = running.take() {
                c.finish_search(&job, asked.answer());
                last = Some(asked);
            }
            if let Some(job) = c.search_job(true) {
                let text = c.search.text().trim().to_string();
                let dir = tabs[now].dir.clone();
                running = Some((job, Asked { dir, text, refresh }));
            }
        }
        assert!(running.is_none() && !c.search.searching(), "seed {seed}");
        let text = c.search.text().trim().to_string();
        assert_eq!(c.shows_hits(), !text.is_empty(), "seed {seed}: {text:?}");
        if !text.is_empty() {
            let dir = tabs[now].dir.display();
            let want = format!("{dir}|{text}|{refresh}");
            assert_eq!(
                shown(&c, false),
                [want.clone(), want],
                "seed {seed}: {last:?}"
            );
        }
    }
    assert!(
        searches > 1000 && taken > 500 && dropped > 100,
        "{searches} {taken} {dropped}"
    );
}
