//! The commit field of the staging page: its keys, its messages per tab, and one commit in a
//! real repository.

use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Instant;

use arvine::gui::stage_commit::{Key, Messages, MAX_MESSAGE};
use arvine::gui::stage_page::{load, Act, Loaded, Page, Target};
use arvine::shortcuts::is_leader;
use arvine::terminal_input::{map_keystroke, InputAction};
use arvine_mux::commit::{commit, Committed};
use arvine_mux::stage_list::{Changed, ChangedFile, Kind};
use gpui::Keystroke;

/// "ctrl-enter" and the like; a single character also carries what it types.
fn stroke(name: &'static str, typed: Option<&str>) -> Keystroke {
    let mut stroke = Keystroke::parse(name).expect(name);
    stroke.key_char = typed.map(str::to_string);
    stroke
}

fn focused(tab: u64, text: &str) -> Messages {
    let mut messages = Messages::default();
    messages.focus(tab);
    messages.paste(text);
    messages
}

fn staged_lists() -> Changed {
    Changed {
        staged: vec![ChangedFile {
            path: "a".into(),
            old_path: None,
            kind: Kind::Modified,
        }],
        staged_total: 1,
        ..Changed::default()
    }
}

fn read(page: &mut Page, lists: Result<Changed, String>) {
    let (number, ..) = page.start_load(Instant::now()).expect("place");
    let loaded = Loaded {
        lists,
        choice: None,
        diff: None,
    };
    assert!(page.loaded(number, loaded));
}

fn at(tab: u64, dir: &str) -> Option<(u64, PathBuf)> {
    Some((tab, PathBuf::from(dir)))
}

/// A page of tab 1 with one staged file and a message.
fn ready() -> Page {
    let mut page = Page::default();
    page.go(at(1, "one"));
    read(&mut page, Ok(staged_lists()));
    page.messages.focus(1);
    page.messages.paste("subject");
    page
}

fn made() -> Result<Committed, String> {
    Ok(Committed {
        id: "abc1234".into(),
        summary: "sub\u{202e}ject".into(),
        branch: None,
    })
}

#[test]
fn the_button_needs_every_condition() {
    assert!(ready().can_commit());
    assert!(!Page::default().can_commit(), "no tab");
    let mut page = Page::default();
    page.go(at(1, "one"));
    page.messages.focus(1);
    page.messages.paste("subject");
    assert!(!page.can_commit(), "not read yet");
    read(&mut page, Ok(Changed::default()));
    assert!(!page.can_commit(), "nothing staged");
    assert!(page.start_commit().is_none());
    read(&mut page, Err("broken".into()));
    assert!(!page.can_commit(), "no lists");
    for blank in ["", "   ", "\n\n \n"] {
        let mut page = Page::default();
        page.go(at(1, "one"));
        read(&mut page, Ok(staged_lists()));
        page.messages.focus(1);
        page.messages.paste(blank);
        assert!(!page.can_commit(), "{blank:?}");
    }
}

