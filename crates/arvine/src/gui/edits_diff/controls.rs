//! The small parts of the tool line and of a file's row in review-all.

use gpui::{div, prelude::*, px, AnyElement, Context, Div, MouseButton, SharedString, Stateful};

use super::{status_lines, title, Section, ROW};
use crate::edit_review::{Act, Action, EditReview, File};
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
