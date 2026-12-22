use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{
    canvas, div, point, prelude::*, px, rgba, Context, MouseButton, MouseDownEvent, PathBuilder,
};

use crate::gui::canvas::{agent_breakdown, ws_status, WsStatus};
use crate::gui::tooltips::tip;
use crate::gui::{feed_view, ArvineView};
use crate::palette::{build_palette_entries, filter_palette, MAX_VISIBLE_PALETTE_ITEMS};
use crate::terminal_input::AppShortcut;
use crate::theme::{warm_orange, warm_yellow, Radius, Space};

/// Top-left titlebar brand mark: literally the text `Ar`.
pub(super) fn render_arvine_mark(color: gpui::Rgba) -> gpui::AnyElement {
    div()
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(color)
        .child(crate::logo::APP_MARK)
        .into_any_element()
}

/// Detailed layered-glass vector icon for the bottom-bar View settings button.
pub(super) fn render_layered_glass_icon(
    primary: gpui::Rgba,
    muted: gpui::Rgba,
    size: f32,
) -> gpui::AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let s = f32::from(bounds.size.width) / 16.0;
            let p = |x: f32, y: f32| bounds.origin + point(px(x * s), px(y * s));

            // Top translucent glass diamond fill.
            let mut fill = PathBuilder::fill();
            fill.move_to(p(8.0, 1.8));
            fill.line_to(p(14.2, 5.4));
            fill.line_to(p(8.0, 9.0));
            fill.line_to(p(1.8, 5.4));
            fill.close();
            if let Ok(path) = fill.build() {
                window.paint_path(path, rgba(0xffffff38));
            }

            // Top diamond outline.
            let mut top = PathBuilder::stroke(px(1.35));
            top.move_to(p(8.0, 1.8));
            top.line_to(p(14.2, 5.4));
            top.line_to(p(8.0, 9.0));
            top.line_to(p(1.8, 5.4));
            top.close();
            if let Ok(path) = top.build() {
                window.paint_path(path, primary);
            }

            // Middle stacked glass layer.
            let mut mid = PathBuilder::stroke(px(1.35));
            mid.move_to(p(1.8, 8.7));
            mid.line_to(p(8.0, 12.2));
            mid.line_to(p(14.2, 8.7));
            if let Ok(path) = mid.build() {
                window.paint_path(path, primary);
            }

            // Bottom stacked glass layer (softer depth).
            let mut bot = PathBuilder::stroke(px(1.35));
            bot.move_to(p(1.8, 11.6));
            bot.line_to(p(8.0, 15.0));
            bot.line_to(p(14.2, 11.6));
            if let Ok(path) = bot.build() {
                window.paint_path(path, muted);
            }
        },
    )
    .flex_shrink_0()
    .size(px(size))
    .into_any_element()
}

/// Two-letter uppercase monogram derived from a workspace name (e.g. "hyperglass-gpui" -> "HG").
pub(super) fn workspace_initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = String::with_capacity(2);
    if words.len() >= 2 {
        if let Some(c) = words[0].chars().next() {
            out.push(c.to_ascii_uppercase());
        }
        if let Some(c) = words[1].chars().next() {
            out.push(c.to_ascii_uppercase());
        }
    } else if let Some(first) = words.first() {
        for c in first.chars().take(2) {
            out.push(c.to_ascii_uppercase());
        }
    }
    if out.is_empty() {
        "WS".to_string()
    } else {
        out
    }
}

