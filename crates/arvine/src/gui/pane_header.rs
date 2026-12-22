//! Pane header bar: status dot, title, badges and the pane action buttons.
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId};
use arvine_pty::{CellColor, ScreenSnapshot};
use gpui::{div, prelude::*, px, rgba, Context, MouseButton, Rgba};

use super::tooltips;
use super::ArvineView;
use crate::terminal_input::{insert_cursor_marker, AppShortcut};
use crate::theme::{Radius, Space};

pub(super) struct HeaderInfo {
    pub title: String,
    pub agent_label: String,
    pub dot_color: Rgba,
    pub scrollback: usize,
    pub unread_mail: usize,
    pub is_zoomed: bool,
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
            unread_mail,
            is_zoomed,
        } = info;
        div()
            .h(px(30.))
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
                    .flex()
                    .flex_row()
                    .gap(Space::sm())
                    .items_center()
                    .child(
                        div()
                            .w(px(6.))
                            .h(px(6.))
                            .rounded(Radius::pill())
                            .bg(dot_color),
                    )
                    .child(div().text_color(t.text_primary()).child(title))
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(Radius::sm())
                            .bg(t.bg_card_active())
                            .text_color(t.text_secondary())
                            .child(agent_label),
                    )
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
                    })
                    .when(unread_mail > 0, |el| {
                        el.child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(Radius::pill())
                                .bg(crate::theme::warm_orange(0xff))
                                .text_color(t.bg_base())
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.ack_all_pane_mail(ws_id, pid, cx);
                                    }),
                                )
                                .child(format!("mail:{unread_mail} · ack")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(Space::xs())
                    .text_color(t.text_muted())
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
                            .child(if is_zoomed { "[-]" } else { "[+]" }),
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
                            .child("|"),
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
                            .child("-"),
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
                            .child("x"),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_terminal_rows(
        &self,
        pid: PaneId,
        snap: Option<&ScreenSnapshot>,
        is_focused: bool,
    ) -> Vec<gpui::AnyElement> {
        let t = self.theme;
        let Some(s) = snap else {
            return Vec::new();
        };
        let scrollback = s.scrollback_offset;
        let cursor_row = s.cursor_row as usize;
        let cursor_col = s.cursor_col as usize;
        s.styled_lines
            .iter()
            .enumerate()
            .map(|(row_idx, spans)| {
                if let Some(el) = s
                    .lines
                    .get(row_idx)
                    .and_then(|l| self.mouse.row_override(pid, row_idx, l, &t))
                {
                    return el;
                }
                if is_focused && scrollback == 0 && row_idx == cursor_row {
                    let plain = s.lines.get(row_idx).map(String::as_str).unwrap_or_default();
                    return div()
                        .whitespace_nowrap()
                        .text_color(t.text_primary())
                        .child(insert_cursor_marker(plain, cursor_col))
                        .into_any_element();
                }
                if spans.is_empty() {
                    return div().h(px(15.)).into_any_element();
                }
                div()
                    .flex()
                    .flex_row()
                    .whitespace_nowrap()
                    .children(spans.iter().map(|sp| {
                        let default_fg = t.text_primary();
                        let default_bg = rgba(0x00000000);
                        let mut fg = cell_color_to_rgba(sp.fg, default_fg);
                        let mut bg = cell_color_to_rgba(sp.bg, default_bg);
                        if sp.inverse {
                            let next_bg = fg;
                            let next_fg = if bg == default_bg { t.bg_base() } else { bg };
                            fg = next_fg;
                            bg = next_bg;
                        }
                        if sp.dim {
                            fg = t.text_muted();
                        }
                        let mut el = div().whitespace_nowrap().text_color(fg);
                        if bg != default_bg {
                            el = el.bg(bg);
                        }
                        if sp.bold {
                            el = el.font_weight(gpui::FontWeight::BOLD);
                        }
                        if sp.italic {
                            el = el.italic();
                        }
                        if sp.underline {
                            el = el.underline();
                        }
                        el.child(sp.text.clone())
                    }))
                    .into_any_element()
            })
            .collect()
    }
}

fn cell_color_to_rgba(color: CellColor, fallback: Rgba) -> Rgba {
    match color {
        CellColor::Default => fallback,
        CellColor::Rgb(r, g, b) => {
            rgba(((u32::from(r)) << 24) | ((u32::from(g)) << 16) | ((u32::from(b)) << 8) | 0xff)
        }
    }
}
