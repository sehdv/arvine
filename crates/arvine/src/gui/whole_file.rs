//! The whole file in one column, one row at a time. Contents are untrusted and only ever drawn
//! as text.

use arvine_mux::text_diff::{Line, Side, TextDiff, WholeRow};
use gpui::{
    div, prelude::*, px, Context, Div, MouseButton, Rgba, SharedString, Stateful, StyledText,
};

use super::code_peek_diff::visible;
use super::edits_diff::{end_labels, marked_text, Spans, CODE, CODE_FONT, ROW};
use super::tooltips::tip;
use super::ArvineView;
use crate::line_comments::{rows, Comment, LineComments};
use crate::theme::{Radius, Space, Theme};

/// Width of the line number with its gap; its left end is free for the comment button.
const NUMBER: f32 = 64.;
/// Width of the sign.
const SIGN: f32 = 16.;
/// What stays in place left of the text.
pub const GUTTER: f32 = NUMBER + SIGN;
/// Side of the square comment button.
pub(super) const BUTTON: f32 = 16.;
/// Characters of a lost comment's line that are shown.
const QUOTED: usize = 80;
/// The row whose hover shows its comment button.
pub(super) const ROW_GROUP: &str = "whole-row";
/// Shown in an input without text.
pub(super) const HINT: &str = "Comment, Enter saves, Escape cancels";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Plain,
    Added,
    Removed,
}

impl Role {
    /// Tells the roles apart without colour.
    fn sign(self) -> Option<&'static str> {
        match self {
            Role::Plain => None,
            Role::Added => Some("+"),
            Role::Removed => Some("-"),
        }
    }

    /// Of the sign.
    fn colour(self, t: Theme) -> Rgba {
        match self {
            Role::Plain => t.text_muted(),
            Role::Added => t.diff_add(),
            Role::Removed => t.diff_del(),
        }
    }

    fn background(self, t: Theme) -> Option<Rgba> {
        match self {
            Role::Plain => None,
            Role::Added => Some(t.diff_add_bg()),
            Role::Removed => Some(t.diff_del_bg()),
        }
    }
}

/// What one row shows.
struct Cells<'a> {
    line: &'a Line,
    /// None for a removed line: the new file does not have it.
    number: Option<usize>,
    role: Role,
    /// The name of its line end, where that differs from the other side's.
    end: Option<&'static str>,
}

fn cells(text: &TextDiff, at: WholeRow) -> Option<Cells<'_>> {
    let (old, new, changed) = text.pair(at.pair)?;
    let ends = end_labels(old, new);
    let (line, role, end) = match at.side {
        Side::Old => (old?, Role::Removed, ends.map(|e| e.0)),
        Side::New => {
            let role = if changed { Role::Added } else { Role::Plain };
            (new?, role, ends.map(|e| e.1))
        }
    };
    Some(Cells {
        line,
        number: (at.side == Side::New).then_some(line.number),
        role,
        end,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Index in [`LineComments::list`].
    Saved(usize),
    /// The input; `last` is on its last row, where the caret is.
    Draft { last: bool },
}

/// One row of a comment or of the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Its place among all rows of the file once the notes are put in.
    pub row: usize,
    pub text: String,
    /// The first row of its comment.
    pub first: bool,
    /// The row in front of a comment whose line is not there, naming that line.
    pub lost: bool,
    pub kind: Kind,
}

/// What stands in front of a comment whose line is not there.
fn lost_text(quoted: &str) -> String {
    let mut chars = quoted.trim().chars();
    let start: String = chars.by_ref().take(QUOTED).collect();
    let more = if chars.next().is_some() { "…" } else { "" };
    if start.is_empty() {
        "line changed".into()
    } else {
        format!("line changed, was: {start}{more}")
    }
}

/// Where a comment sorts.
fn key(c: &Comment) -> (usize, bool) {
    (c.line, c.side == Side::New)
}

