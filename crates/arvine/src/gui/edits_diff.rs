//! The right side of the Edits view: status, an open question, and the diffs on screen. Paths and
//! contents are untrusted and only ever drawn as text.

use std::collections::HashSet;

use arvine_mux::text_diff::{FileDiff, Line, Row};
use gpui::{div, prelude::*, px, AnyElement, Context, SharedString};

use super::code_peek_diff::Cell;
use super::code_peek_view::row;
use super::edits::{action_button, acts};
use super::ArvineView;
use crate::edit_review::{Act, Action, Ask, Diff, EditReview, Tab};
use crate::theme::{Space, Theme};

// shortcut: capped rows, copied on every draw, instead of a virtual list; replace when the diff
// gets its final look.
const MAX_ROWS: usize = 2000;
const MAX_COLS: usize = 20_000;

struct Question {
    title: &'static str,
    text: String,
    confirm: String,
}

fn question(ask: &Ask, state: &EditReview) -> Question {
    match ask {
        Ask::Conflict(target) => {
            let (name, verb) = (&target.name, target.act.label());
            let differs = match target.act {
                Act::Accept => "is no longer what was shown",
                _ => "no longer matches what this entry recorded",
            };
            let then = match target.act {
                Act::Accept => "would accept the current content, seen or not.",
                Act::Revert => "would leave the current content and make it pending.",
                Act::Reject | Act::Reapply => {
                    "would replace the current content; a copy of it is kept."
                }
            };
            Question {
                title: "This file has changed",
                text: format!("{name} {differs}. Nothing has been written. {verb} {then}"),
                confirm: format!("{verb} anyway"),
            }
        }
        Ask::Clear { pending } => {
            let log = if state.keep_history {
                "The log moves to History."
            } else {
                "History is off, so the log and its undo data are deleted."
            };
            Question {
                title: "Clear this session?",
                text: format!(
                    "{pending} pending file(s) stay on disk as they are and leave the list. {log}"
                ),
                confirm: "Clear session".into(),
            }
        }
        Ask::DeleteArchives => Question {
            title: "Delete all history?",
            text: format!(
                "{} archive(s) will be deleted. This cannot be undone.",
                state.archives.len()
            ),
            confirm: "Delete all".into(),
        },
    }
}

fn cell(line: &Line, changed: bool) -> Cell {
    let mut text: String = line.text.chars().take(MAX_COLS).collect();
    let cut = text.len() < line.text.len();
    if cut {
        text.push('…');
    }
    Cell {
        line: u32::try_from(line.number).unwrap_or(u32::MAX),
        text,
        changed,
        cut,
    }
}

