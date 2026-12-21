//! Floating Antigravity-style Overview panel: unified live sections with drill-down views.

use gpui::{div, prelude::*, px, rgba, Context, MouseButton};
use zmux_mux::workspace::{AgentKind, Workspace};

use super::diff_view::DiffTab;
use super::feed_view::{self, parse_feed_entries};
use super::panels::non_feed_barn_notes;
use super::tooltips::tip_shortcut;
use super::whiteboard_view::sorted_whiteboard_notes;
use super::ZmuxView;
use crate::gui::{MENUBAR_PX, STATUS_BAR_PX};
use crate::mail_view::{rows as mail_rows, unread_count};
use crate::shortcuts::long_label;
use crate::terminal_input::AppShortcut;
use crate::theme::{warm_orange, warm_yellow, Radius, Space, Theme};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverviewMode {
    #[default]
    Hidden,
    Off,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverviewPage {
    #[default]
    Home,
    Diff,
    Worktrees,
    Whiteboard,
    Barn,
}

impl OverviewPage {
    pub fn title(self) -> &'static str {
        match self {
            Self::Home => "Overview",
            Self::Diff => "Git Diff",
            Self::Worktrees => "Worktrees",
            Self::Whiteboard => "Whiteboard",
            Self::Barn => "Barn & Mail",
        }
    }
}

/// Width of the floating Overview card by active page.
pub fn overview_panel_width(page: OverviewPage) -> f32 {
    match page {
        OverviewPage::Home => 316.0,
        OverviewPage::Diff => 460.0,
        OverviewPage::Worktrees => 400.0,
        OverviewPage::Whiteboard | OverviewPage::Barn => 372.0,
    }
}

/// True when the floating Overview card should currently be painted.
pub fn overview_visible(mode: OverviewMode, hovered: bool) -> bool {
    matches!(mode, OverviewMode::Hidden) && hovered
}

/// Toggle behavior for the menubar/app-menu Overview toggle:
/// alternates between hover-reveal `Hidden` and `Off` so the floating panel
/// never stays pinned over pane text.
pub fn toggle_overview_mode(mode: OverviewMode, _zen_mode: bool) -> OverviewMode {
    match mode {
        OverviewMode::Off => OverviewMode::Hidden,
        OverviewMode::Hidden => OverviewMode::Off,
    }
}

/// Overview mode transition when entering or leaving Zen mode.
pub fn mode_on_zen_change(entering_zen: bool) -> OverviewMode {
    if entering_zen {
        OverviewMode::Off
    } else {
        OverviewMode::Hidden
    }
}

fn count_pill(t: Theme, count: usize, highlight: bool) -> gpui::AnyElement {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(Radius::pill())
        .bg(if highlight {
            rgba(0xfb923c22)
        } else {
            t.bg_card()
        })
        .border_1()
        .border_color(if highlight {
            warm_orange(0x88)
        } else {
            t.border()
        })
        .text_size(px(10.))
        .text_color(if highlight {
            warm_orange(0xff)
        } else {
            t.text_muted()
        })
        .child(format!("{count}"))
        .into_any_element()
}

struct SectionHeaderSpec {
    id: &'static str,
    title: &'static str,
    count: usize,
    highlight: bool,
    shortcut: Option<String>,
    target: OverviewPage,
}