/// The saved comments with their place in the list, and the input in place of the one it edits
/// or as one more without a place. Sorted by line, the old side first.
pub(super) fn shown(comments: &LineComments) -> Vec<(&Comment, Option<usize>)> {
    let draft = comments.draft();
    let edited = draft.and_then(|(index, _)| index);
    let mut shown: Vec<(&Comment, Option<usize>)> = comments
        .list()
        .iter()
        .enumerate()
        .map(|(index, comment)| match draft {
            Some((_, typed)) if edited == Some(index) => (typed, None),
            _ => (comment, Some(index)),
        })
        .collect();
    if let Some((None, typed)) = draft {
        shown.push((typed, None));
    }
    shown.sort_by_key(|(c, _)| key(c));
    shown
}

/// The rows of all comments and of the input, sorted by `row`. Each stands under its line, and
/// those without one at the top.
pub fn notes(text: &TextDiff, whole: &[WholeRow], comments: &LineComments) -> Vec<Note> {
    let shown = shown(comments);
    if shown.is_empty() {
        return Vec::new();
    }
    // The line in `whole` that each one stands under.
    let mut under = vec![None; shown.len()];
    for (i, at) in whole.iter().enumerate() {
        let Some(cells) = cells(text, *at) else {
            continue;
        };
        let here = (cells.line.number, at.side == Side::New);
        let from = shown.partition_point(|(c, _)| key(c) < here);
        for (place, (c, _)) in under.iter_mut().zip(&shown).skip(from) {
            if key(c) != here {
                break;
            }
            if !c.lost {
                *place = Some(i);
            }
        }
    }
    let mut placed: Vec<_> = under.into_iter().zip(shown).collect();
    // Stable, and None is first: those at the top stay in line order.
    placed.sort_by_key(|(place, _)| *place);

    let mut out: Vec<Note> = Vec::new();
    for (place, (comment, saved)) in placed {
        let lines_before = place.map_or(0, |i| i + 1);
        let lost = place.is_none();
        if lost {
            out.push(Note {
                row: out.len(),
                text: lost_text(&comment.quoted),
                first: true,
                lost,
                kind: saved.map_or(Kind::Draft { last: false }, Kind::Saved),
            });
        }
        let pieces = rows(&comment.text);
        let count = pieces.len();
        for (i, piece) in pieces.into_iter().enumerate() {
            let last = i + 1 == count;
            out.push(Note {
                row: lines_before + out.len(),
                text: piece,
                first: i == 0 && !lost,
                lost: false,
                kind: saved.map_or(Kind::Draft { last }, Kind::Saved),
            });
        }
    }
    out
}

/// What a row of the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At<'a> {
    /// Index into the whole file's rows.
    Line(usize),
    Note(&'a Note),
}

pub fn at(notes: &[Note], row: usize) -> At<'_> {
    match notes.binary_search_by_key(&row, |note| note.row) {
        Ok(i) => At::Note(&notes[i]),
        Err(before) => At::Line(row - before),
    }
}

/// The list row of a line of the whole file.
pub fn row_of(notes: &[Note], line: usize) -> usize {
    // `row - i` is the number of lines above note `i`, which never goes down.
    let (mut low, mut high) = (0, notes.len());
    while low < high {
        let mid = low + (high - low) / 2;
        if notes[mid].row - mid <= line {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    line + low
}

/// The button that opens a comment on a line, to be put into its [`row`].
pub(super) fn comment_button(
    t: Theme,
    id: &str,
    text: &TextDiff,
    at: WholeRow,
    cx: &mut Context<ArvineView>,
) -> Option<Stateful<Div>> {
    let line = cells(text, at)?.line;
    let (number, quoted) = (line.number, line.text.clone());
    let (id, side) = (id.to_string(), at.side);
    let name = format!("comment-{id}-{}-{side:?}", at.pair);
    let button = plus_button(t, name)
        .left(px(2.))
        .top(px((ROW - BUTTON) / 2.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.start_comment(&id, side, number, &quoted, cx);
            }),
        );
    Some(button)
}

/// The "+" of a comment button, shown while its [`ROW_GROUP`] is hovered. The caller places it
/// and says what it does.
pub(super) fn plus_button(t: Theme, name: String) -> Stateful<Div> {
    div()
        .id(SharedString::from(name))
        .absolute()
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(Radius::sm())
        .border_1()
        .border_color(t.border())
        .bg(t.bg_card())
        .text_color(t.text_primary())
        .cursor_pointer()
        .invisible()
        .group_hover(ROW_GROUP, |s| s.visible())
        .tooltip(tip(t, "Comment on this line".into()))
        .child("+")
}

/// The box of a comment: its colours and the accent stripe at the right edge of a gutter of
/// `gutter` pixels. The text goes in as its next child.
pub(super) fn note_shell(t: Theme, id: SharedString, gutter: f32) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .flex()
        .text_color(t.text_primary())
        .bg(t.bg_card())
        .child(
            div()
                .flex_shrink_0()
                .w(px(gutter))
                .border_r_2()
                .border_color(t.icon()),
        )
}

