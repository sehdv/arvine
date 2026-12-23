//! The Code Peek workspace: held reviews on the left, the selected file OLD | NEW on the
//! right. Paths and contents are untrusted and only ever drawn as text.

use arvine_mux::review::{FileVerdict, PendingReview, ReviewKind};
use gpui::{
    div, prelude::*, px, rgba, AnyElement, Context, FontWeight, MouseButton, SharedString, Window,
};

use super::code_peek::{Action, CodePeekState};
use super::code_peek_diff::{Cell, Change, FileView, Row};
use super::edits::PeekView;
use super::panels::{sidebar_card, sidebar_tile};
use super::sheen::sheen;
use super::tooltips::tip;
use super::ArvineView;
use super::{edits_diff, edits_rail, icons, pr_list};
use crate::theme::{Radius, Space, Theme};

const RAIL_W_PX: f32 = 384.0;

pub(super) fn button(
    t: Theme,
    id: impl Into<gpui::ElementId>,
    label: impl IntoElement,
    press: impl Fn(&mut ArvineView, &mut Window, &mut Context<ArvineView>) + 'static,
    cx: &mut Context<ArvineView>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(Space::xs())
        .rounded(Radius::sm())
        .cursor_pointer()
        .hover(move |s| s.bg(t.bg_header()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, window, cx| {
                cx.stop_propagation();
                press(view, window, cx);
            }),
        )
        .child(label)
}

/// What a button of the PR view does.
fn act(action: Action) -> impl Fn(&mut ArvineView, &mut Window, &mut Context<ArvineView>) {
    move |view, window, cx| view.on_peek_action(action.clone(), window, cx)
}

/// The rail's first line: title and the Edits | PR switch.
fn view_switch(shown: PeekView, t: Theme, cx: &mut Context<ArvineView>) -> gpui::Div {
    let edits = button(
        t,
        "peek-edits",
        "Edits",
        |view, _, cx| view.open_edits(cx),
        cx,
    );
    let pr = button(t, "peek-pr", "PR", |view, _, cx| view.open_held(cx), cx);
    let buttons = [(edits, PeekView::Edits), (pr, PeekView::Pr)];
    let parts = buttons.map(|(el, view)| {
        el.px(Space::md())
            .py(px(2.))
            .rounded(Radius::pill())
            .text_color(t.text_muted())
            .when(view == shown, |el| {
                el.bg(t.bg_card_active()).text_color(t.text_primary())
            })
    });
    let switch = div()
        .flex()
        .gap(px(2.))
        .p(px(2.))
        .rounded(Radius::pill())
        .border_1()
        .border_color(t.border())
        .bg(t.bg_card())
        .children(parts);
    let title = div().text_sm().font_weight(FontWeight::SEMIBOLD);
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .px(Space::md())
        .pt(Space::md())
        .pb(Space::sm())
        .child(title.child("Code Peek"))
        .child(switch)
}

fn side(t: Theme, cell: Option<&Cell>, tint: (gpui::Rgba, gpui::Rgba)) -> gpui::Div {
    let (bg, fg) = match cell {
        Some(c) if c.changed => tint,
        _ => (rgba(0x00000000), t.text_secondary()),
    };
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .gap(Space::sm())
        .bg(bg)
        .child(
            div()
                .flex_shrink_0()
                .w(px(40.))
                .text_color(t.text_muted())
                .children(cell.map(|c| c.line.to_string())),
        )
        // No `whitespace_nowrap`: long lines wrap, and the row grows for both sides.
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_color(fg)
                .children(cell.map(|c| c.text.clone())),
        )
}

pub(super) fn row(t: Theme, (old, new): &Row) -> gpui::Div {
    div()
        .flex()
        .gap(Space::sm())
        .child(side(t, old.as_ref(), (t.diff_del_bg(), t.diff_del())))
        .child(side(t, new.as_ref(), (t.diff_add_bg(), t.diff_add())))
}

fn status(file: Option<&FileView>) -> &'static str {
    match file.map(|f| f.change) {
        Some(Change::Added) => "added",
        Some(Change::Modified) => "modified",
        Some(Change::Deleted) => "deleted",
        Some(Change::Renamed) => "renamed",
        None => "",
    }
}