fn clickable_section_header(
    t: Theme,
    spec: SectionHeaderSpec,
    cx: &mut Context<ZmuxView>,
) -> gpui::AnyElement {
    let target = spec.target;
    div()
        .id(spec.id)
        .px(Space::xs())
        .py(px(3.))
        .rounded(Radius::sm())
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .cursor_pointer()
        .hover(|s| s.bg(t.bg_card_active()))
        .tooltip(tip_shortcut(t, spec.title, spec.shortcut))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.overview_page = target;
                cx.notify();
            }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(Space::xs())
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(t.text_primary())
                        .child(spec.title),
                )
                .child(count_pill(t, spec.count, spec.highlight)),
        )
        .child(div().text_color(t.text_muted()).child("›"))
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
        if self.overview_mode == OverviewMode::Hidden
            && self.overview_hover
            && self.overview_page == target
        {
            self.overview_hover = false;
            self.overview_page = OverviewPage::Home;
        } else {
            self.overview_mode = OverviewMode::Hidden;
            self.overview_hover = true;
            self.overview_page = target;
        }
        cx.notify();
    }

    pub(super) fn render_overview_edge_hint(&self) -> gpui::AnyElement {
        let t = self.theme;
        div()
            .id("overview-edge-hint")
            .absolute()
            .top(px(MENUBAR_PX + 140.0))
            .right(px(2.))
            .w(px(3.))
            .h(px(44.))
            .rounded(Radius::pill())
            .bg(t.border_focus())
            .into_any_element()
    }

    fn render_overview_home(
        &self,
        active_ws: Option<&Workspace>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let git = active_ws.and_then(|w| w.git.as_ref());
        let git_files = git.map(|g| g.files.clone()).unwrap_or_default();
        let worktrees = active_ws.map(|w| w.worktrees.clone()).unwrap_or_default();
        let prs = active_ws.map(|w| w.prs.clone()).unwrap_or_default();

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

        div()
            .id("overview-home-scroll")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .child(
                div()
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(clickable_section_header(
                        t,
                        SectionHeaderSpec {
                            id: "ov-open-diff",
                            title: "Git Diff",
                            count: git_files.len(),
                            highlight: false,
                            shortcut: long_label(AppShortcut::ToggleDiff),
                            target: OverviewPage::Diff,
                        },
                        cx,
                    ))
                    .when(git_files.is_empty(), |el| {
                        el.child(
                            div()
                                .px(Space::xs())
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
                    .child(clickable_section_header(
                        t,
                        SectionHeaderSpec {
                            id: "ov-open-worktrees",
                            title: "Worktrees",
                            count: worktrees.len(),
                            highlight: false,
                            shortcut: None,
                            target: OverviewPage::Worktrees,
                        },
                        cx,
                    ))
                    .when(worktrees.is_empty(), |el| {
                        el.child(
                            div()
                                .px(Space::xs())
                                .py(px(3.))
                                .text_color(t.text_muted())
                                .child("No git worktrees"),
                        )
                    })
                    .children(worktrees.iter().take(3).enumerate().map(|(i, wt)| {
                        let label = wt
                            .branch
                            .clone()
                            .unwrap_or_else(|| "detached".to_string());
                        let wt_click = wt.clone();
                        div()
                            .id(("ov-wt-item", i))
                            .px(Space::xs())
                            .py(px(3.))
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
                                cx.listener(move |this, _, window, cx| {
                                    this.open_or_switch_worktree(wt_click.clone(), window, cx);
                                }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .font_family("Consolas")
                                    .text_color(t.text_primary())
                                    .child(label),
                            )
                            .when(wt.is_main, |el| {
                                el.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(t.text_muted())
                                        .child("main"),
                                )
                            })
                    }))
                    .when(!worktrees.is_empty(), |el| {
                        el.child(see_all_link(t, "ov-see-wt", OverviewPage::Worktrees, cx))
                    }),
            )
            .child(div().h(px(1.)).w_full().bg(t.border()))
            .child(
                div()
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(clickable_section_header(
                        t,
                        SectionHeaderSpec {
                            id: "ov-open-prs",
                            title: "Pull Requests",
                            count: prs.len(),
                            highlight: false,
                            shortcut: None,
                            target: OverviewPage::Diff,
                        },
                        cx,
                    ))
                    .when(prs.is_empty(), |el| {
                        el.child(
                            div()
                                .px(Space::xs())
                                .py(px(3.))
                                .text_color(t.text_muted())
                                .child("No open pull requests"),
                        )
                    })
                    .children(prs.iter().take(3).enumerate().map(|(i, pr)| {
                        let url = pr.url.clone();
                        div()
                            .id(("ov-pr-item", i))
                            .px(Space::xs())
                            .py(px(3.))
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
                                cx.listener(move |_, _, _, cx| {
                                    if let Some(valid) = crate::opener::validate_http_url(&url) {
                                        cx.open_url(valid);
                                    }
                                }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(t.text_primary())
                                    .child(format!("#{} {}", pr.number, pr.title)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(t.text_muted())
                                    .child("↗"),
                            )
                    }))
                    .when(!prs.is_empty(), |el| {
                        el.child(
                            div()
                                .id("ov-see-prs")
                                .px(Space::xs())
                                .py(px(2.))
                                .text_xs()
                                .text_color(t.text_muted())
                                .cursor_pointer()
                                .hover(|s| s.text_color(t.text_primary()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.diff_tab = DiffTab::PullRequests;
                                        this.overview_page = OverviewPage::Diff;
                                        cx.notify();
                                    }),
                                )
                                .child("See all"),
                        )
                    }),
            )
            .child(div().h(px(1.)).w_full().bg(t.border()))
            .child(
                div()
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(clickable_section_header(
                        t,
                        SectionHeaderSpec {
                            id: "ov-open-wb",
                            title: "Whiteboard",
                            count: wb_notes.len(),
                            highlight: false,
                            shortcut: None,
                            target: OverviewPage::Whiteboard,
                        },
                        cx,
                    ))
                    .when(wb_notes.is_empty(), |el| {
                        el.child(
                            div()
                                .px(Space::xs())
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
                    .child(clickable_section_header(
                        t,
                        SectionHeaderSpec {
                            id: "ov-open-barn",
                            title: "Barn & Mail",
                            count: barn_total,
                            highlight: unread_mail > 0,
                            shortcut: long_label(AppShortcut::ToggleBarn),
                            target: OverviewPage::Barn,
                        },
                        cx,
                    ))
                    .when(barn_total == 0, |el| {
                        el.child(
                            div()
                                .px(Space::xs())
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
                                    .px(Space::xs())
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
                    .child(
                        div()
                            .px(Space::xs())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(t.text_primary())
                                    .child("Panes"),
                            )
                            .child(count_pill(t, panes_list.len(), false)),
                    )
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
            OverviewPage::Worktrees => self.render_worktrees_drawer(active_ws, cx),
            OverviewPage::Whiteboard => self.render_whiteboard_drawer(active_ws, cx),
            OverviewPage::Barn => self.render_barn_drawer(active_ws, cx),
        };

        div()
            .id("floating-overview")
            .occlude()
            .absolute()
            .top(px(MENUBAR_PX + 10.0))
            .right(px(12.0))
            .bottom(px(STATUS_BAR_PX + 10.0))
            .w(px(width))
            .rounded(Radius::lg())
            .bg(t.bg_floating())
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_xs()
            .on_scroll(|_, _, cx| cx.stop_propagation())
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
                                    .px(px(7.))
                                    .py(px(3.))
                                    .rounded(Radius::sm())
                                    .bg(t.bg_base())
                                    .text_color(t.text_primary())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.bg_card_active()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.overview_page = OverviewPage::Home;
                                            cx.notify();
                                        }),
                                    )
                                    .child("←"),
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
                                    this.overview_hover = false;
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
    fn overview_mode_transitions_keep_hidden_and_zen_off_only() {
        assert!(!overview_visible(OverviewMode::Off, true));
        assert!(!overview_visible(OverviewMode::Hidden, false));
        assert!(overview_visible(OverviewMode::Hidden, true));

        assert_eq!(
            toggle_overview_mode(OverviewMode::Hidden, false),
            OverviewMode::Off
        );
        assert_eq!(
            toggle_overview_mode(OverviewMode::Off, false),
            OverviewMode::Hidden
        );

        assert_eq!(mode_on_zen_change(true), OverviewMode::Off);
        assert_eq!(
            toggle_overview_mode(OverviewMode::Off, true),
            OverviewMode::Hidden
        );
        assert_eq!(
            toggle_overview_mode(OverviewMode::Hidden, true),
            OverviewMode::Off
        );
        assert_eq!(mode_on_zen_change(false), OverviewMode::Hidden);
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