/// One row of a comment or of the input, moved left by `x` like the code.
pub(super) fn note_row(
    t: Theme,
    id: &str,
    note: &Note,
    x: f32,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    let drawn = visible(&note.text);
    let colour = if note.lost {
        t.text_muted()
    } else {
        t.text_primary()
    };
    let caret = note.kind == Kind::Draft { last: true };
    // Only an input without text has an empty row.
    let empty = caret && note.text.is_empty();
    let moved = div()
        .relative()
        .left(px(-x))
        .flex()
        .items_center()
        .whitespace_nowrap()
        .child(div().flex_shrink_0().child(drawn))
        .when(caret, |el| {
            el.child(
                div()
                    .flex_shrink_0()
                    .w(px(1.))
                    .h(px(CODE))
                    .bg(t.text_primary()),
            )
        })
        .when(empty, |el| {
            el.child(div().flex_shrink_0().text_color(t.text_muted()).child(HINT))
        });
    let name = SharedString::from(format!("note-{id}-{}", note.row));
    // The stripe is the gutter's right edge, so the text starts where the code does.
    let out = note_shell(t, name, GUTTER)
        .h(px(ROW))
        .font_family(CODE_FONT)
        .text_size(px(CODE))
        .text_color(colour)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .items_center()
                .overflow_hidden()
                .child(moved),
        );
    let Kind::Saved(index) = note.kind else {
        return out;
    };
    let id = id.to_string();
    out.cursor_pointer().on_mouse_down(
        MouseButton::Left,
        cx.listener(move |view, _, _, cx| {
            cx.stop_propagation();
            view.edit_comment(&id, index, cx);
        }),
    )
}

/// One row of the whole file. `spans` are the syntax colours of the line that `at` shows, `x`
/// is how far the texts are moved to the left, and `comment` is its [`comment_button`].
pub fn row(
    t: Theme,
    text: &TextDiff,
    at: WholeRow,
    spans: &Spans,
    x: f32,
    comment: Option<Stateful<Div>>,
) -> Div {
    let out = div()
        .w_full()
        .h(px(ROW))
        .flex()
        .items_center()
        .font_family(CODE_FONT)
        .text_size(px(CODE));
    let Some(cells) = cells(text, at) else {
        return out;
    };
    let role = cells.role;
    let is_new = at.side == Side::New;
    let (drawn, looks) = marked_text(t, cells.line, spans, role != Role::Plain, is_new);
    let moved = div()
        .relative()
        .left(px(-x))
        .flex()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .child(StyledText::new(drawn).with_highlights(looks)),
        )
        .children(cells.end.map(|end| {
            div()
                .flex_shrink_0()
                .ml(Space::md())
                .text_color(t.text_muted())
                .child(end)
        }));
    out.when_some(role.background(t), |el, colour| el.bg(colour))
        .when_some(comment, |el, button| {
            el.relative().group(ROW_GROUP).child(button)
        })
        .child(
            div()
                .flex_shrink_0()
                .w(px(NUMBER))
                .pr(Space::md())
                .text_right()
                .text_color(t.text_muted())
                .children(cells.number.map(|n| n.to_string())),
        )
        .child(
            div()
                .flex_shrink_0()
                .w(px(SIGN))
                .text_color(role.colour(t))
                .children(role.sign()),
        )
        .child(div().flex_1().min_w(px(0.)).overflow_hidden().child(moved))
}

