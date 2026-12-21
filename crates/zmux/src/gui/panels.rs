use gpui::{
    canvas, div, point, prelude::*, px, rgba, Context, MouseButton, MouseDownEvent, PathBuilder,
};
use zmux_mux::workspace::{Workspace, WorkspaceId};

use crate::gui::tooltips::tip;
use crate::gui::{feed_view, ZmuxView};
use crate::logo::{piece_colors, snapped_pieces};
use crate::palette::{build_palette_entries, filter_palette, MAX_VISIBLE_PALETTE_ITEMS};
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space};

/// Ribbon Z (titlebar brand glyph): three filled GPUI paths, bars in `bar`, diagonal in `diagonal`.
pub(super) fn render_zmux_mark(
    bar: gpui::Rgba,
    diagonal: gpui::Rgba,
    size: f32,
) -> gpui::AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let colors = piece_colors(bar, diagonal);
            for (piece, color) in snapped_pieces(f32::from(bounds.size.width))
                .into_iter()
                .zip(colors)
            {
                let mut b = PathBuilder::fill();
                for (i, &(x, y)) in piece.iter().enumerate() {
                    let at = bounds.origin + point(px(x), px(y));
                    if i == 0 {
                        b.move_to(at);
                    } else {
                        b.line_to(at);
                    }
                }
                b.close();
                if let Ok(path) = b.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .flex_shrink_0()
    .size(px(size))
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

impl ZmuxView {
    pub(super) fn render_palette_overlay(
        &self,
        workspaces: &[Workspace],
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let all = build_palette_entries(workspaces);
        let matches: Vec<_> = filter_palette(&all, &self.palette_query)
            .into_iter()
            .take(MAX_VISIBLE_PALETTE_ITEMS)
            .cloned()
            .collect();
        let selected = self.palette_selected.min(matches.len().saturating_sub(1));
        let query_display = if self.palette_query.is_empty() {
            "Type a command, workspace, or pane... (Esc to close)".to_string()
        } else {
            format!("{}█", self.palette_query)
        };

        div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .bg(rgba(0x00000088))
            .flex()
            .justify_center()
            .pt(px(72.))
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
                    .w(px(560.))
                    .max_h(px(460.))
                    .bg(t.bg_panel())
                    .border_1()
                    .border_color(t.border_focus())
                    .rounded(Radius::lg())
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::sm())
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
                            .bg(t.bg_card())
                            .border_1()
                            .border_color(t.border_focus())
                            .text_sm()
                            .text_color(if self.palette_query.is_empty() {
                                t.text_muted()
                            } else {
                                t.text_primary()
                            })
                            .child(query_display),
                    )
                    .child(
                        div()
                            .id("palette-list")
                            .flex_1()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(Space::xs())
                            .children(matches.into_iter().enumerate().map(|(idx, entry)| {
                                let is_sel = idx == selected;
                                let action = entry.action.clone();
                                div()
                                    .px(Space::md())
                                    .py(Space::sm())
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
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(t.text_primary())
                                                    .child(entry.title),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(t.text_muted())
                                                    .child(entry.subtitle),
                                            ),
                                    )
                                    .when_some(entry.shortcut, |el, sc| {
                                        el.child(
                                            div()
                                                .px(Space::xs())
                                                .py(px(2.))
                                                .rounded(Radius::sm())
                                                .bg(t.bg_base())
                                                .border_1()
                                                .border_color(t.border())
                                                .text_xs()
                                                .text_color(t.text_muted())
                                                .child(sc),
                                        )
                                    })
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Header X that closes the barn or diff drawer.
    fn drawer_close(&self, barn: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        div()
            .id(if barn { "barn-close" } else { "diff-close" })
            .px(Space::sm())
            .py(px(2.))
            .rounded(Radius::sm())
            .text_color(t.text_muted())
            .cursor_pointer()
            .hover(|s| s.bg(t.bg_card_active()).text_color(t.text_primary()))
            .tooltip(tip(t, "Close (Esc)".to_string()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if barn {
                        this.show_barn = false;
                    } else {
                        this.show_diff = false;
                    }
                    cx.notify();
                }),
            )
            .child("✕")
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
        let mail_section = active_ws.and_then(|w| self.render_mail_section(w, cx));

        div()
            .id("barn-scroll")
            .w(px(340.))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .bg(t.bg_panel())
            .border_l_1()
            .border_color(t.border())
            .p(Space::md())
            .flex()
            .flex_col()
            .gap(Space::sm())
            .text_xs()
            .child(
                div()
                    .pb(Space::xs())
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(t.text_primary())
                            .child(format!("Barn ({})", entries.len())),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .when_some(barn_ws_id, |el, ws_id| {
                                el.child(
                                    div()
                                        .px(Space::sm())
                                        .py(px(2.))
                                        .rounded(Radius::sm())
                                        .bg(t.bg_card())
                                        .border_1()
                                        .border_color(t.border())
                                        .text_color(t.text_muted())
                                        .cursor_pointer()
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
                            .child(self.drawer_close(true, cx)),
                    ),
            )
            .when(entries.is_empty(), |el| {
                el.child(
                    div()
                        .text_color(t.text_muted())
                        .child("Empty — agent hooks fill this as tools run (see `zmux hook`)."),
                )
            })
            .children(feed_section)
            .children(mail_section)
            .into_any_element()
    }

    pub(super) fn render_diff_drawer(
        &self,
        active_ws: Option<&Workspace>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let files = active_ws
            .and_then(|w| w.git.as_ref())
            .map(|g| g.files.clone())
            .unwrap_or_default();
        let diff_lines: Vec<String> = active_ws
            .and_then(|w| w.git.as_ref())
            .map(|g| {
                g.unified_diff
                    .lines()
                    .take(300)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        div()
            .id("diff-scroll")
            .w(px(380.))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .bg(t.bg_panel())
            .border_l_1()
            .border_color(t.border())
            .p(Space::md())
            .flex()
            .flex_col()
            .gap(Space::xs())
            .font_family("Consolas")
            .text_xs()
            .child(
                div()
                    .pb(Space::xs())
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(t.text_primary())
                            .child(format!("Git Diff ({} files)", files.len())),
                    )
                    .child(self.drawer_close(false, cx)),
            )
            .when(!files.is_empty(), |el| {
                el.child(
                    div()
                        .p(Space::sm())
                        .rounded(Radius::md())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.border())
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .children(files.into_iter().map(|f| {
                            div()
                                .flex()
                                .flex_row()
                                .justify_between()
                                .child(div().text_color(t.text_primary()).child(f.path))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(Space::xs())
                                        .child(
                                            div()
                                                .text_color(t.diff_add())
                                                .child(format!("+{}", f.insertions)),
                                        )
                                        .child(
                                            div()
                                                .text_color(t.diff_del())
                                                .child(format!("-{}", f.deletions)),
                                        ),
                                )
                        })),
                )
            })
            .children(diff_lines.into_iter().map(|line| {
                let color = if line.starts_with('+') {
                    t.diff_add()
                } else if line.starts_with('-') {
                    t.diff_del()
                } else if line.starts_with("@@") {
                    t.diff_hunk()
                } else {
                    t.text_muted()
                };
                div().whitespace_nowrap().text_color(color).child(line)
            }))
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
                                            .text_color(t.text_primary())
                                            .child(self.sidebar_label(ws_id, &ws.name)),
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
                                                        this.show_diff = !this.show_diff;
                                                        cx.notify();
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
                        let initials = workspace_initials(&ws.name);
                        let micro_badge = if is_worktree {
                            Some("⎇")
                        } else if has_agent {
                            Some("✦")
                        } else {
                            None
                        };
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
                            .border_color(if has_unread {
                                t.notify()
                            } else if is_active {
                                t.border_focus()
                            } else {
                                t.border()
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
        assert_eq!(workspace_initials("zmux"), "ZM");
        assert_eq!(workspace_initials("workspace-2"), "W2");
        assert_eq!(workspace_initials("api_worker/main"), "AW");
        assert_eq!(workspace_initials("---"), "WS");
    }
}
