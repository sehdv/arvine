//! Pane header bar: status dot, title, badges and the pane action buttons.
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId};
use gpui::{div, prelude::*, px, Context, Div, MouseButton, Rgba};

use super::icons;
use super::overview::OverviewPage;
use super::tooltips;
use super::ArvineView;
use crate::selection::Selection;
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space, Theme};

pub(super) const HEADER_PX: f32 = 30.0;

pub(super) struct HeaderInfo {
    pub title: String,
    pub agent_label: String,
    pub dot_color: Rgba,
    pub scrollback: usize,
    pub is_zoomed: bool,
    pub diff: Option<(usize, usize)>,
}

/// Whether output waits behind marked text: the newest generation is past the shown picture's.
fn paused(
    pid: PaneId,
    selection: Option<(PaneId, Selection)>,
    shown: Option<u64>,
    newest: Option<u64>,
) -> bool {
    selection.is_some_and(|(p, s)| p == pid && !s.caret)
        && shown
            .zip(newest)
            .is_some_and(|(shown, newest)| newest > shown)
}

fn pill(t: Theme) -> Div {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(Radius::pill())
        .bg(t.bg_card_active())
        .border_1()
        .border_color(t.border_focus())
        .text_color(t.text_primary())
        .cursor_pointer()
}

impl ArvineView {
    pub(super) fn render_pane_header(
        &self,
        ws_id: WorkspaceId,
        pid: PaneId,
        info: HeaderInfo,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let HeaderInfo {
            title,
            agent_label,
            dot_color,
            scrollback,
            is_zoomed,
            diff,
        } = info;
        let paused = paused(
            pid,
            self.mouse.selection,
            self.cached_snapshots.get(&pid).map(|(g, _)| *g),
            self.last_pty_gens.get(&pid).copied(),
        );
        div()
            .h(px(HEADER_PX))
            .px(Space::sm())
            .bg(t.bg_header())
            .border_b_1()
            .border_color(t.border())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .text_xs()
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .gap(Space::sm())
                    .items_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(6.))
                            .h(px(6.))
                            .rounded(Radius::pill())
                            .bg(dot_color),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_color(t.text_primary())
                            .child(title),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(Radius::sm())
                            .bg(t.bg_card_active())
                            .text_color(t.text_secondary())
                            .child(agent_label),
                    )
                    .when_some(diff, |el, (added, removed)| {
                        el.child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(Space::xs())
                                .font_family("Consolas")
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        // The page shows the focused pane's folder.
                                        let mut mgr =
                                            this.manager.lock().unwrap_or_else(|e| e.into_inner());
                                        let shown = mgr
                                            .workspace(ws_id)
                                            .is_some_and(|ws| ws.active_pane == pid);
                                        let _ = mgr.focus_pane(ws_id, pid);
                                        drop(mgr);
                                        window.focus(&this.focus_handle, cx);
                                        this.show_overview_page(OverviewPage::Diff, shown, cx);
                                    }),
                                )
                                .when(added > 0, |el| {
                                    el.child(
                                        div().text_color(t.diff_add()).child(format!("+{added}")),
                                    )
                                })
                                .when(removed > 0, |el| {
                                    el.child(
                                        div().text_color(t.diff_del()).child(format!("-{removed}")),
                                    )
                                }),
                        )
                    })
                    .when(paused, |el| {
                        el.child(
                            pill(t)
                                .id(("pane-paused", pid))
                                .tooltip(tooltips::tip(
                                    t,
                                    "Text is selected. Copy it or press a key to go on."
                                        .to_string(),
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.mouse.selection = None;
                                        cx.notify();
                                    }),
                                )
                                .child("Paused"),
                        )
                    })
                    .when(scrollback > 0, |el| {
                        el.child(
                            pill(t)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        // A held picture would not move.
                                        this.mouse.selection = None;
                                        let ptys =
                                            this.ptys.lock().unwrap_or_else(|e| e.into_inner());
                                        if let Some(s) = ptys.get(&pid) {
                                            s.scroll_to_bottom();
                                        }
                                        cx.notify();
                                    }),
                                )
                                .child(format!("↑{scrollback} · live")),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(Space::xs())
                    .child(
                        div()
                            .id(("pane-zoom", pid))
                            .px(Space::xs())
                            .cursor_pointer()
                            .tooltip(tooltips::tip(
                                t,
                                crate::shortcuts::tip(
                                    if is_zoomed {
                                        "Restore pane"
                                    } else {
                                        "Zoom pane"
                                    },
                                    Some(AppShortcut::ToggleZoom),
                                ),
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    let mut mgr =
                                        this.manager.lock().unwrap_or_else(|e| e.into_inner());
                                    let _ = mgr.focus_pane(ws_id, pid);
                                    drop(mgr);
                                    this.toggle_zoom(cx);
                                    window.focus(&this.focus_handle, cx);
                                }),
                            )
                            .child(icons::icon(icons::ZOOM, 12., t.icon())),
                    )
                    .child(
                        div()
                            .id(("pane-splitr", pid))
                            .px(Space::xs())
                            .cursor_pointer()
                            .tooltip(tooltips::tip(
                                t,
                                crate::shortcuts::tip("Split right", Some(AppShortcut::SplitRight)),
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.split_pane_by_id(
                                        ws_id,
                                        pid,
                                        SplitAxis::Horizontal,
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(icons::icon(icons::SPLIT_RIGHT, 12., t.icon())),
                    )
                    .child(
                        div()
                            .id(("pane-splitd", pid))
                            .px(Space::xs())
                            .cursor_pointer()
                            .tooltip(tooltips::tip(
                                t,
                                crate::shortcuts::tip("Split down", Some(AppShortcut::SplitDown)),
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.split_pane_by_id(
                                        ws_id,
                                        pid,
                                        SplitAxis::Vertical,
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(icons::icon(icons::SPLIT_DOWN, 12., t.icon())),
                    )
                    .child(
                        div()
                            .id(("pane-close", pid))
                            .px(Space::xs())
                            .cursor_pointer()
                            .tooltip(tooltips::tip(
                                t,
                                crate::shortcuts::tip("Close pane", Some(AppShortcut::ClosePane)),
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_pane_or_workspace(ws_id, pid, window, cx);
                                }),
                            )
                            .child(icons::icon(icons::CLOSE, 12., t.icon())),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::Pos;

    #[test]
    fn only_new_output_behind_marked_text_pauses_its_pane() {
        let at = Pos { row: 3, col: 4 };
        let caret = Some((1, Selection::caret(at)));
        let here = Some((1, Selection::span(Pos { row: 0, col: 0 }, at)));
        let other = Some((2, Selection::span(Pos { row: 0, col: 0 }, at)));
        // shown generation, newest generation, whether marked text here pauses
        let generations = [
            (Some(5), Some(4), false),
            (Some(5), Some(5), false),
            (Some(5), Some(6), true),
            (Some(0), Some(u64::MAX), true),
            (None, Some(6), false),
            (Some(5), None, false),
            (None, None, false),
        ];
        for (shown, newest, waits) in generations {
            let cases = [
                ("no selection", None, false),
                ("caret", caret, false),
                ("mark here", here, waits),
                ("mark in another pane", other, false),
            ];
            for (name, selection, expected) in cases {
                assert_eq!(
                    paused(1, selection, shown, newest),
                    expected,
                    "{name}, shown {shown:?}, newest {newest:?}"
                );
            }
        }
    }
}
