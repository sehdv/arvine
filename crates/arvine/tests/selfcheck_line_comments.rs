use arvine::line_comments::{message, rows, type_key, Comment, LineComments, Side, Typed};
use arvine_mux::text_diff::{diff, FileDiff, TextDiff};

fn text_diff(old: &str, new: &str) -> TextDiff {
    match diff(Some(old.as_bytes()), Some(new.as_bytes())) {
        FileDiff::Text(d) => d,
        other => panic!("not text: {other:?}"),
    }
}

fn type_text(comments: &mut LineComments, text: &str) {
    for c in text.chars() {
        let c = c.to_string();
        assert!(comments.key(&c, Some(&c), false, false));
    }
}

fn add(comments: &mut LineComments, side: Side, line: usize, quoted: &str, text: &str) {
    comments.start(side, line, quoted);
    type_text(comments, text);
    comments.save();
}

fn texts(comments: &LineComments) -> Vec<&str> {
    comments.list().iter().map(|c| c.text.as_str()).collect()
}

fn comment(side: Side, line: usize, quoted: &str, text: &str, lost: bool) -> Comment {
    Comment {
        side,
        line,
        quoted: quoted.into(),
        text: text.into(),
        lost,
    }
}

#[test]
fn add_edit_remove_and_count() {
    let mut c = LineComments::default();
    assert!(!c.key("a", Some("a"), false, false), "no input open");
    add(&mut c, Side::New, 3, "x", "one");
    add(&mut c, Side::Old, 3, "y", "two");
    assert_eq!(c.count(), 2);
    // The same line opens its comment again, with the text.
    c.start(Side::New, 3, "x");
    type_text(&mut c, "!");
    c.key("enter", None, false, false);
    assert_eq!(texts(&c), ["one!", "two"]);
    // Escape drops the typing only.
    c.edit(0);
    type_text(&mut c, "zzz");
    c.key("escape", None, false, false);
    assert!(c.draft().is_none());
    assert_eq!(texts(&c), ["one!", "two"]);
    // Emptied, or only blanks, is removed; an empty new one is never added.
    c.edit(0);
    for _ in 0..4 {
        c.key("backspace", None, false, false);
    }
    c.key("enter", None, false, false);
    assert_eq!(texts(&c), ["two"]);
    add(&mut c, Side::New, 9, "z", "   ");
    assert_eq!(c.count(), 1);
}

#[test]
fn opening_another_input_keeps_what_was_typed() {
    let mut c = LineComments::default();
    add(&mut c, Side::New, 1, "a", "a");
    add(&mut c, Side::New, 2, "b", "b");
    c.start(Side::New, 3, "c");
    type_text(&mut c, "typed");
    // The same line again changes nothing.
    c.start(Side::New, 3, "c");
    assert_eq!(c.draft().map(|d| d.1.text.as_str()), Some("typed"));
    c.edit(0);
    assert_eq!(texts(&c), ["a", "b", "typed"]);
    // Emptying the first and opening a later one still opens the right one.
    c.key("backspace", None, false, false);
    c.edit(2);
    assert_eq!(c.draft().map(|d| d.1.text.as_str()), Some("typed"));
    assert_eq!(texts(&c), ["b", "typed"]);
    type_text(&mut c, "?");
    c.edit(1);
    assert_eq!(c.draft().map(|d| d.1.text.as_str()), Some("typed?"));
    c.edit(99);
    assert!(c.draft().is_none());
    assert_eq!(texts(&c), ["b", "typed?"]);
}

#[test]
fn keys_and_the_500_limit() {
    let cases = [
        ("escape", None, false, false, Typed::Cancel, "ab"),
        ("Enter", None, true, false, Typed::Save, "ab"),
        ("backspace", None, true, false, Typed::Edited, "a"),
        ("c", Some("c"), false, false, Typed::Edited, "abc"),
        ("c", Some("c"), true, false, Typed::Edited, "ab"),
        ("c", Some("c"), false, true, Typed::Edited, "ab"),
        ("tab", Some("\t"), false, false, Typed::Edited, "ab"),
        ("shift", None, false, false, Typed::Edited, "ab"),
    ];
    for (key, key_char, ctrl, alt, typed, after) in cases {
        let mut text = "ab".to_string();
        assert_eq!(
            type_key(&mut text, key, key_char, ctrl, alt),
            typed,
            "{key}"
        );
        assert_eq!(text, after, "{key}");
    }
    let mut text = "é".repeat(499);
    type_key(&mut text, "a", Some("日"), false, false);
    assert_eq!(text.chars().count(), 500);
    type_key(&mut text, "a", Some("a"), false, false);
    assert_eq!(text.chars().count(), 500);
    assert!(text.ends_with('日'));
}

#[test]
fn rows_of_at_most_100_characters_and_5_rows() {
    for (chars, lengths) in [
        (0, vec![0]),
        (1, vec![1]),
        (100, vec![100]),
        (101, vec![100, 1]),
        (500, vec![100; 5]),
        (501, vec![100; 5]),
    ] {
        for unit in ["a", "é", "日", "🦀"] {
            let text = unit.repeat(chars);
            let cut = rows(&text);
            let got: Vec<usize> = cut.iter().map(|r| r.chars().count()).collect();
            assert_eq!(got, lengths, "{unit} x {chars}");
            assert!(text.starts_with(&cut.concat()));
        }
    }
}