#[test]
fn what_each_key_does_while_the_field_has_the_keys() {
    let cases: [(&str, Option<&str>, Key, &str); 30] = [
        ("x", Some("x"), Key::Taken, "abx"),
        ("shift-x", Some("X"), Key::Taken, "abX"),
        ("space", Some(" "), Key::Taken, "ab "),
        ("ctrl-alt-q", Some("@"), Key::Taken, "ab@"),
        ("enter", None, Key::Taken, "ab\n"),
        ("shift-enter", None, Key::Taken, "ab\n"),
        ("backspace", None, Key::Taken, "a"),
        ("ctrl-backspace", None, Key::Taken, ""),
        ("ctrl-enter", None, Key::Commit, "ab"),
        ("cmd-enter", None, Key::Commit, "ab"),
        ("ctrl-v", None, Key::Paste, "ab"),
        ("cmd-v", None, Key::Paste, "ab"),
        ("ctrl-shift-v", None, Key::Paste, "ab"),
        ("ctrl-shift-y", None, Key::Paste, "ab"),
        ("shift-insert", None, Key::Paste, "ab"),
        ("ctrl-shift-g", None, Key::Pass, "ab"),
        ("ctrl-shift-p", None, Key::Pass, "ab"),
        ("ctrl-tab", None, Key::Pass, "ab"),
        ("ctrl-space", None, Key::Pass, "ab"),
        ("ctrl-c", None, Key::Taken, "ab"),
        ("ctrl-d", None, Key::Taken, "ab"),
        ("cmd-x", Some("x"), Key::Taken, "ab"),
        ("alt-b", Some("b"), Key::Taken, "ab"),
        ("tab", Some("\t"), Key::Taken, "ab"),
        ("up", None, Key::Taken, "ab"),
        ("left", None, Key::Taken, "ab"),
        ("home", None, Key::Taken, "ab"),
        ("delete", None, Key::Taken, "ab"),
        ("f5", None, Key::Taken, "ab"),
        ("escape", None, Key::Taken, "ab"),
    ];
    for (name, typed, want, text) in cases {
        let mut messages = focused(1, "ab");
        assert_eq!(messages.key(&stroke(name, typed), false), want, "{name}");
        assert_eq!(messages.text(1), text, "{name}");
        let kept = (name != "escape").then_some(1);
        assert_eq!(messages.focused(), kept, "{name}");
        // Without the keys the same press does nothing here.
        messages.release();
        assert_eq!(messages.key(&stroke(name, typed), false), Key::Pass);
        assert!(!messages.paste("more"), "{name}");
        assert_eq!(messages.text(1), text, "{name}");
    }
    let mut messages = focused(1, "ab");
    let held = messages.key(&stroke("ctrl-enter", None), true);
    assert_eq!(held, Key::Taken, "a held key commits once");
}

#[test]
fn pasted_and_typed_text_is_cleaned_and_capped() {
    let cases = [
        ("one\r\ntwo\rthree\n\nfour", "one\ntwo\nthree\n\nfour"),
        ("a\u{1b}[201~b\u{0}c\td", "a [201~b c d"),
        ("a\u{202e}b\u{2066}c\u{200f}d", "abcd"),
        ("# kept ä 日本", "# kept ä 日本"),
    ];
    for (paste, want) in cases {
        assert_eq!(focused(1, paste).text(1), want, "{paste:?}");
    }
    let mut messages = focused(1, &"ä".repeat(MAX_MESSAGE - 1));
    messages.paste("xyz");
    messages.key(&stroke("q", Some("q")), false);
    messages.key(&stroke("enter", None), false);
    assert_eq!(messages.text(1).chars().count(), MAX_MESSAGE);
    assert!(messages.text(1).ends_with('x'));
}

#[test]
fn a_message_stays_with_its_tab() {
    let mut page = ready();
    page.go(at(2, "two"));
    assert_eq!(page.messages.text(2), "");
    page.messages.focus(2);
    page.messages.paste("other");
    page.go(at(1, "one"));
    assert_eq!(page.messages.text(1), "subject");
    assert_eq!(page.messages.text(2), "other");
    page.go(None);
    assert_eq!(page.messages.text(1), "subject");
}

#[test]
fn while_a_commit_runs_every_button_is_inert() {
    let mut page = ready();
    let sent = page.start_commit().expect("ready");
    assert_eq!((sent.tab, sent.message.as_str()), (1, "subject"));
    let inert = |page: &mut Page| {
        assert!(page.committing());
        assert!(!page.can_commit());
        assert!(page.start_commit().is_none());
        assert!(page.press(Act::Stage, Target::File).is_none());
    };
    inert(&mut page);
    page.go(at(2, "two"));
    assert!(!page.committing(), "another tab and folder");
    page.go(at(3, "one"));
    read(&mut page, Ok(staged_lists()));
    inert(&mut page);
    page.go(at(1, "one"));
    read(&mut page, Ok(staged_lists()));
    inert(&mut page);
    page.committed(&sent, made());
    assert!(!page.committing());
}