/// One review's header and, for the shown one, its files. `active` is false while a pull request's
/// file is selected instead of a held one.
fn rail_review(
    state: &CodePeekState,
    review: &PendingReview,
    active: bool,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> AnyElement {
    let id = review.id;
    let shown = state.review_id == Some(id);
    let (decided, total) = review.progress();
    let kind = match review.kind {
        ReviewKind::GitCommit => "git commit",
        ReviewKind::GhPrMerge => "gh pr merge",
    };
    let header = div()
        .flex()
        .items_center()
        .gap(Space::xs())
        .px(Space::sm())
        .py(Space::xs())
        .child(
            div()
                .id(("peek-review", id))
                .flex_1()
                .min_w(px(0.))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, _, cx| view.open_review(id, cx)),
                )
                .child(format!("Review #{id} · {kind} · {decided}/{total}")),
        )
        .when(shown, |el| {
            el.child(button(
                t,
                "peek-all",
                "Accept all",
                act(Action::AcceptAll),
                cx,
            ))
        });
    let mut out = div().flex().flex_col().child(header);
    if !shown {
        return out.into_any_element();
    }
    let loaded = state.diff.as_ref().and_then(|d| d.as_ref().ok());
    for (i, file) in review.files.iter().enumerate() {
        let path = file.path.clone();
        let (mark, color) = match review.verdicts.get(&path) {
            Some(FileVerdict::Approved) => (icons::CHECK, t.diff_add()),
            Some(FileVerdict::Denied { .. }) => (icons::CLOSE, t.diff_del()),
            None => (icons::DOT, t.icon()),
        };
        let selected = active && state.selected.as_ref() == Some(&path);
        let name: SharedString = path.clone().into();
        out = out.child(
            div()
                .flex()
                .items_center()
                .gap(Space::xs())
                .px(Space::sm())
                .when(selected, |el| el.bg(t.bg_header()))
                .child(icons::icon(mark, 12., color))
                .child(icons::file_icon(t, &path))
                .child(
                    button(
                        t,
                        ("peek-file", i),
                        name,
                        act(Action::Select(path.clone())),
                        cx,
                    )
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap(),
                )
                .child(
                    div()
                        .text_color(t.text_muted())
                        .child(status(loaded.and_then(|l| l.files.get(&path)))),
                )
                .child(button(
                    t,
                    ("peek-ok", i),
                    icons::icon(icons::CHECK, 12., t.diff_add()),
                    act(Action::Approve(path.clone())),
                    cx,
                ))
                .child(button(
                    t,
                    ("peek-no", i),
                    icons::icon(icons::CLOSE, 12., t.diff_del()),
                    act(Action::Deny(path)),
                    cx,
                )),
        );
    }
    out.into_any_element()
}

