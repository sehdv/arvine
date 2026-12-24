//! Pane header bar: status dot, title, badges and the pane action buttons.
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId};
use gpui::{div, prelude::*, px, Context, MouseButton, MouseDownEvent, Rgba};

use super::icons;
use super::overview::OverviewPage;
use super::tooltips;
use super::ArvineView;
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space};

pub(super) const HEADER_PX: f32 = 30.0;

pub(super) struct HeaderInfo {
    pub title: String,
    pub agent_label: String,
    pub dot_color: Rgba,
    pub scrollback: usize,
    pub is_zoomed: bool,
    pub diff: Option<(usize, usize)>,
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
                    .when(scrollback > 0, |el| {
                        el.child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(Radius::pill())
                                .bg(t.bg_card_active())
                                .border_1()
                                .border_color(t.border_focus())
                                .text_color(t.text_primary())
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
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
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    // Another pane's close button can move under the pointer.
                                    if ev.click_count > 1 {
                                        return cx.stop_propagation();
                                    }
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
    /// A close reflows the panes and can put another close button under the pointer.
    #[test]
    fn only_the_headers_close_button_ignores_a_repeated_click() {
        let source: String = include_str!("pane_header.rs")
            .split("mod tests")
            .next()
            .unwrap_or_default()
            .lines()
            .map(|l| l.split("//").next().unwrap_or_default())
            .flat_map(str::split_whitespace)
            .collect();
        let button = |id: &str| {
            source
                .split_once(&format!("(\"{id}\",pid)"))
                .and_then(|(_, rest)| rest.split_once("icons::icon("))
                .map(|(button, _)| button)
                .unwrap_or_default()
        };
        let close = button("pane-close");
        // A repeated click is still swallowed, or it would reach the pane under the header.
        let guarded = "cx.listener(move|this,ev:&MouseDownEvent,window,cx|{\
            ifev.click_count>1{returncx.stop_propagation();}\
            cx.stop_propagation();\
            this.close_pane_or_workspace(ws_id,pid,window,cx);}";
        assert!(close.contains(guarded), "{close}");
        assert_eq!(source.matches("close_pane_or_workspace(").count(), 1);
        for id in ["pane-zoom", "pane-splitr", "pane-splitd"] {
            let other = button(id);
            assert!(other.contains("cx.stop_propagation();"), "{id}: {other}");
            assert!(!other.contains("click_count"), "{id}: {other}");
        }
    }
}