#[cfg(test)]
mod tests {
    use arvine_mux::text_diff::{diff, FileDiff};

    use super::*;
    use crate::gui::edits_diff::tints;
    use crate::theme::{Appearance, UiPrefs};

    fn themes() -> [Theme; 2] {
        [Appearance::Dark, Appearance::Light].map(|appearance| {
            Theme::from_prefs(UiPrefs {
                appearance,
                ..UiPrefs::default()
            })
        })
    }

    fn text_diff(old: Option<&str>, new: Option<&str>) -> TextDiff {
        match diff(old.map(str::as_bytes), new.map(str::as_bytes)) {
            FileDiff::Text(text) => text,
            other => panic!("expected text, got {other:?}"),
        }
    }

    type Shown = (Option<usize>, Option<&'static str>, String, Role);

    /// Number, sign, drawn text and role of every row.
    fn shown(t: Theme, text: &TextDiff) -> Vec<Shown> {
        let row = |at: WholeRow| {
            let c = cells(text, at).expect("every whole row has a line");
            let changed = c.role != Role::Plain;
            let (drawn, _) = marked_text(t, c.line, &[], changed, at.side == Side::New);
            (c.number, c.role.sign(), drawn, c.role)
        };
        text.whole().into_iter().map(row).collect()
    }

    fn plain(number: usize, text: &str) -> Shown {
        (Some(number), None, text.into(), Role::Plain)
    }

    fn added(number: usize, text: &str) -> Shown {
        (Some(number), Some("+"), text.into(), Role::Added)
    }

    fn removed(text: &str) -> Shown {
        (None, Some("-"), text.into(), Role::Removed)
    }

    #[test]
    fn every_kind_of_row_in_both_themes() {
        let ten: String = (1..=10).map(|i| format!("line {i}\n")).collect();
        let ten_changed = ten.replace("line 5\n", "new 5\n");
        let mut ten_rows: Vec<Shown> = (1..=4).map(|i| plain(i, &format!("line {i}"))).collect();
        ten_rows.extend([removed("line 5"), added(5, "new 5")]);
        ten_rows.extend((6..=10).map(|i| plain(i, &format!("line {i}"))));
        let long = "x".repeat(5000);
        let cut = format!("{}…", "x".repeat(2000));

        let cases = [
            ("empty file", Some(""), Some(""), vec![]),
            (
                "new file",
                None,
                Some("a\nb\n"),
                vec![added(1, "a"), added(2, "b")],
            ),
            (
                "deleted file",
                Some("a\nb\n"),
                None,
                vec![removed("a"), removed("b")],
            ),
            (
                "10-line file",
                Some(ten.as_str()),
                Some(ten_changed.as_str()),
                ten_rows,
            ),
            ("long line", None, Some(long.as_str()), vec![added(1, &cut)]),
            (
                "tabs",
                Some("\ta\n"),
                Some("\ta\n\t\tb\n"),
                vec![plain(1, "    a"), added(2, "        b")],
            ),
            (
                "newline gone",
                Some("a\n"),
                Some("a"),
                vec![removed("a"), added(1, "a")],
            ),
        ];
        for (name, old, new, want) in cases {
            let text = text_diff(old, new);
            for t in themes() {
                assert_eq!(shown(t, &text), want, "{name}, light: {}", t.light);
                for at in text.whole() {
                    // Builds without a window.
                    let _ = row(t, &text, at, &[], 40., None);
                }
            }
        }
    }

    #[test]
    fn line_ends_are_named_only_where_they_differ() {
        for (old, new, want) in [
            ("a\n", "a", [Some("LF"), Some("no newline")]),
            ("a\r\n", "a\n", [Some("CRLF"), Some("LF")]),
            ("a\n", "b\n", [None, None]),
        ] {
            let text = text_diff(Some(old), Some(new));
            let ends = text.whole().into_iter();
            let ends: Vec<_> = ends.filter_map(|at| Some(cells(&text, at)?.end)).collect();
            assert_eq!(ends, want, "{old:?} to {new:?}");
        }
    }

    #[test]
    fn colours_are_those_of_the_side_by_side_view() {
        let text = text_diff(Some("let a = one;\n"), Some("let a = two;\n"));
        for t in themes() {
            assert_eq!(Role::Added.background(t), Some(tints(t, true).0));
            assert_eq!(Role::Removed.background(t), Some(tints(t, false).0));
            assert_eq!(Role::Plain.background(t), None);
            assert_eq!(Role::Added.colour(t), t.diff_add());
            assert_eq!(Role::Removed.colour(t), t.diff_del());
            for at in text.whole() {
                let is_new = at.side == Side::New;
                let line = cells(&text, at).expect("a line").line;
                let (_, looks) = marked_text(t, line, &[], true, is_new);
                let marked: Vec<_> = looks
                    .iter()
                    .filter_map(|(_, look)| look.background_color)
                    .collect();
                assert_eq!(marked, [tints(t, is_new).1.into()]);
            }
        }
    }

    /// Rows of `a b c` -> `a B c`: new 1, old 2, new 2, new 3.
    fn three_lines() -> TextDiff {
        text_diff(Some("a\nb\nc\n"), Some("a\nB\nc\n"))
    }

    fn write(comments: &mut LineComments, side: Side, line: usize, quoted: &str, typed: &str) {
        comments.start(side, line, quoted);
        comments.key("x", Some(typed), false, false);
        comments.save();
    }

    /// Row, text, first, lost, kind.
    type Put = (usize, String, bool, bool, Kind);

    fn put(row: usize, text: &str, kind: Kind) -> Put {
        (row, text.into(), true, false, kind)
    }

    /// The notes, after checking that the lines and they fill the list without gaps.
    fn placed(text: &TextDiff, comments: &LineComments, name: &str) -> Vec<Put> {
        let whole = text.whole();
        let notes = notes(text, &whole, comments);
        let mut lines = 0;
        for row in 0..whole.len() + notes.len() {
            match at(&notes, row) {
                At::Line(i) => {
                    assert_eq!((i, row_of(&notes, i)), (lines, row), "{name}");
                    lines += 1;
                }
                At::Note(note) => assert_eq!(note.row, row, "{name}"),
            }
        }
        assert_eq!(lines, whole.len(), "{name}");
        notes
            .into_iter()
            .map(|n| (n.row, n.text, n.first, n.lost, n.kind))
            .collect()
    }

    #[test]
    fn comments_stand_under_their_lines() {
        use Side::{New, Old};
        const SAVED: fn(usize) -> Kind = Kind::Saved;
        const INPUT: Kind = Kind::Draft { last: true };
        type Written<'a> = &'a [(Side, usize, &'a str, &'a str)];
        let text = three_lines();
        // The row naming the line that is gone, then the comment's own.
        let lost = |row: usize, quoted: &str, text: &str, index| -> [Put; 2] {
            let gone = format!("line changed, was: {quoted}");
            [
                (row, gone, true, true, SAVED(index)),
                (row + 1, text.to_string(), false, false, SAVED(index)),
            ]
        };
        let cases: [(&str, Written, Vec<Put>); 6] = [
            ("none", &[], vec![]),
            (
                "new side",
                &[(New, 2, "B", "n")],
                vec![put(3, "n", SAVED(0))],
            ),
            (
                "old side",
                &[(Old, 2, "b", "o")],
                vec![put(2, "o", SAVED(0))],
            ),
            (
                "first and last line, written backwards",
                &[(New, 3, "c", "z"), (New, 1, "a", "y")],
                vec![put(1, "y", SAVED(1)), put(5, "z", SAVED(0))],
            ),
            (
                "neighbouring lines",
                &[(New, 2, "B", "n"), (Old, 2, "b", "o")],
                vec![put(2, "o", SAVED(1)), put(4, "n", SAVED(0))],
            ),
            (
                "lines without a row, in line order",
                &[
                    (New, 9, "q", "far"),
                    (Old, 1, "a", "same"),
                    (New, 1, "a", "y"),
                ],
                [
                    &lost(0, "a", "same", 1)[..],
                    &lost(2, "q", "far", 0),
                    &[put(5, "y", SAVED(2))],
                ]
                .concat(),
            ),
        ];
        for (name, written, want) in cases {
            let mut comments = LineComments::default();
            for &(side, line, quoted, typed) in written {
                write(&mut comments, side, line, quoted, typed);
            }
            assert_eq!(placed(&text, &comments, name), want, "{name}");
        }

        // The input: new, on the first and on the last line, and in place of a saved comment.
        let mut comments = LineComments::default();
        comments.start(New, 1, "a");
        let want = vec![put(1, "", INPUT)];
        assert_eq!(placed(&text, &comments, "empty input"), want);
        write(&mut comments, New, 3, "c", "z");
        comments.start(Old, 2, "b");
        let want = vec![put(2, "", INPUT), put(5, "z", SAVED(0))];
        assert_eq!(placed(&text, &comments, "new input"), want);
        comments.start(New, 3, "c");
        comments.key("x", Some("!"), false, false);
        let want = vec![put(4, "z!", INPUT)];
        assert_eq!(placed(&text, &comments, "edited"), want);

        // A reload without the commented line.
        comments.save();
        comments.follow(&text_diff(Some("a\n"), Some("a\n")));
        let text = text_diff(Some("a\n"), Some("a\n"));
        assert_eq!(placed(&text, &comments, "lost"), lost(0, "c", "z!", 0));
    }

    #[test]
    fn a_lost_comment_names_the_line_it_was_on() {
        let text = three_lines();
        let eighty = "é".repeat(80);
        for (quoted, want) in [
            ("", "line changed".to_string()),
            (" \t ", "line changed".to_string()),
            ("  let x;\t", "line changed, was: let x;".to_string()),
            (eighty.as_str(), format!("line changed, was: {eighty}")),
            (&"é".repeat(81), format!("line changed, was: {eighty}…")),
        ] {
            let mut comments = LineComments::default();
            comments.start(Side::New, 9, quoted);
            let input = Kind::Draft { last: false };
            let got = placed(&text, &comments, quoted);
            let empty = (1, String::new(), false, false, Kind::Draft { last: true });
            assert_eq!(got, [(0, want.clone(), true, true, input), empty]);
            comments.key("x", Some("n"), false, false);
            comments.save();
            let saved = (0, want, true, true, Kind::Saved(0));
            assert_eq!(placed(&text, &comments, quoted)[0], saved);
        }
    }

    #[test]
    fn a_long_comment_takes_more_rows() {
        let text = three_lines();
        for (length, rows) in [(100, 1), (101, 2), (500, 5), (900, 5)] {
            let mut comments = LineComments::default();
            let typed = "é".repeat(length);
            write(&mut comments, Side::New, 1, "a", &typed);
            for input in [false, true] {
                if input {
                    comments.edit(0);
                }
                let got = placed(&text, &comments, "long");
                assert_eq!(got.len(), rows, "{length}");
                let joined: String = got.iter().map(|n| n.1.as_str()).collect();
                assert_eq!(joined.chars().count(), length.min(500));
                for (i, (row, piece, first, _, kind)) in got.into_iter().enumerate() {
                    assert_eq!((row, first), (i + 1, i == 0), "{length}");
                    assert!(piece.chars().count() <= 100);
                    let want = if input {
                        Kind::Draft {
                            last: i + 1 == rows,
                        }
                    } else {
                        Kind::Saved(0)
                    };
                    assert_eq!(kind, want, "{length}");
                }
            }
        }
    }

    #[test]
    fn a_row_that_is_not_in_the_diff_shows_nothing() {
        let text = text_diff(None, Some("a\n"));
        for (pair, side) in [(0, Side::Old), (1, Side::New)] {
            assert!(cells(&text, WholeRow { pair, side }).is_none());
        }
    }
}