#[test]
fn a_comment_follows_its_line() {
    // Side, line, quoted text, old file, new file, expected line and "line changed".
    let cases = [
        (Side::New, 2, "b", "a\n", "a\nb\n", 2, false),
        (Side::New, 2, "b", "a\n", "x\ny\nz\na\nb\n", 5, false),
        (Side::New, 2, "b", "a\n", "a\r\nb\r\n", 2, false),
        (Side::New, 2, "b", "a\nb\n", "a\nc\n", 2, true),
        (Side::New, 2, "b", "a\nb\n", "", 2, true),
        (Side::New, 3, "d", "", "d\n1\n2\n3\nd\n", 1, false), // tie: above
        (Side::New, 4, "d", "", "d\n1\n2\n3\nd\n", 5, false),
        (Side::Old, 2, "gone", "a\ngone\n", "a\n", 2, false),
        (Side::Old, 1, "gone", "x\ny\ngone\n", "x\ny\n", 3, false),
        // Back in the file, so it is no removed line any more.
        (Side::Old, 2, "gone", "a\ngone\n", "a\ngone\n", 2, true),
        // The other side's equal text does not count.
        (Side::Old, 1, "new", "old\n", "new\n", 1, true),
        (Side::New, 1, "old", "old\n", "new\n", 1, true),
    ];
    for (side, line, quoted, old, new, at, lost) in cases {
        let diff = text_diff(old, new);
        let mut c = LineComments::default();
        add(&mut c, side, line, quoted, "saved");
        c.start(side, line + 100, quoted);
        c.follow(&diff);
        let saved = &c.list()[0];
        assert_eq!((saved.line, saved.lost), (at, lost), "{quoted} {new:?}");
        assert_eq!(c.draft().map(|d| d.1.lost), Some(lost), "{new:?}");
    }
}

#[test]
fn a_lost_comment_is_kept_found_again_and_not_on_the_gutter() {
    let mut c = LineComments::default();
    add(&mut c, Side::New, 1, "a", "keep");
    c.follow(&text_diff("", ""));
    assert_eq!((c.count(), c.list()[0].lost), (1, true));
    // The line number now belongs to another line, which gets its own comment.
    add(&mut c, Side::New, 1, "b", "other");
    assert_eq!(texts(&c), ["keep", "other"]);
    c.follow(&text_diff("", "b\na\n"));
    assert_eq!((c.list()[0].line, c.list()[0].lost), (2, false));
}

#[test]
fn two_comments_that_meet_on_one_line_both_stay() {
    let mut c = LineComments::default();
    add(&mut c, Side::New, 1, "d", "first");
    add(&mut c, Side::New, 3, "d", "second");
    c.follow(&text_diff("", "d\n"));
    assert_eq!(texts(&c), ["first", "second"]);
}

#[test]
fn take_saves_the_open_input_and_sorts_by_line() {
    let mut c = LineComments::default();
    add(&mut c, Side::New, 8, "n", "new");
    add(&mut c, Side::Old, 8, "o", "old");
    c.start(Side::New, 2, "t");
    type_text(&mut c, "typing");
    let taken: Vec<String> = c.take().into_iter().map(|c| c.text).collect();
    assert_eq!(taken, ["typing", "old", "new"]);
    assert_eq!((c.count(), c.draft().is_none()), (0, true));
    assert!(c.take().is_empty());
}

#[test]
fn the_message_of_decision_8() {
    let list = [
        comment(Side::New, 12, "    let x = 5;  ", "use the constant", false),
        comment(Side::Old, 8, "\tcheck(x);", "keep this check", false),
    ];
    let lines =
        "- line 12 `let x = 5;`: use the constant\n- removed line 8 `check(x);`: keep this check";
    for (accepted, head) in [
        (
            false,
            "arvine: src/a.rs was rejected and restored to its original. Comments:",
        ),
        (true, "arvine: src/a.rs was accepted. Comments:"),
    ] {
        assert_eq!(
            message("src/a.rs", accepted, &list),
            Some(format!("{head}\n{lines}"))
        );
        assert_eq!(message("src/a.rs", accepted, &[]), None);
    }
}

#[test]
fn quoted_lines_are_cut_at_120_and_empty_or_lost_ones_are_marked() {
    for unit in ["a", "é", "🦀"] {
        let list = [comment(
            Side::New,
            1,
            &format!("  {}", unit.repeat(121)),
            "c",
            false,
        )];
        let text = message("f", true, &list).unwrap_or_default();
        assert!(text.ends_with(&format!("- line 1 `{}`: c", unit.repeat(120))));
    }
    let list = [
        comment(Side::New, 1, "   ", "blank", false),
        comment(Side::New, 2, "was", "moved", true),
    ];
    let text = message("f", true, &list).unwrap_or_default();
    assert!(text.ends_with("\n- line 1: blank\n- line 2 `was` (changed since): moved"));
}

#[test]
fn hostile_text_in_path_line_and_comment() {
    let hostile = "a\r\nb\x1b[201~c\x1b[200~\u{9b}201~\u{2028}\u{2029}\u{85}\t\0\x7f\
                   \u{61c}\u{200e}\u{200f}\u{202a}\u{202e}\u{2066}\u{2069}d";
    let list = [comment(Side::New, 1, hostile, hostile, false)];
    let text = message(hostile, false, &list).unwrap_or_default();
    assert_eq!(text.lines().count(), 2);
    for c in text.chars().filter(|&c| c != '\n') {
        assert!(
            !c.is_control()
                && !matches!(
                    c,
                    '\u{2028}' | '\u{2029}' | '\u{61c}' | '\u{200e}' | '\u{200f}'
                )
                && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'),
            "{c:?}"
        );
    }
    // A comment of invisible marks only is empty.
    let mut c = LineComments::default();
    c.start(Side::New, 1, "x");
    type_text(&mut c, "\u{202e}\u{200f}");
    c.save();
    assert_eq!(c.count(), 0);
}
