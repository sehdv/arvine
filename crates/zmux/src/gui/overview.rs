//! Floating Antigravity-style Overview panel: unified command/inspector hub over the right edge.

use gpui::{div, prelude::*, px, rgba, Context, MouseButton};
use zmux_mux::workspace::{AgentKind, Workspace};

use super::feed_view::{self, parse_feed_entries};
use super::panels::non_feed_barn_notes;
use super::whiteboard_view::sorted_whiteboard_notes;
use super::ZmuxView;
use crate::gui::{MENUBAR_PX, STATUS_BAR_PX};
use crate::mail_view::{rows as mail_rows, unread_count};
use crate::theme::{warm_orange, warm_yellow, Radius, Space, Theme};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverviewPage {
    #[default]
    Home,
    Diff,
    Whiteboard,
    Barn,
}

impl OverviewPage {
    pub fn title(self) -> &'static str {
        match self {
            Self::Home => "Overview",
            Self::Diff => "Git Diff",
            Self::Whiteboard => "Whiteboard",
            Self::Barn => "Barn",
        }
    }
}

/// Width of the floating Overview card by active page.
pub fn overview_panel_width(page: OverviewPage) -> f32 {
    match page {
        OverviewPage::Home => 316.0,
        OverviewPage::Diff => 460.0,
        OverviewPage::Whiteboard | OverviewPage::Barn => 372.0,
    }
}

/// Toggle behavior for menubar / quick-nav actions targeting a specific Overview page.
pub fn toggle_overview_page(
    open: bool,
    current: OverviewPage,
    target: OverviewPage,
) -> (bool, OverviewPage) {
    if open && current == target {
        (false, OverviewPage::Home)
    } else {
        (true, target)
    }
}

fn count_pill(t: Theme, count: usize) -> gpui::AnyElement {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(Radius::pill())
        .bg(t.bg_card())
        .border_1()
        .border_color(t.border())
        .text_size(px(10.))
        .text_color(t.text_muted())
        .child(format!("{count}"))
        .into_any_element()
}

fn section_header(t: Theme, title: &'static str, count: usize) -> gpui::AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(Space::xs())
        .child(
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(t.text_secondary())
                .child(title),
        )
        .child(count_pill(t, count))
        .into_any_element()
}

fn see_all_link(
    t: Theme,
    id: &'static str,
    target: OverviewPage,
    cx: &mut Context<ZmuxView>,
) -> gpui::AnyElement {
    div()
        .id(id)
        .px(Space::xs())
        .py(px(2.))
        .text_xs()
        .text_color(t.text_muted())
        .cursor_pointer()
        .hover(|s| s.text_color(t.text_primary()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.overview_page = target;
                cx.notify();
            }),
        )
        .child("See all")
        .into_any_element()
}

impl ZmuxView {
    pub(super) fn open_overview_page(&mut self, target: OverviewPage, cx: &mut Context<Self>) {
        let (next_open, next_page) =
            toggle_overview_page(self.show_overview, self.overview_page, target);
        self.show_overview = next_open;
        self.overview_page = next_page;
        cx.notify();
    }

