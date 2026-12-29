//! The small parts of the tool line and of a file's row in review-all.

use gpui::{div, prelude::*, px, AnyElement, Context, Div, MouseButton, SharedString, Stateful};

use super::{status_lines, title, Section, ROW};
use crate::edit_review::{Act, Action, EditReview, File, Tab};
use crate::gui::edits::acts;
use crate::gui::tooltips::tip;
use crate::gui::ArvineView;
use crate::theme::{Radius, Space, Theme};

/// The two halves of the view toggle, and whether each is the whole file.
const VIEWS: [(&str, bool); 2] = [("Changes only", false), ("Whole file", true)];

/// "Changes only | Whole file" with the shown view marked; the other half switches to it.
pub(super) fn view_toggle(t: Theme, id: &str, whole: bool, cx: &mut Context<ArvineView>) -> Div {
    let halves = VIEWS.map(|(label, is_whole)| {
        let half = div()
            .id(SharedString::from(format!("edit-whole-{is_whole}-{id}")))
            .h_full()
            .flex()
            .items_center()
            .px(Space::md())
            .whitespace_nowrap()
            .child(label);
        if is_whole == whole {
            return half.bg(t.bg_card_active());
        }
        let action = Action::ToggleWhole(id.into());
        half.text_color(t.text_muted())
            .cursor_pointer()
            .hover(move |s| s.bg(t.bg_card_active()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.on_diff_action(action.clone(), cx);
                }),
            )
    });
    div()
        .flex_shrink_0()
        .flex()
        .overflow_hidden()
        .rounded(Radius::pill())
        .border_1()
        .border_color(t.border())
        .bg(t.bg_card())
        .children(halves)
}

pub(super) fn bar(t: Theme) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(Space::sm())
        .px(Space::md())
        .py(Space::sm())
        .border_b_1()
        .border_color(t.border())
}

pub(super) fn key_name(t: Theme, key: &'static str) -> Div {
    div()
        .flex_shrink_0()
        .px(Space::xs())
        .border_1()
        .border_color(t.border())
        .rounded(Radius::sm())
        .text_size(px(10.))
        .text_color(t.text_muted())
        .child(key)
}

pub(super) fn pill(
    t: Theme,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    key: Option<&'static str>,
    primary: bool,
    action: Action,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    let on_accent = t.bg_dropdown();
    div()
        .id(id.into())
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(Space::xs())
        .px(Space::md())
        .rounded(Radius::pill())
        .border_1()
        .cursor_pointer()
        .whitespace_nowrap()
        .map(|el| {
            if primary {
                el.bg(t.icon())
                    .border_color(t.icon())
                    .text_color(on_accent)
                    .hover(|s| s.opacity(0.9))
            } else {
                el.bg(t.bg_card())
                    .border_color(t.border())
                    .hover(move |s| s.bg(t.bg_card_active()))
            }
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.on_diff_action(action.clone(), cx);
            }),
        )
        .child(label.into())
        .children(key.map(|key| {
            key_name(t, key).when(primary, |el| {
                el.text_color(on_accent).border_color(on_accent.alpha(0.4))
            })
        }))
}

/// "2 comments" beside the view toggle, which shows them; None without any.
fn comment_count(
    t: Theme,
    id: &str,
    count: usize,
    cx: &mut Context<ArvineView>,
) -> Option<Stateful<Div>> {
    let label = match count {
        0 => return None,
        1 => "1 comment".into(),
        count => format!("{count} comments"),
    };
    let file = id.to_string();
    let pill = div()
        .id(SharedString::from(format!("edit-comments-{id}")))
        .flex_shrink_0()
        .flex()
        .items_center()
        .px(Space::md())
        .rounded(Radius::pill())
        .border_1()
        .border_color(t.border())
        .bg(t.bg_card())
        .cursor_pointer()
        .whitespace_nowrap()
        .hover(move |s| s.bg(t.bg_card_active()))
        .tooltip(tip(t, "Show the comments".into()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                view.show_comments(&file, cx);
            }),
        )
        .child(label);
    Some(pill)
}

