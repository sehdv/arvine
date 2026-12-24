//! The whole file in one column, one row at a time. Contents are untrusted and only ever drawn
//! as text.

use std::ops::Range;

use arvine_mux::syntax::Token;
use arvine_mux::text_diff::{Line, Side, TextDiff, WholeRow};
use gpui::{div, prelude::*, px, Div, Rgba, StyledText};

use super::edits_diff::{end_labels, marked_text, CODE, CODE_FONT, ROW};
use crate::theme::{Space, Theme};

/// Width of the line number with its gap; its left end is free for the comment button.
const NUMBER: f32 = 64.;
/// Width of the sign.
const SIGN: f32 = 16.;
/// What stays in place left of the text.
pub const GUTTER: f32 = NUMBER + SIGN;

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

/// One row of the whole file. `spans` are the syntax colours of the line that `at` shows, and `x`
/// is how far the texts are moved to the left.
pub fn row(
    t: Theme,
    text: &TextDiff,
    at: WholeRow,
    spans: &[(Range<usize>, Token)],
    x: f32,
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
                    let _ = row(t, &text, at, &[], 40.);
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

    #[test]
    fn a_row_that_is_not_in_the_diff_shows_nothing() {
        let text = text_diff(None, Some("a\n"));
        for (pair, side) in [(0, Side::Old), (1, Side::New)] {
            assert!(cells(&text, WholeRow { pair, side }).is_none());
        }
    }
}