impl ArvineView {
    pub(super) fn render_palette_overlay(
        &self,
        workspaces: &[Workspace],
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let all = build_palette_entries(workspaces);
        let filtered = filter_palette(&all, &self.palette_query);
        let total_matches = filtered.len();
        let matches: Vec<_> = filtered
            .into_iter()
            .take(MAX_VISIBLE_PALETTE_ITEMS)
            .cloned()
            .collect();
        let selected = self.palette_selected.min(matches.len().saturating_sub(1));
        let query_display = if self.palette_query.is_empty() {
            "Type a command, workspace, or pane...".to_string()
        } else {
            format!("{}█", self.palette_query)
        };

        div()
            .id("palette-backdrop")
            .occlude()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .bg(rgba(0x00000066))
            .flex()
            .justify_center()
            .pt(px(64.))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_palette = false;
                    this.palette_query.clear();
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("palette-card")
                    .w(px(580.))
                    .max_h(px(480.))
                    .bg(t.bg_floating())
                    .border_1()
                    .border_color(t.border_focus())
                    .rounded(Radius::lg())
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::sm())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .px(Space::md())
                            .py(Space::sm())
                            .rounded(Radius::md())
                            .bg(t.bg_base())
                            .border_1()
                            .border_color(t.border_focus())
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(Space::sm())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(Space::sm())
                                    .child(div().text_sm().text_color(t.text_muted()).child("⌕"))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(if self.palette_query.is_empty() {
                                                t.text_muted()
                                            } else {
                                                t.text_primary()
                                            })
                                            .child(query_display),
                                    ),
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
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(Radius::pill())
                                            .bg(t.bg_card())
                                            .border_1()
                                            .border_color(t.border())
                                            .text_size(px(10.))
                                            .text_color(t.text_muted())
                                            .child(format!("{total_matches}")),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(Radius::sm())
                                            .bg(t.bg_card())
                                            .border_1()
                                            .border_color(t.border())
                                            .font_family("Consolas")
                                            .text_size(px(10.))
                                            .text_color(t.text_muted())
                                            .child("Esc"),
                                    ),
                            ),
                    )
                    .child(div().h(px(1.)).w_full().bg(t.border()))
                    .child(
                        div()
                            .id("palette-list")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .when(matches.is_empty(), |el| {
                                el.child(
                                    div()
                                        .py(Space::md())
                                        .flex()
                                        .justify_center()
                                        .text_xs()
                                        .text_color(t.text_muted())
                                        .child("No matching commands, workspaces, or panes"),
                                )
                            })
                            .children(matches.into_iter().enumerate().map(|(idx, entry)| {
                                let is_sel = idx == selected;
                                let action = entry.action.clone();
                                div()
                                    .id(("palette-item", idx))
                                    .px(Space::md())
                                    .py(px(7.))
                                    .rounded(Radius::md())
                                    .bg(if is_sel {
                                        t.bg_card_active()
                                    } else {
                                        t.bg_card()
                                    })
                                    .border_1()
                                    .border_color(if is_sel {
                                        t.border_focus()
                                    } else {
                                        t.border()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.bg_card_active()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.execute_palette_action(action.clone(), window, cx);
                                        }),
                                    )
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(Space::sm())
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(Space::sm())
                                            .when(is_sel, |el| {
                                                el.child(
                                                    div()
                                                        .w(px(3.))
                                                        .h(px(22.))
                                                        .rounded(Radius::pill())
                                                        .bg(warm_orange(0xff)),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(t.text_primary())
                                                            .child(entry.title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(t.text_muted())
                                                            .child(entry.subtitle),
                                                    ),
                                            ),
                                    )
                                    .when_some(entry.shortcut, |el, sc| {
                                        el.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(Radius::sm())
                                                .bg(t.bg_base())
                                                .border_1()
                                                .border_color(t.border())
                                                .font_family("Consolas")
                                                .text_size(px(10.))
                                                .text_color(t.text_muted())
                                                .child(sc),
                                        )
                                    })
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_barn_drawer(
        &self,
        active_ws: Option<&Workspace>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let barn_ws_id = active_ws.map(|w| w.id);
        let entries: Vec<_> = active_ws
            .map(|w| w.barn.values().cloned().collect())
            .unwrap_or_default();
        let feed_rows = feed_view::parse_feed_entries(&entries);
        let feed_section = feed_view::render_feed_section(t, &feed_rows, self.feed_filter, cx);
        let nothing_visible = feed_section.is_none();

        div()
            .id("barn-scroll")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .p(Space::md())
            .flex()
            .flex_col()
            .gap(Space::sm())
            .text_xs()
            .child(
                div()
                    .pb(Space::xs())
                    .border_b_1()
                    .border_color(t.border())
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .child(div().text_sm().text_color(t.text_primary()).child("▦ Barn"))
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(Radius::pill())
                                    .bg(t.bg_card())
                                    .border_1()
                                    .border_color(t.border())
                                    .text_size(px(10.))
                                    .text_color(t.text_muted())
                                    .child(format!("{}", entries.len())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .when_some(barn_ws_id, |el, ws_id| {
                                el.when(!entries.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .id("barn-clear")
                                            .px(Space::sm())
                                            .py(px(2.))
                                            .rounded(Radius::sm())
                                            .bg(t.bg_card())
                                            .border_1()
                                            .border_color(t.border())
                                            .text_color(t.text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(t.bg_card_active())
                                                    .text_color(t.text_primary())
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    let mut mgr = this
                                                        .manager
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner());
                                                    let _ = mgr.barn_clear(ws_id);
                                                    drop(mgr);
                                                    cx.notify();
                                                }),
                                            )
                                            .child("Clear"),
                                    )
                                })
                            }),
                    ),
            )
            .when(nothing_visible, |el| {
                el.child(
                    div()
                        .p(Space::md())
                        .rounded(Radius::md())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.border())
                        .flex()
                        .flex_col()
                        .gap(Space::xs())
                        .child(div().text_color(t.text_primary()).child("Nothing here yet"))
                        .child(div().text_color(t.text_muted()).child(
                            "Agent tool hooks and workspace activity appear here automatically.",
                        ))
                        .child(
                            div()
                                .mt(px(2.))
                                .px(Space::sm())
                                .py(px(4.))
                                .rounded(Radius::sm())
                                .bg(t.bg_base())
                                .border_1()
                                .border_color(t.border())
                                .font_family("Consolas")
                                .text_color(t.text_secondary())
                                .child("arvine hook"),
                        ),
                )
            })
            .children(feed_section)
            .into_any_element()
    }

    pub(super) fn render_sidebar(
        &self,
        workspaces: &[Workspace],
        active_ws_id: Option<WorkspaceId>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        div()
            .w(px(236.))
            .flex_shrink_0()
            .h_full()
            .bg(t.bg_sidebar())
            .border_r_1()
            .border_color(t.border())
            .flex()
            .flex_col()
            .p(Space::sm())
            .gap(Space::xs())
            .child(
                div()
                    .px(Space::xs())
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(t.text_muted())
                    .child(format!("{} workspaces", workspaces.len()))
                    .child(
                        div()
                            .id("ws-new")
                            .px(Space::xs())
                            .rounded(Radius::sm())
                            .text_color(t.text_primary())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_card_active()))
                            .tooltip(tip(
                                t,
                                crate::shortcuts::tip(
                                    "New workspace",
                                    Some(AppShortcut::NewWorkspace),
                                ),
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.spawn_new_workspace(window, cx)
                                }),
                            )
                            .child("+"),
                    ),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .children(workspaces.iter().map(|ws| {
                        let ws_id = ws.id;
                        let ws_name = ws.name.clone();
                        let is_active = Some(ws_id) == active_ws_id;
                        let has_unread = ws.panes.values().any(|p| p.notification.is_some());
                        let branch = ws
                            .git
                            .as_ref()
                            .and_then(|g| g.branch.clone())
                            .or_else(|| ws.worktree_branch.clone());
                        let diff_label = ws.git.as_ref().and_then(|g| {
                            (g.insertions > 0 || g.deletions > 0)
                                .then(|| format!("+{} -{}", g.insertions, g.deletions))
                        });
                        let dot_color = if has_unread {
                            crate::theme::warm_orange(0xff)
                        } else if is_active {
                            t.text_primary()
                        } else {
                            t.text_muted()
                        };

                        div()
                            .px(Space::sm())
                            .py(px(6.))
                            .rounded(Radius::sm())
                            .bg(if is_active {
                                t.bg_card_active()
                            } else {
                                t.bg_card()
                            })
                            .border_1()
                            .border_color(if has_unread {
                                t.notify()
                            } else if is_active {
                                t.border_focus()
                            } else {
                                t.border()
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    let mut mgr =
                                        this.manager.lock().unwrap_or_else(|e| e.into_inner());
                                    let _ = mgr.select_workspace(ws_id);
                                    drop(mgr);
                                    this.rename_edit = None;
                                    if ev.click_count >= 2 {
                                        this.begin_rename(ws_id, &ws_name);
                                    }
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }),
                            )
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(Space::xs())
                            .text_xs()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .w(px(6.))
                                            .h(px(6.))
                                            .flex_shrink_0()
                                            .rounded(Radius::pill())
                                            .bg(dot_color),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_color(t.text_primary())
                                                    .child(self.sidebar_label(ws_id, &ws.name)),
                                            )
                                            .when_some(agent_breakdown(ws), |el, agents| {
                                                el.child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .text_color(t.text_muted())
                                                        .child(agents),
                                                )
                                            }),
                                    )
                                    .when(is_active, |el| {
                                        el.when_some(branch, |el, b| {
                                            el.child(div().text_color(t.text_muted()).child(b))
                                        })
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(Space::xs())
                                    .when_some(diff_label, |el, diff| {
                                        el.child(
                                            div()
                                                .text_color(t.diff_add())
                                                .cursor_pointer()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.open_overview_page(
                                                            crate::gui::overview::OverviewPage::Diff,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                                .child(diff),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(("ws-close", ws_id))
                                            .px(px(3.))
                                            .text_color(t.text_muted())
                                            .cursor_pointer()
                                            .tooltip(tip(t, "Close workspace".to_string()))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.close_workspace_by_id(ws_id, window, cx);
                                                }),
                                            )
                                            .child("x"),
                                    ),
                            )
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_compact_sidebar(
        &self,
        workspaces: &[Workspace],
        active_ws_id: Option<WorkspaceId>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let in_review = self.workspaces_in_review();
        div()
            .w(px(48.))
            .flex_shrink_0()
            .h_full()
            .bg(t.bg_sidebar())
            .border_r_1()
            .border_color(t.border())
            .flex()
            .flex_col()
            .items_center()
            .py(Space::sm())
            .gap(Space::xs())
            .child(
                div()
                    .id("compact-sidebar-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .children(workspaces.iter().map(|ws| {
                        let ws_id = ws.id;
                        let is_active = Some(ws_id) == active_ws_id;
                        let has_unread = ws.panes.values().any(|p| p.notification.is_some());
                        let has_agent = ws.panes.values().any(|p| p.agent.is_some());
                        let is_worktree = ws.worktree_branch.is_some();
                        let status = ws_status(
                            has_unread,
                            in_review.contains(&ws_id),
                            self.is_streaming(ws),
                        );
                        let initials = workspace_initials(&ws.name);
                        let micro_badge = has_agent.then_some("✦");
                        let branch = ws
                            .git
                            .as_ref()
                            .and_then(|g| g.branch.clone())
                            .or_else(|| ws.worktree_branch.clone());
                        let mut tip_text = ws.name.clone();
                        if let Some(b) = branch {
                            tip_text.push_str(&format!(" · {b}"));
                        }
                        if let Some(g) = ws.git.as_ref() {
                            if g.insertions > 0 || g.deletions > 0 {
                                tip_text
                                    .push_str(&format!(" (+{} -{})", g.insertions, g.deletions));
                            }
                        }
                        if let Some(agents) = agent_breakdown(ws) {
                            tip_text.push_str(&format!(" · {agents}"));
                        }
                        match status {
                            WsStatus::Review => tip_text.push_str(" · review pending"),
                            WsStatus::Streaming => tip_text.push_str(" · streaming"),
                            WsStatus::Unread | WsStatus::Idle => {}
                        }

                        div()
                            .id(("ws-compact", ws_id))
                            .relative()
                            .w(px(32.))
                            .h(px(32.))
                            .rounded(Radius::sm())
                            .bg(if is_active {
                                t.bg_card_active()
                            } else {
                                t.bg_card()
                            })
                            .border_1()
                            .border_color(match status {
                                WsStatus::Unread => t.notify(),
                                WsStatus::Review => warm_orange(0xff),
                                WsStatus::Streaming => warm_yellow(0xff),
                                WsStatus::Idle if is_active => t.border_focus(),
                                WsStatus::Idle => t.border(),
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family("Consolas")
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(if is_active {
                                t.text_primary()
                            } else {
                                t.text_secondary()
                            })
                            .cursor_pointer()
                            .tooltip(tip(t, tip_text))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    let mut mgr =
                                        this.manager.lock().unwrap_or_else(|e| e.into_inner());
                                    let _ = mgr.select_workspace(ws_id);
                                    drop(mgr);
                                    this.rename_edit = None;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }),
                            )
                            .child(initials)
                            .when_some(micro_badge, |el, badge| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom(px(1.))
                                        .right(px(2.))
                                        .text_color(t.text_muted())
                                        .text_size(px(9.))
                                        .line_height(px(9.))
                                        .child(badge),
                                )
                            })
                            .when(is_worktree, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom(px(2.))
                                        .left(px(2.))
                                        .w(px(5.))
                                        .h(px(5.))
                                        .rounded(Radius::pill())
                                        .bg(t.diff_add()),
                                )
                            })
                            .when(has_unread, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .top(px(-2.))
                                        .right(px(-2.))
                                        .w(px(7.))
                                        .h(px(7.))
                                        .rounded(Radius::pill())
                                        .bg(crate::theme::warm_orange(0xff)),
                                )
                            })
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::workspace_initials;

    #[test]
    fn workspace_initials_derives_two_letter_monograms() {
        assert_eq!(workspace_initials("hyperglass-gpui"), "HG");
        assert_eq!(workspace_initials("arvine"), "AR");
        assert_eq!(workspace_initials("workspace-2"), "W2");
        assert_eq!(workspace_initials("api_worker/main"), "AW");
        assert_eq!(workspace_initials("---"), "WS");
    }
}