/// The row that starts a file in review-all.
pub(super) fn head(
    row: Div,
    file: &File,
    section: &Section,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> Div {
    let toggle = section
        .toggle()
        .map(|whole| view_toggle(t, &section.id, whole, cx).h(px(ROW - 2.)));
    let id = &file.item.id;
    let buttons = [Act::Reject, Act::Accept].map(|act| {
        let action = Action::Act(act, id.clone());
        let key = format!("edit-do-{act:?}-{id}");
        pill(t, key, act.label(), None, act == Act::Accept, action, cx).h(px(ROW - 2.))
    });
    row.px(Space::md())
        .gap(Space::sm())
        .bg(t.bg_header())
        .border_b_1()
        .border_color(t.border())
        .child(title(file, section.has_lines(), t).flex_1().min_w(px(0.)))
        .children(toggle)
        .children(comment_count(t, id, section.comments, cx).map(|el| el.h(px(ROW - 2.))))
        .children(buttons)
}

/// Status lines in one, cut to the room there is; the tooltip has all of it.
pub(super) fn status_text(review: &EditReview, t: Theme) -> AnyElement {
    let status = status_lines(review).join(" · ");
    let out = div().flex_1().min_w(px(0.));
    if status.is_empty() {
        return out.into_any_element();
    }
    out.id("edit-status")
        .truncate()
        .text_right()
        .text_color(t.text_muted())
        .tooltip(tip(t, status.clone()))
        .child(status)
        .into_any_element()
}

/// The line above the rows: what is shown and what can be done with it.
pub(super) fn tool_line(
    first: Option<&Section>,
    review: &EditReview,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> Div {
    let muted = |text: String| div().text_color(t.text_muted()).child(text);
    let out = bar(t).children(first.filter(|_| !review.review_all).and_then(|section| {
        let file = section.file.as_ref()?;
        Some(title(file, section.has_lines(), t).min_w(px(0.)))
    }));
    if review.review_all {
        let count = review.pending.len();
        return out
            .child(format!("Reviewing {count} pending file(s)"))
            .child(status_text(review, t))
            .child(muted("Keys act on the file at the top".into()))
            .child(key_name(t, "Ctrl+Backspace"))
            .child(key_name(t, "Ctrl+Enter"));
    }
    let out = out.child(status_text(review, t));
    let Some(section) = first else {
        return out;
    };
    let state = section.file.as_ref().map(|f| f.item.state);
    let state = state.map(|s| format!("{s:?}").to_lowercase());
    let state = state.and_then(|state| match review.tab {
        Tab::Pending => None,
        Tab::Accepted | Tab::Rejected => Some(state),
        Tab::History => Some(format!("view only · was {state}")),
    });
    let mut out = out.children(state.map(muted));
    let whole = section.toggle();
    out = out.children(whole.map(|whole| view_toggle(t, &section.id, whole, cx)));
    out = out.children(comment_count(t, &section.id, section.comments, cx));
    for act in acts(review.tab) {
        let key = match act {
            Act::Reject => Some("Ctrl+Backspace"),
            Act::Accept => Some("Ctrl+Enter"),
            Act::Reapply | Act::Revert => None,
        };
        let action = Action::Act(act, section.id.clone());
        let id = format!("edit-do-{act:?}");
        out = out.child(pill(
            t,
            id,
            act.label(),
            key,
            act == Act::Accept,
            action,
            cx,
        ));
    }
    out
}

/// Comment rows in the list; here because the list's own file is full.
#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::super::tests::{All, HEIGHT};
    use super::super::*;

    /// One new whole file of 40 lines, loaded and drawn at its top.
    fn noted() -> (All, String) {
        let mut all = All::new(&[40]);
        all.act(Action::ToggleReviewAll);
        all.load();
        let id = all.review.selected.clone().expect("the test's own file");
        all.act(Action::ToggleWhole(id.clone()));
        all.draw(HEIGHT);
        all.wheel(0.);
        (all, id)
    }

    /// Opens the input of a line and types into it.
    fn type_at(all: &mut All, id: &str, line: usize) {
        all.review
            .start_comment(id, Side::New, line, &format!("line {line}"));
        all.review.comment_key("x", Some("x"), false, false);
        all.view.sync(&mut all.review);
    }

    fn save(all: &mut All) {
        all.review.comment_key("enter", None, false, false);
        all.view.sync(&mut all.review);
    }

    fn comment(all: &mut All, id: &str, line: usize) {
        all.review
            .start_comment(id, Side::New, line, &format!("line {line}"));
        all.review.comment_key("x", Some("x"), false, false);
        save(all);
    }

    #[test]
    fn a_comment_longer_than_the_code_can_be_scrolled_to_its_end() {
        // Characters typed (none: no comment), and what does not fit with no room at all.
        for (typed, past) in [(0, AFTER), (1, 2. * 10. + AFTER), (100, 101. * 10. + AFTER)] {
            let (mut all, id) = noted();
            if typed > 0 {
                type_at(&mut all, &id, 1);
                for _ in 1..typed {
                    all.review.comment_key("x", Some("x"), false, false);
                }
                save(&mut all);
            }
            let number = all.view.sections[0].number;
            all.view.coloured(&id, number, Colours::default());
            assert_eq!(all.view.past_edge(10., GUTTER), past, "{typed}");
        }
    }

    #[test]
    fn comment_rows_are_counted_and_the_lines_move_past_them() {
        // Commented lines, then lines of the file and the row each is at.
        for (commented, rows) in [
            (&[][..], [(1, 0), (10, 9), (40, 39)]),
            (&[1], [(1, 0), (10, 10), (40, 40)]),
            (&[10], [(1, 0), (10, 9), (40, 40)]),
            (&[40], [(1, 0), (10, 9), (40, 39)]),
            (&[1, 10, 40], [(1, 0), (10, 10), (40, 41)]),
        ] {
            let (mut all, id) = noted();
            for &line in commented {
                comment(&mut all, &id, line);
            }
            let section = &all.view.sections[0];
            assert_eq!(section.comments, commented.len());
            assert_eq!(section.len(), 40 + commented.len(), "{commented:?}");
            assert_eq!(all.view.rows(), section.len());
            for (line, row) in rows {
                let at = section.row_of(line - 1, Some(Side::New));
                assert_eq!(at, row, "{commented:?} line {line}");
            }
            assert_eq!(section.first_change(), Some(0));
        }
    }

    #[test]
    fn comments_keep_the_line_at_the_top_in_place() {
        let (mut all, id) = noted();
        all.wheel(20.5);
        // Above the top, then below it.
        comment(&mut all, &id, 5);
        assert_eq!(all.view.y(), 21.5 * ROW);
        comment(&mut all, &id, 35);
        assert_eq!(all.view.y(), 21.5 * ROW);
        // Changes only has no comment rows.
        all.act(Action::ToggleWhole(id.clone()));
        assert!(all.view.sections[0].notes.is_empty());
        assert_eq!(all.view.sections[0].comments, 2);
        all.act(Action::ToggleWhole(id));
        assert_eq!(all.view.y(), 21.5 * ROW);
    }

    #[test]
    fn a_comment_row_at_the_top_stays_there() {
        let (mut all, id) = noted();
        comment(&mut all, &id, 10);
        all.wheel(10.5);
        all.view.sync(&mut all.review);
        assert_eq!(all.view.y(), 10.5 * ROW);
        comment(&mut all, &id, 2);
        assert_eq!(all.view.y(), 11.5 * ROW);
        // Its place is the line above it.
        let place = all.view.place(all.view.y()).expect("the test's own file");
        assert_eq!((place.pair, place.lead), (Some(9), 1));
        all.act(Action::ToggleWhole(id.clone()));
        all.act(Action::ToggleWhole(id));
        assert_eq!(all.view.y(), 10.5 * ROW);
    }

    #[test]
    fn a_new_input_is_brought_into_view() {
        // Row at the top, the commented line, the top afterwards. Line n's input is row n.
        for (from, line, to) in [
            (25., 5, 5.),
            (0., 35, 25.5),
            (0., 5, 0.),
            (5.5, 5, 5.),
            (0., 10, 0.5),
        ] {
            let (mut all, id) = noted();
            all.wheel(from);
            type_at(&mut all, &id, line);
            assert_eq!(all.view.y(), to * ROW, "{from} {line}");
            all.draw(HEIGHT);
            assert_eq!(all.view.y(), to * ROW, "{from} {line} drawn");
        }
    }

    #[test]
    fn scrolling_away_from_the_input_is_allowed_until_it_takes_a_row() {
        let (mut all, id) = noted();
        type_at(&mut all, &id, 5);
        all.wheel(25.);
        all.review.comment_key("y", Some("y"), false, false);
        all.view.sync(&mut all.review);
        assert_eq!(all.view.y(), 25. * ROW);
        // Past one row of 100 characters.
        for _ in 0..100 {
            all.review.comment_key("y", Some("y"), false, false);
        }
        all.view.sync(&mut all.review);
        assert_eq!(all.view.y(), 6. * ROW);
    }

    #[test]
    fn an_input_waits_for_the_height() {
        let (mut all, id) = noted();
        all.view.height = 0.;
        type_at(&mut all, &id, 35);
        assert_eq!(all.view.y(), 0.);
        all.draw(HEIGHT);
        assert_eq!(all.view.y(), 25.5 * ROW);
    }

    #[test]
    fn only_pending_edits_take_comments() {
        let (mut all, id) = noted();
        comment(&mut all, &id, 1);
        let section = &all.view.sections[0];
        assert!(section.commentable && section.comments == 1);

        let diff = section.diff.clone();
        let mut pr = DiffView::default();
        pr.sync_file("0", 1, diff.as_ref(), &HashSet::new(), true);
        assert!(!pr.sections[0].commentable && pr.sections[0].notes.is_empty());

        all.decide(Act::Accept);
        all.act(Action::Tab(Tab::Accepted));
        let id = all.review.files()[0].item.id.clone();
        all.act(Action::Select(id));
        all.load();
        let section = &all.view.sections[0];
        assert!(!section.commentable && section.comments == 0);
    }
}