/// The selected file, or why there is nothing to compare.
fn compare(
    state: &CodePeekState,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> gpui::Stateful<gpui::Div> {
    let body = div()
        .id(SharedString::from(format!(
            "peek-diff-{:?}-{:?}",
            state.review_id, state.selected
        )))
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .font_family("Consolas")
        .text_size(px(11.));
    let note = |text: String| div().p(Space::sm()).text_color(t.text_muted()).child(text);
    // Entries that stand for a command whose files are unknown, unless a file has that name.
    let real = |p: &str| {
        let loaded = state.diff.as_ref().and_then(|d| d.as_ref().ok());
        loaded.is_some_and(|l| l.files.contains_key(p))
    };
    let unknown = match state.selected.as_deref().filter(|p| !real(p)) {
        Some("(interactive)") => Some(
            "Interactive commit: what it takes is only chosen while it runs, so there is \
             nothing to compare.",
        ),
        Some("(no file list)") => Some(
            "The files of this merge could not be listed, so there is nothing to compare. \
             Check the pull request before approving.",
        ),
        _ => None,
    };
    if let Some(text) = unknown {
        return body.child(note(text.into()));
    }
    let loaded = match &state.diff {
        None => return body.child(note("Loading...".into())),
        Some(Err(e)) => {
            let retry = button(t, "peek-retry", "Retry", act(Action::Retry), cx);
            return body.child(note(e.clone())).child(div().flex().child(retry));
        }
        Some(Ok(loaded)) => loaded,
    };
    let file = state.selected.as_ref().and_then(|p| loaded.files.get(p));
    let Some(file) = file else {
        return body.child(note(
            "No preview: the diff has no change for this path".into(),
        ));
    };
    body.when(loaded.partial, |el| {
        el.child(note(
            "Partial context: the PR is not available locally, so only the lines around each \
             change are shown."
                .into(),
        ))
    })
    .when(file.binary, |el| {
        el.child(note("Binary file, no text to compare".into()))
    })
    .children(file.notes.iter().map(|n| note(n.clone())))
    .children(file.rows.iter().map(|r| row(t, r)))
    .when(file.hidden > 0, |el| {
        el.child(note(format!("{} more rows not shown", file.hidden)))
    })
}

impl ArvineView {
    pub(super) fn render_code_peek(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.wiring.edits.view == PeekView::Pr {
            self.sync_prs(cx);
        }
        let t = self.theme;
        let state = &self.wiring.code_peek;
        let reviews: Vec<PendingReview> = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.reviews().cloned().collect()
        };
        let shown = reviews.iter().any(|r| state.review_id == Some(r.id));
        let rail = div()
            .w(px(RAIL_W_PX))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(t.bg_sidebar())
            .border_r_1()
            .border_color(t.border())
            .child(sheen(px(0.), t.light))
            .child(view_switch(self.wiring.edits.view, t, cx));
        let page = |rail: gpui::Div, right: AnyElement| {
            div()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex()
                .bg(t.bg_pane())
                .text_xs()
                // GPUI text defaults to black; names, buttons and notes inherit this.
                .text_color(t.text_primary())
                .child(rail)
                .child(right)
                .into_any_element()
        };
        if self.wiring.edits.view == PeekView::Edits {
            let edits = &self.wiring.edits;
            let rail = rail
                .child(edits_rail::render(&edits.review, &edits.scroll, t, cx))
                .children(self.render_file_menu(cx));
            return page(rail, edits_diff::render(&edits.review, t, cx));
        }
        let prs = &self.wiring.pr_list;
        let pr_file = prs.selected.is_some();
        let held = reviews.iter();
        let held = held.map(|r| rail_review(state, r, !pr_file, t, cx));
        let held: Vec<_> = held.collect();
        let none = div().px(Space::md()).text_color(t.text_muted());
        let rail = rail
            .child(pr_list::heading(t, "Pull requests"))
            .child(pr_list::render(prs, !held.is_empty(), t, cx))
            .child(pr_list::heading(t, "Held commits and merges"))
            .when(held.is_empty(), |el| {
                el.child(none.flex_shrink_0().child("No held reviews."))
            })
            .when(!held.is_empty(), |el| {
                el.child(
                    div()
                        .id("peek-rail")
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .children(held),
                )
            });
        let reason = state.reason.as_ref().map(|(path, text)| {
            div()
                .flex()
                .gap(Space::sm())
                .p(Space::sm())
                .border_b_1()
                .border_color(t.border_focus())
                .child(format!("Why deny {path}? {text}_"))
                .child(button(
                    t,
                    "peek-send",
                    "Deny",
                    act(Action::SubmitReason),
                    cx,
                ))
                .child(button(
                    t,
                    "peek-cancel",
                    "Cancel",
                    act(Action::CancelReason),
                    cx,
                ))
        });
        let title = |text| div().flex_1().px(Space::sm()).child(text);
        let right = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .children(
                state
                    .status
                    .clone()
                    .map(|s| div().px(Space::sm()).text_color(t.text_muted()).child(s)),
            )
            // Whatever is below: it owns the keyboard.
            .children(reason)
            .map(|el| {
                if pr_file {
                    return el.child(edits_diff::Pane(cx.entity()));
                }
                if !shown {
                    let text = "Only the files a pull request changes are listed.";
                    return el.child(edits_diff::nothing("Pick a file", text, t));
                }
                el.child(
                    div()
                        .flex()
                        .border_b_1()
                        .border_color(t.border())
                        .text_color(t.text_muted())
                        .child(title("OLD"))
                        .child(title("NEW")),
                )
                .child(compare(state, t, cx))
            });
        page(rail, right.into_any_element())
    }

    /// The workspace's sidebar button. It never carries a status ring or dot.
    pub(super) fn render_peek_entry(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = self.theme;
        let tab = &self.wiring.tab;
        if !tab.listed {
            return None;
        }
        let shown = tab.shown();
        let open = cx.listener(|this, _, _, cx| this.open_peek(cx));
        let pending = Some(self.pending_number()).filter(|n| *n > 0);
        let entry = if compact {
            div()
                .id("peek-tab")
                .relative()
                .size(px(32.))
                .flex_shrink_0()
                .rounded(Radius::sm())
                .bg(if shown {
                    t.bg_card_active()
                } else {
                    t.bg_card()
                })
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(tip(t, "Code Peek".to_string()))
                .on_mouse_down(MouseButton::Left, open)
                .child(icons::code_peek(20.))
                .children(pending.map(|n| {
                    div()
                        .absolute()
                        .bottom(px(0.))
                        .right(px(2.))
                        .text_size(px(9.))
                        .text_color(t.text_primary())
                        .child(n.to_string())
                }))
        } else {
            sidebar_card(t, shown)
                .id("peek-tab")
                .on_mouse_down(MouseButton::Left, open)
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(sidebar_tile(t).child(icons::code_peek(16.)))
                        .child("Code Peek"),
                )
                .children(pending.map(|n| {
                    div()
                        .text_color(t.text_muted())
                        .child(format!("{n} pending"))
                }))
                .child(
                    div()
                        .id("peek-tab-close")
                        .px(px(3.))
                        .text_color(t.text_muted())
                        .cursor_pointer()
                        .tooltip(tip(t, "Close Code Peek".to_string()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_peek_tab(cx);
                            }),
                        )
                        .child(icons::icon(icons::CLOSE, 12., t.icon())),
                )
        };
        Some(entry.into_any_element())
    }
}