/// One file's rows; `left` is how many more may be drawn.
fn rows(
    id: &str,
    diff: Option<&Diff>,
    open: &HashSet<usize>,
    left: &mut usize,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> gpui::Div {
    let out = div().flex().flex_col();
    let note = |text: String| div().p(Space::sm()).text_color(t.text_muted()).child(text);
    let text = match diff {
        None => return out.child(note("Loading...".into())),
        Some(Err(e)) => return out.child(note(e.clone())),
        Some(Ok(FileDiff::Binary)) => {
            return out.child(note("Binary file, no text to compare".into()))
        }
        Some(Ok(FileDiff::TooLarge)) => {
            return out.child(note("The file is too large to compare".into()))
        }
        Some(Ok(FileDiff::Text(text))) => text,
    };
    let rows = text.rows(open);
    let hidden = rows.len().saturating_sub(*left);
    let drawn = rows.iter().take(*left).map(|r| match r {
        Row::Pair { old, new, changed } => {
            let side = |line: &Option<Line>| line.as_ref().map(|l| cell(l, *changed));
            row(t, &(side(old), side(new))).into_any_element()
        }
        Row::Fold { id: fold, lines } => action_button(
            t,
            SharedString::from(format!("edit-fold-{id}-{fold}")),
            format!("Show {lines} unchanged lines"),
            Action::ToggleFold(id.into(), *fold),
            cx,
        )
        .into_any_element(),
    });
    let out = out.children(drawn);
    *left = left.saturating_sub(rows.len());
    out.when(rows.is_empty(), |el| el.child(note("Empty file".into())))
        .when(hidden > 0, |el| {
            el.child(note(format!("{hidden} more rows not shown")))
        })
}

pub(super) fn render(state: &EditReview, t: Theme, cx: &mut Context<ArvineView>) -> AnyElement {
    let bar = || {
        div()
            .flex()
            .items_center()
            .gap(Space::sm())
            .p(Space::sm())
            .border_b_1()
            .border_color(t.border())
    };
    let text = |text: String| div().flex_1().min_w(px(0.)).child(text);
    let status = state.status();
    let mut out = div()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex()
        .flex_col()
        .children(
            status
                .iter()
                .map(|s| div().px(Space::sm()).child(s.clone())),
        );
    if let Some(ask) = &state.ask {
        let q = question(ask, state);
        let compare = matches!(ask, Ask::Conflict(_));
        out = out.child(
            bar()
                .child(text(format!("{} {}", q.title, q.text)))
                .child(action_button(t, "ask-no", "Cancel", Action::Cancel, cx))
                .child(action_button(t, "ask-yes", q.confirm, Action::Confirm, cx))
                .when(compare, |el| {
                    let show = Action::Compare;
                    el.child(action_button(t, "ask-show", "Show difference", show, cx))
                }),
        );
    }

    let mut left = MAX_ROWS;
    let scroll = if state.review_all {
        "edit-diffs".to_string()
    } else {
        format!("edit-diff-{:?}", state.selected)
    };
    let mut body = div()
        .id(SharedString::from(scroll))
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .font_family("Consolas")
        .text_size(px(11.));
    if let Some(compare) = &state.compare {
        let target = &compare.target;
        let was = match target.act {
            Act::Accept => "what was shown",
            _ => "what this entry recorded",
        };
        let said = format!(
            "{}: left is {was}, right is what is on disk now.",
            target.name
        );
        let confirm = format!("{} anyway", target.act.label());
        out = out.child(
            bar()
                .child(text(said))
                .child(action_button(t, "cmp-no", "Close", Action::Cancel, cx))
                .child(action_button(t, "cmp-yes", confirm, Action::Confirm, cx)),
        );
        let diff = compare.diff.as_ref();
        body = body.child(rows(&target.id, diff, &compare.open, &mut left, t, cx));
        return out.child(body).into_any_element();
    }

    let shown = state.shown();
    if shown.is_empty() && status.is_empty() && state.tab == Tab::Pending {
        let empty = if state.pending.is_empty() {
            "All caught up"
        } else {
            "Pick a file to review"
        };
        out = out.child(div().p(Space::sm()).child(empty));
    }
    let closed = HashSet::new();
    for id in shown {
        let Some(file) = state.files().iter().find(|f| f.item.id == id) else {
            continue;
        };
        let current = state.review_all && state.selected.as_ref() == Some(&id);
        let select = SharedString::from(format!("edit-head-{id}"));
        let buttons = acts(state.tab).map(|act| {
            let button = SharedString::from(format!("edit-do-{act:?}-{id}"));
            action_button(t, button, act.label(), Action::Act(act, id.clone()), cx)
        });
        let buttons: Vec<_> = buttons.collect();
        let head = bar()
            .when(current, |el| el.bg(t.bg_header()))
            .child(
                action_button(t, select, file.path.clone(), Action::Select(id.clone()), cx)
                    .flex_1()
                    .min_w(px(0.)),
            )
            .children(buttons)
            .when(state.tab == Tab::History, |el| {
                el.child(format!("view only · was {:?}", file.item.state).to_lowercase())
            });
        let open = state.open_folds.get(&id).unwrap_or(&closed);
        body = body
            .child(head)
            .child(rows(&id, state.diff(&id), open, &mut left, t, cx));
    }
    out.child(body).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_say_what_happens_to_the_log() {
        let clear = Ask::Clear { pending: 3 };
        let mut state = EditReview::new(true, true);
        let kept = question(&clear, &state).text;
        assert!(kept.starts_with("3 pending file(s)") && kept.contains("moves to History"));
        state.keep_history = false;
        let lost = question(&clear, &state).text;
        assert!(lost.contains("are deleted"), "{lost}");
    }

    #[test]
    fn a_very_long_line_is_cut() {
        let line = Line {
            number: 7,
            text: "é".repeat(MAX_COLS + 1),
            marks: Vec::new(),
            end: arvine_mux::text_diff::LineEnd::Lf,
        };
        let cell = cell(&line, true);
        assert!(cell.cut && cell.changed && cell.line == 7);
        assert_eq!(cell.text.chars().count(), MAX_COLS + 1);
    }
}