    fn render_overview_home(
        &self,
        active_ws: Option<&Workspace>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let git = active_ws.and_then(|w| w.git.as_ref());
        let git_files = git.map(|g| g.files.clone()).unwrap_or_default();
        let total_ins = git.map_or(0, |g| g.insertions);
        let total_del = git.map_or(0, |g| g.deletions);

        let wb_notes: Vec<_> = active_ws
            .map(|w| {
                sorted_whiteboard_notes(&w.whiteboard.notes, false)
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        let barn_entries: Vec<_> = active_ws
            .map(|w| w.barn.values().cloned().collect())
            .unwrap_or_default();
        let feed_rows = parse_feed_entries(&barn_entries);
        let kv_notes_count = non_feed_barn_notes(&barn_entries).len();
        let mail_list = active_ws
            .map(|w| {
                let all: Vec<_> = w.mailbox.iter().cloned().collect();
                mail_rows(&all, w.active_pane)
            })
            .unwrap_or_default();
        let unread_mail = unread_count(&mail_list);
        let barn_total = barn_entries.len() + mail_list.len();

        let panes_list: Vec<_> = active_ws
            .map(|w| {
                w.panes
                    .values()
                    .map(|p| {
                        let agent = match p.agent {
                            Some(AgentKind::Claude) => Some("claude"),
                            Some(AgentKind::Codex) => Some("codex"),
                            Some(AgentKind::Agy) => Some("agy"),
                            None => None,
                        };
                        (
                            w.id,
                            p.id,
                            p.title.clone(),
                            agent,
                            p.id == w.active_pane,
                            p.notification.is_some(),
                            p.alive,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

        let nav_row = |id: &'static str,
                       glyph: &'static str,
                       label: &'static str,
                       badge: Option<String>,
                       highlight_badge: bool| {
            div()
                .id(id)
                .px(Space::sm())
                .py(px(6.))
                .rounded(Radius::sm())
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| s.bg(t.bg_card_active()))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(Space::sm())
                        .child(
                            div()
                                .w(px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(t.text_muted())
                                .child(glyph),
                        )
                        .child(div().text_color(t.text_primary()).child(label)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(Space::xs())
                        .when_some(badge, |el, b| {
                            el.child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(Radius::pill())
                                    .bg(if highlight_badge {
                                        rgba(0xfb923c22)
                                    } else {
                                        t.bg_card()
                                    })
                                    .border_1()
                                    .border_color(if highlight_badge {
                                        warm_orange(0x88)
                                    } else {
                                        t.border()
                                    })
                                    .font_family("Consolas")
                                    .text_size(px(10.))
                                    .text_color(if highlight_badge {
                                        warm_orange(0xff)
                                    } else {
                                        t.text_secondary()
                                    })
                                    .child(b),
                            )
                        })
                        .child(div().text_color(t.text_muted()).child("›")),
                )
        };

        let diff_badge =
            (total_ins > 0 || total_del > 0).then(|| format!("+{total_ins} -{total_del}"));
        let wb_badge = (!wb_notes.is_empty()).then(|| format!("{}", wb_notes.len()));
        let barn_badge = if unread_mail > 0 {
            Some(format!("{unread_mail} new"))
        } else if barn_total > 0 {
            Some(format!("{barn_total}"))
        } else {
            None
        };

        div()
            .id("overview-home-scroll")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(
                div()
                    .p(Space::sm())
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        nav_row("ov-nav-diff", "±", "Git Diff", diff_badge, false).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.overview_page = OverviewPage::Diff;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        nav_row("ov-nav-wb", "◫", "Whiteboard", wb_badge, false).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.overview_page = OverviewPage::Whiteboard;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        nav_row(
                            "ov-nav-barn",
                            "▦",
                            "Barn & Mail",
                            barn_badge,
                            unread_mail > 0,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.overview_page = OverviewPage::Barn;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        nav_row("ov-nav-view", "⚙", "View Settings", None, false).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_view_settings = true;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(div().h(px(1.)).w_full().bg(t.border()))
            .child(
                div()
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(section_header(t, "Git Changes", git_files.len()))
                    .when(git_files.is_empty(), |el| {
                        el.child(
                            div()
                                .py(px(3.))
                                .text_color(t.text_muted())
                                .child("Working tree clean"),
                        )
                    })
                    .children(git_files.iter().take(4).enumerate().map(|(i, f)| {
                        let click_path = f.path.clone();
                        div()
                            .id(("ov-diff-file", i))
                            .px(Space::xs())
                            .py(px(4.))
                            .rounded(Radius::sm())
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(Space::xs())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_card_active()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.selected_diff_file = Some(click_path.clone());
                                    this.overview_page = OverviewPage::Diff;
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .font_family("Consolas")
                                    .text_color(t.text_primary())
                                    .child(f.path.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_row()
                                    .gap(px(4.))
                                    .font_family("Consolas")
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
                    }))
                    .when(!git_files.is_empty(), |el| {
                        el.child(see_all_link(t, "ov-see-diff", OverviewPage::Diff, cx))
                    }),
            )
            .child(div().h(px(1.)).w_full().bg(t.border()))
            .child(
                div()
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(section_header(t, "Whiteboard", wb_notes.len()))
                    .when(wb_notes.is_empty(), |el| {
                        el.child(
                            div()
                                .py(px(3.))
                                .text_color(t.text_muted())
                                .child("No shared notes yet"),
                        )
                    })
                    .children(wb_notes.iter().take(4).enumerate().map(|(i, note)| {
                        let key = note.key.clone();
                        div()
                            .id(("ov-wb-item", i))
                            .px(Space::xs())
                            .py(px(4.))
                            .rounded(Radius::sm())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_card_active()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.selected_wb_note = Some(key.clone());
                                    this.overview_page = OverviewPage::Whiteboard;
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(if note.pinned {
                                        warm_orange(0xff)
                                    } else {
                                        t.text_muted()
                                    })
                                    .child(if note.pinned { "★" } else { "·" }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family("Consolas")
                                    .text_color(t.text_primary())
                                    .child(note.key.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(t.text_muted())
                                    .child(note.text.clone()),
                            )
                    }))
                    .when(!wb_notes.is_empty(), |el| {
                        el.child(see_all_link(t, "ov-see-wb", OverviewPage::Whiteboard, cx))
                    }),
            )
            .child(div().h(px(1.)).w_full().bg(t.border()))
            .child(
                div()
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(section_header(t, "Barn & Mail", barn_total))
                    .when(barn_total == 0, |el| {
                        el.child(
                            div()
                                .py(px(3.))
                                .text_color(t.text_muted())
                                .child("No hook feed, mail, or notes"),
                        )
                    })
                    .children(mail_list.iter().take(2).enumerate().map(|(i, m)| {
                        let msg_id = m.id;
                        div()
                            .id(("ov-mail-item", i))
                            .px(Space::xs())
                            .py(px(4.))
                            .rounded(Radius::sm())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_card_active()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.selected_mail = Some(msg_id);
                                    this.overview_page = OverviewPage::Barn;
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w(px(6.))
                                    .h(px(6.))
                                    .flex_shrink_0()
                                    .rounded(Radius::pill())
                                    .bg(if m.unread {
                                        warm_orange(0xff)
                                    } else {
                                        t.border_focus()
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(t.text_primary())
                                    .child(format!(
                                        "p{} {}",
                                        m.from,
                                        if m.subject.is_empty() {
                                            "(no subject)"
                                        } else {
                                            &m.subject
                                        }
                                    )),
                            )
                    }))
                    .children(feed_rows.iter().rev().take(3).enumerate().map(|(i, r)| {
                        div()
                            .id(("ov-feed-item", i))
                            .px(Space::xs())
                            .py(px(3.))
                            .rounded(Radius::sm())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_card_active()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.overview_page = OverviewPage::Barn;
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(r.outcome.color(t))
                                    .child(r.outcome.glyph()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family("Consolas")
                                    .text_color(warm_orange(0xff))
                                    .child(r.tool.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(t.text_muted())
                                    .child(r.summary.clone()),
                            )
                    }))
                    .when(
                        kv_notes_count > 0 && feed_rows.is_empty() && mail_list.is_empty(),
                        |el| {
                            el.child(
                                div()
                                    .py(px(3.))
                                    .text_color(t.text_secondary())
                                    .child(format!("{kv_notes_count} barn note(s)")),
                            )
                        },
                    )
                    .when(barn_total > 0, |el| {
                        el.child(see_all_link(t, "ov-see-barn", OverviewPage::Barn, cx))
                    }),
            )
            .child(div().h(px(1.)).w_full().bg(t.border()))
            .child(
                div()
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(section_header(t, "Panes", panes_list.len()))
                    .children(panes_list.into_iter().map(
                        |(ws_id, pid, title, agent, active, unread, alive)| {
                            div()
                                .id(("ov-pane", pid))
                                .px(Space::xs())
                                .py(px(4.))
                                .rounded(Radius::sm())
                                .bg(if active {
                                    t.bg_card_active()
                                } else {
                                    rgba(0x00000000)
                                })
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(Space::xs())
                                .cursor_pointer()
                                .hover(|s| s.bg(t.bg_card_active()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        let mut mgr =
                                            this.manager.lock().unwrap_or_else(|e| e.into_inner());
                                        let _ = mgr.focus_pane(ws_id, pid);
                                        drop(mgr);
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(Space::xs())
                                        .child(
                                            div()
                                                .w(px(6.))
                                                .h(px(6.))
                                                .flex_shrink_0()
                                                .rounded(Radius::pill())
                                                .bg(if unread {
                                                    warm_yellow(0xff)
                                                } else if alive {
                                                    t.diff_add()
                                                } else {
                                                    t.text_muted()
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_color(if active {
                                                    t.text_primary()
                                                } else {
                                                    t.text_secondary()
                                                })
                                                .child(title),
                                        ),
                                )
                                .when_some(agent, |el, a| {
                                    el.child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(t.text_muted())
                                            .child(format!("@{a}")),
                                    )
                                })
                        },
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_floating_overview(
        &self,
        active_ws: Option<&Workspace>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let page = self.overview_page;
        let width = overview_panel_width(page);
        let is_home = page == OverviewPage::Home;
        let _ = feed_view::FEED_PREFIX;

        let body = match page {
            OverviewPage::Home => self.render_overview_home(active_ws, cx),
            OverviewPage::Diff => self.render_diff_drawer(active_ws, cx),
            OverviewPage::Whiteboard => self.render_whiteboard_drawer(active_ws, cx),
            OverviewPage::Barn => self.render_barn_drawer(active_ws, cx),
        };

        div()
            .id("floating-overview")
            .absolute()
            .top(px(MENUBAR_PX + 10.0))
            .right(px(12.0))
            .bottom(px(STATUS_BAR_PX + 10.0))
            .w(px(width))
            .rounded(Radius::lg())
            .bg(t.bg_dropdown())
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_xs()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(Space::md())
                    .py(Space::sm())
                    .border_b_1()
                    .border_color(t.border())
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(if is_home {
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(t.text_primary())
                            .child("Overview")
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::sm())
                            .child(
                                div()
                                    .id("overview-back")
                                    .px(Space::xs())
                                    .py(px(2.))
                                    .rounded(Radius::sm())
                                    .bg(t.bg_card())
                                    .border_1()
                                    .border_color(t.border())
                                    .text_color(t.text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(t.bg_card_active()).text_color(t.text_primary())
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.overview_page = OverviewPage::Home;
                                            cx.notify();
                                        }),
                                    )
                                    .child("← Overview"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(t.text_primary())
                                    .child(page.title()),
                            )
                            .into_any_element()
                    })
                    .child(
                        div()
                            .id("overview-close")
                            .px(Space::xs())
                            .py(px(2.))
                            .rounded(Radius::sm())
                            .text_color(t.text_muted())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_card_active()).text_color(t.text_primary()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.show_overview = false;
                                    this.overview_page = OverviewPage::Home;
                                    cx.notify();
                                }),
                            )
                            .child("✕"),
                    ),
            )
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_overview_page_switches_between_pages_or_closes_when_same() {
        assert_eq!(
            toggle_overview_page(false, OverviewPage::Home, OverviewPage::Home),
            (true, OverviewPage::Home)
        );
        assert_eq!(
            toggle_overview_page(true, OverviewPage::Home, OverviewPage::Diff),
            (true, OverviewPage::Diff)
        );
        assert_eq!(
            toggle_overview_page(true, OverviewPage::Diff, OverviewPage::Diff),
            (false, OverviewPage::Home)
        );
    }

    #[test]
    fn overview_panel_width_expands_for_diff_view() {
        assert!(
            overview_panel_width(OverviewPage::Diff)
                > overview_panel_width(OverviewPage::Whiteboard)
        );
        assert!(
            overview_panel_width(OverviewPage::Whiteboard)
                > overview_panel_width(OverviewPage::Home)
        );
    }
}