#[test]
fn a_success_clears_only_its_own_unchanged_message() {
    // Where the user is when the answer comes, and what was typed since.
    for (tab, more, want) in [
        (1, "", ""),
        (2, "", ""),
        (1, "!", "subject!"),
        (2, "!", "subject!"),
    ] {
        let mut page = ready();
        let sent = page.start_commit().expect("ready");
        page.messages.paste(more);
        page.go(at(2, "two"));
        page.messages.focus(2);
        page.messages.paste("other");
        if tab == 1 {
            page.go(at(1, "one"));
        }
        page.committed(&sent, made());
        assert_eq!(page.messages.text(1), want, "{tab} {more:?}");
        assert_eq!(page.messages.text(2), "other");
        assert!(page.messages.outcome(2).is_none());
        let said = page
            .messages
            .outcome(1)
            .expect("said")
            .as_ref()
            .expect("made");
        assert!(
            said.contains("abc1234") && said.contains("sub⟨U+202E⟩ject"),
            "{said}"
        );
    }
}

#[test]
fn a_failure_keeps_the_message_and_every_line_of_the_reason() {
    let mut page = ready();
    let sent = page.start_commit().expect("ready");
    page.go(at(2, "two"));
    page.committed(&sent, Err("first\nsecond\u{202e}\nthird".into()));
    assert!(page.messages.outcome(2).is_none());
    page.go(at(1, "one"));
    assert_eq!(page.messages.text(1), "subject");
    let why = page
        .messages
        .outcome(1)
        .expect("said")
        .as_ref()
        .expect_err("failed");
    assert_eq!(why, "first\nsecond⟨U+202E⟩\nthird");
    read(&mut page, Ok(staged_lists()));
    page.start_commit().expect("again");
    assert!(page.messages.outcome(1).is_none(), "the old reason goes");
}

/// The commit's git inherits this process's environment, so the user's own configuration is
/// shut out before any git runs.
fn environment() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let base = base.join(format!("commit-field-{}", std::process::id()));
        std::fs::create_dir_all(&base).expect("folder");
        std::fs::write(base.join("gitconfig"), "").expect("config");
        std::env::set_var("GIT_CONFIG_GLOBAL", base.join("gitconfig"));
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    });
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn reread(page: &mut Page) {
    let (number, cwd, before, choice) = page.start_load(Instant::now()).expect("place");
    assert!(page.loaded(number, load(&cwd, &before, choice)));
}

#[test]
fn a_round_trip_in_a_real_repository() {
    environment();
    let tmp = tempfile::tempdir().expect("folder");
    let dir = tmp.path();
    git(dir, &["init", "-q", "-b", "main"]);
    for [key, value] in [
        ["user.name", "t"],
        ["user.email", "t@t"],
        ["commit.gpgsign", "false"],
        ["core.hooksPath", ".git/hooks"],
    ] {
        git(dir, &["config", key, value]);
    }
    std::fs::write(dir.join("a"), "a\n").expect("write");
    std::fs::write(dir.join("b"), "b\n").expect("write");
    git(dir, &["add", "a"]);
    let hook = dir.join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho one\necho two\nexit 1\n").expect("hook");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&hook, mode).expect("mode");
    }
    let mut page = Page::default();
    page.go(Some((1, dir.to_path_buf())));
    reread(&mut page);
    page.messages.focus(1);
    page.messages.paste("subject\n\nbody");
    let sent = page.start_commit().expect("ready");
    page.committed(&sent, commit(&sent.cwd, &sent.message));
    let why = page
        .messages
        .outcome(1)
        .expect("said")
        .as_ref()
        .expect_err("hook");
    assert!(why.contains("one\ntwo"), "{why}");
    assert_eq!(page.messages.text(1), "subject\n\nbody");

    std::fs::remove_file(hook).expect("remove");
    assert!(!page.can_commit(), "the lists are read again first");
    reread(&mut page);
    let sent = page.start_commit().expect("ready");
    page.committed(&sent, commit(&sent.cwd, &sent.message));
    let said = page
        .messages
        .outcome(1)
        .expect("said")
        .as_ref()
        .expect("made");
    assert!(
        said.contains(&git(dir, &["rev-parse", "--short", "HEAD"])),
        "{said}"
    );
    assert!(said.contains("subject") && !said.contains("body"), "{said}");
    assert_eq!(page.messages.text(1), "");
    assert_eq!(git(dir, &["log", "--format=%B"]), "subject\n\nbody");
    assert_eq!(git(dir, &["status", "--porcelain"]), "?? b");
    reread(&mut page);
    assert!(!page.can_commit());
}

#[test]
fn no_key_with_any_modifiers_slips_through_to_a_pane() {
    let keys: [&str; 30] = [
        "a",
        "c",
        "g",
        "v",
        "y",
        "z",
        "0",
        "2",
        "6",
        "-",
        "_",
        "@",
        "[",
        "]",
        "^",
        "/",
        "\\",
        "space",
        "tab",
        "enter",
        "escape",
        "backspace",
        "delete",
        "insert",
        "up",
        "left",
        "home",
        "pageup",
        "f1",
        "f12",
    ];
    let mut cases = 0;
    for key in keys {
        for bits in 0..16u8 {
            for held in [false, true] {
                let mut press = stroke("a", None);
                press.key = key.into();
                press.key_char = (key.len() == 1).then(|| key.into());
                let m = &mut press.modifiers;
                m.control = bits & 1 != 0;
                m.alt = bits & 2 != 0;
                m.shift = bits & 4 != 0;
                m.platform = bits & 8 != 0;
                let mut messages = focused(1, "ab");
                let got = messages.key(&press, held);
                let what = format!("{key} {bits} {held} {got:?}");
                // What the window would do with the same press outside the field.
                let typed = press.key_char.as_deref();
                let (c, a, s) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                let outside = map_keystroke(key, typed, c, s, a);
                if got == Key::Pass {
                    let app = matches!(outside, InputAction::Shortcut(_));
                    assert!(app || is_leader(key, c, s, a), "{what}");
                }
                if got != Key::Taken {
                    assert_eq!(messages.text(1), "ab", "{what}");
                }
                if got == Key::Commit {
                    assert!(key == "enter" && !held && bits & 9 != 0, "{what}");
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 960);
}

#[test]
fn no_pasted_character_keeps_a_control_or_a_direction_mark() {
    let marks = ['\u{61c}', '\u{200e}', '\u{200f}'];
    let bidi = |c: char| {
        marks.contains(&c) || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let all: String = (0..0x2100).filter_map(char::from_u32).collect();
    let text = focused(1, &all).text(1).to_string();
    let bad: Vec<char> = text
        .chars()
        .filter(|&c| c != '\n' && (c.is_control() || bidi(c) || c == '\u{2028}'))
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
    let kept = |c: char| !c.is_control() && !bidi(c) && !matches!(c, '\u{2028}' | '\u{2029}');
    for c in all.chars().filter(|&c| kept(c)) {
        assert!(text.contains(c), "{c:?}");
    }
    assert_eq!(focused(1, &text).text(1), text, "cleaning twice");

    // At the cap a deleted character makes room for one more, of any width.
    for wide in ["a", "ä", "日", "🙂"] {
        let mut messages = focused(1, &wide.repeat(MAX_MESSAGE + 50));
        assert_eq!(messages.text(1).chars().count(), MAX_MESSAGE, "{wide}");
        messages.key(&stroke("backspace", None), false);
        messages.paste("xy");
        assert_eq!(messages.text(1).chars().count(), MAX_MESSAGE, "{wide}");
        assert!(messages.text(1).ends_with('x'), "{wide}");
    }
}
