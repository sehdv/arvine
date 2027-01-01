//! Floating Overview panel: live sections that expand in place, plus the Diff page.

use std::collections::HashSet;

use arvine_mux::workspace::{AgentKind, Workspace};
use gpui::{div, prelude::*, px, rgba, Context, MouseButton};

use super::branches;
use super::commits;
use super::diff_view::load_error;
use super::feed_view::{self, parse_feed_entries};
use super::icons;
use super::pane_header::HEADER_PX;
use super::sheen::sheen;
use super::tooltips::tip_shortcut;
use super::ArvineView;
use crate::gui::{MENUBAR_PX, STATUS_BAR_PX};
use crate::shortcuts::long_label;
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space, Theme};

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
}

/// Home sections that can be expanded in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Worktrees,
    Prs,
    Barn,
    Commits,
    Branches,
}

impl Section {
    /// Index among the Home scroll area's direct children, dividers included.
    pub(super) fn home_child(self) -> usize {
        match self {
            Self::Worktrees => 0,
            Self::Prs => 2,
            Self::Barn => 4,
            Self::Commits => 6,
            Self::Branches => 8,
        }
    }
}

/// Every right-side panel leaves the same gap to the pane header line above, the pane border
/// below and the pane border beside it.
const PANEL_GAP_PX: f32 = 10.0;
/// Panes are framed by this border, which sits between the header, status bar or window edge
/// and the panel.
const PANE_BORDER_PX: f32 = 1.0;
pub(super) const PANEL_TOP_PX: f32 = MENUBAR_PX + PANE_BORDER_PX + HEADER_PX + PANEL_GAP_PX;
pub(super) const PANEL_BOTTOM_PX: f32 = STATUS_BAR_PX + PANE_BORDER_PX + PANEL_GAP_PX;
pub(super) const PANEL_RIGHT_PX: f32 = PANE_BORDER_PX + PANEL_GAP_PX;
/// Pull requests listed before "Show all".
pub(super) const PR_PREVIEW: usize = 3;

/// Rows a section lists: all when expanded, else the first `preview`.
pub(super) fn rows_shown(preview: usize, expanded: bool) -> usize {
    if expanded {
        usize::MAX
    } else {
        preview
    }
}

/// Whether a section needs its "Show all" link: rows are hidden behind the preview.
fn has_more(total: usize, preview: usize) -> bool {
    total > preview
}

impl OverviewPage {
    pub fn title(self) -> &'static str {
        match self {
            Self::Home => "Overview",
            Self::Diff => "Git Diff",
        }
    }
}

/// Width of the floating Overview card by active page.
pub fn overview_panel_width(page: OverviewPage) -> f32 {
    match page {
        OverviewPage::Home => 316.0,
        OverviewPage::Diff => 460.0,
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

/// The thin line between two parts of the Overview.
fn section_divider(t: Theme) -> gpui::Div {
    div().h(px(1.)).w_full().flex_shrink_0().bg(t.border())
}

fn count_label(t: Theme, count: usize, highlight: bool) -> gpui::AnyElement {
    div()
        .text_size(px(10.))
        .text_color(if highlight {
            t.warm_orange(0xff)
        } else {
            t.text_muted()
        })
        .child(format!("{count}"))
        .into_any_element()
}

struct SectionHeaderSpec {
    id: &'static str,
    title: &'static str,
    icon: &'static str,
    count: usize,
    highlight: bool,
    shortcut: Option<String>,
    section: Section,
}

fn clickable_section_header(
    t: Theme,
    spec: SectionHeaderSpec,
    cx: &mut Context<ArvineView>,
) -> gpui::AnyElement {
    let section = spec.section;
    div()
        .id(spec.id)
        .px(Space::xs())
        .py(px(3.))
        .rounded(Radius::sm())
        .flex()
        .flex_row()
        .items_center()
        .cursor_pointer()
        .hover(|s| s.bg(t.bg_card_active()))
        .tooltip(tip_shortcut(t, spec.title, spec.shortcut))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.toggle_section(section);
                cx.notify();
            }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(Space::xs())
                .child(icons::icon(spec.icon, 12., t.icon()))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(t.text_primary())
                        .child(spec.title),
                )
                .child(count_label(t, spec.count, spec.highlight)),
        )
        .into_any_element()
}

fn see_all_link(
    t: Theme,
    id: &'static str,
    section: Section,
    expanded: bool,
    cx: &mut Context<ArvineView>,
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
                this.toggle_section(section);
                cx.notify();
            }),
        )
        .child(if expanded { "Show less" } else { "Show all" })
        .into_any_element()
}

/// The distance from the right edge handed to `hover_after_move`. A held button belongs to a
/// selection or a drag, so it must not open a closed panel.
pub(super) fn opening_distance(hovered: bool, held: bool, from_right: Option<f32>) -> Option<f32> {
    from_right.filter(|_| hovered || !held)
}

/// Whether the panel is shown after a mouse move. `from_right` is the pointer's distance from
/// the window's right edge, `None` above or below the panel. A pinned panel ignores the pointer
/// until it has been inside once.
pub(super) fn hover_after_move(
    hovered: bool,
    pinned: &mut bool,
    from_right: Option<f32>,
    panel_w: f32,
) -> bool {
    let reach = if hovered { panel_w } else { 18.0 };
    let inside = from_right.is_some_and(|d| (0.0..=reach).contains(&d));
    *pinned &= hovered && !inside;
    inside || *pinned
}

/// A click closes the panel only when what it asks for is already on screen;
/// `same_subject` is false for another pane or a collapsed section.
fn closes_panel(
    mode: OverviewMode,
    hovered: bool,
    page: OverviewPage,
    target: OverviewPage,
    same_subject: bool,
) -> bool {
    overview_visible(mode, hovered) && page == target && same_subject
}

impl ArvineView {
    pub(super) fn open_overview_page(&mut self, target: OverviewPage, cx: &mut Context<Self>) {
        self.show_overview_page(target, true, cx);
    }

    pub(super) fn show_overview_page(
        &mut self,
        target: OverviewPage,
        same_subject: bool,
        cx: &mut Context<Self>,
    ) {
        if closes_panel(
            self.overview_mode,
            self.overview_hover,
            self.overview_page,
            target,
            same_subject,
        ) {
            self.overview_hover = false;
            self.overview_page = OverviewPage::Home;
        } else {
            self.overview_mode = OverviewMode::Hidden;
            self.overview_hover = true;
            self.overview_pinned = true;
            self.overview_page = target;
        }
        cx.notify();
    }

    /// Opens the panel with `section` expanded, or closes it when that is already on screen.
    pub(super) fn open_overview_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if closes_panel(
            self.overview_mode,
            self.overview_hover,
            self.overview_page,
            OverviewPage::Home,
            self.overview_expanded.contains(&section),
        ) {
            self.overview_expanded.remove(&section);
            self.overview_hover = false;
        } else {
            self.overview_expanded.insert(section);
            self.show_overview_page(OverviewPage::Home, false, cx);
            self.overview_scroll
                .scroll_to_top_of_item(section.home_child());
        }
        cx.notify();
    }

    fn toggle_section(&mut self, section: Section) {
        if !self.overview_expanded.remove(&section) {
            self.overview_expanded.insert(section);
        }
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
        let worktrees = active_ws.map(|w| w.worktrees.clone()).unwrap_or_default();
        let prs = active_ws.map(|w| w.prs.clone()).unwrap_or_default();

        let barn_entries: Vec<_> = active_ws
            .map(|w| w.barn.values().cloned().collect())
            .unwrap_or_default();
        let feed_rows = parse_feed_entries(&barn_entries);
        let barn_total = barn_entries.len();
        let open: HashSet<Section> = self.overview_expanded.clone();
        let wt_open = open.contains(&Section::Worktrees);
        let prs_open = open.contains(&Section::Prs);
        let barn_open = open.contains(&Section::Barn);
        let commits_open = open.contains(&Section::Commits);
        let commit_count = self.commits.count();
        let branches_open = open.contains(&Section::Branches);
        let branch_count = self.branches.count();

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
            .track_scroll(&self.overview_scroll)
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
                            id: "ov-open-worktrees",
                            title: "Worktrees",
                            icon: icons::BRANCH,
                            count: worktrees.len(),
                            highlight: false,
                            shortcut: None,
                            section: Section::Worktrees,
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
                    // Not drawn when it has nothing: an empty child would still take a gap.
                    .when(
                        !worktrees.is_empty() || self.worktree_status.is_some(),
                        |el| {
                            let limit = if wt_open { usize::MAX } else { 3 };
                            el.child(self.render_worktrees_drawer(active_ws, limit, cx))
                        },
                    )
                    .when(has_more(worktrees.len(), 3), |el| {
                        el.child(see_all_link(
                            t,
                            "ov-see-wt",
                            Section::Worktrees,
                            wt_open,
                            cx,
                        ))
                    }),
            )
            .child(section_divider(t))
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
                            icon: icons::PULL_REQUEST,
                            count: prs.len(),
                            highlight: false,
                            shortcut: None,
                            section: Section::Prs,
                        },
                        cx,
                    ))
                    .when(prs.is_empty(), |el| {
                        let none = div().px(Space::xs()).py(px(3.));
                        let none = none.text_color(t.text_muted());
                        el.child(match active_ws.and_then(|w| w.prs_error.as_deref()) {
                            Some(why) => none.child(load_error(t, "ov-pr-error", why)),
                            None => none.child("No open pull requests"),
                        })
                    })
                    .children(self.render_pr_rows(active_ws, prs_open, cx))
                    .when(has_more(prs.len(), PR_PREVIEW), |el| {
                        el.child(see_all_link(t, "ov-see-prs", Section::Prs, prs_open, cx))
                    }),
            )
            .child(section_divider(t))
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
                            title: "Barn",
                            icon: icons::BARN,
                            count: barn_total,
                            highlight: false,
                            shortcut: long_label(AppShortcut::ToggleBarn),
                            section: Section::Barn,
                        },
                        cx,
                    ))
                    .when(!barn_open && barn_total == 0, |el| {
                        el.child(
                            div()
                                .px(Space::xs())
                                .py(px(3.))
                                .text_color(t.text_muted())
                                .child("No hook feed"),
                        )
                    })
                    .children(
                        feed_rows
                            .iter()
                            .rev()
                            .take(if barn_open { 0 } else { 3 })
                            .enumerate()
                            .map(|(i, r)| {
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
                                            this.toggle_section(Section::Barn);
                                            cx.notify();
                                        }),
                                    )
                                    .child(icons::icon(r.outcome.icon(), 12., r.outcome.color(t)))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .max_w(px(120.))
                                            .truncate()
                                            .font_family("Consolas")
                                            .text_color(t.warm_orange(0xff))
                                            .child(r.tool.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .truncate()
                                            .text_color(t.text_muted())
                                            .child(r.summary.clone()),
                                    )
                            }),
                    )
                    .when(barn_open, |el| {
                        el.child(self.render_barn_drawer(active_ws, cx))
                    })
                    .when(has_more(barn_total, 3), |el| {
                        el.child(see_all_link(t, "ov-see-barn", Section::Barn, barn_open, cx))
                    }),
            )
            .child(section_divider(t))
            .child(
                div()
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(clickable_section_header(
                        t,
                        SectionHeaderSpec {
                            id: "ov-open-commits",
                            title: "Commits",
                            icon: icons::DIFF,
                            count: commit_count,
                            highlight: false,
                            shortcut: None,
                            section: Section::Commits,
                        },
                        cx,
                    ))
                    .children(self.render_commit_rows(cx))
                    .when(
                        !self.commits.shows_hits() && has_more(commit_count, commits::PREVIEW),
                        |el| {
                            el.child(see_all_link(
                                t,
                                "ov-see-commits",
                                Section::Commits,
                                commits_open,
                                cx,
                            ))
                        },
                    ),
            )
            .child(section_divider(t))
            .child(
                div()
                    .p(Space::md())
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(clickable_section_header(
                        t,
                        SectionHeaderSpec {
                            id: "ov-open-branches",
                            title: "Branches",
                            icon: icons::BRANCH,
                            count: branch_count,
                            highlight: false,
                            shortcut: None,
                            section: Section::Branches,
                        },
                        cx,
                    ))
                    .children(self.render_branch_rows(cx))
                    .when(has_more(branch_count, branches::PREVIEW), |el| {
                        el.child(see_all_link(
                            t,
                            "ov-see-branches",
                            Section::Branches,
                            branches_open,
                            cx,
                        ))
                    }),
            )
            .child(section_divider(t))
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
                            .child(count_label(t, panes_list.len(), false)),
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
                                        this.wiring.tab.leave();
                                        this.reveal_again();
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
                                                    t.warm_yellow(0xff)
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
                                                .truncate()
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
            .child(self.render_overview_nav(cx))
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

        let (body, pictures) = match page {
            OverviewPage::Home => (self.render_overview_home(active_ws, cx), None),
            OverviewPage::Diff => (
                self.with_stage_switch(active_ws, cx, |cx| self.render_diff_drawer(active_ws, cx)),
                self.image_diffs.strip(t),
            ),
        };

        div()
            .id("floating-overview")
            .occlude()
            .absolute()
            .top(px(PANEL_TOP_PX))
            .right(px(PANEL_RIGHT_PX))
            .bottom(px(PANEL_BOTTOM_PX))
            .w(px(width))
            .rounded(Radius::lg())
            .bg(t.bg_floating())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_xs()
            .child(sheen(Radius::lg() - px(1.), t.light))
            .on_mouse_move(cx.listener(Self::peek_card_move))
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
                                    .child(icons::icon(icons::ARROW_LEFT, 12., t.icon())),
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
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_card_active()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.overview_hover = false;
                                    this.overview_page = OverviewPage::Home;
                                    cx.notify();
                                }),
                            )
                            .child(icons::icon(icons::CLOSE, 12., t.icon())),
                    ),
            )
            .child(body)
            .children(pictures)
            .into_any_element()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_overview_held_button.rs"]
mod held_button;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_panel_stays_until_the_mouse_has_visited_it() {
        let mut pinned = true;
        assert!(hover_after_move(true, &mut pinned, Some(900.0), 336.0));
        assert!(hover_after_move(true, &mut pinned, None, 336.0));
        assert!(hover_after_move(true, &mut pinned, Some(100.0), 336.0));
        assert!(!pinned);
        assert!(!hover_after_move(true, &mut pinned, Some(900.0), 336.0));
        let mut stale = true;
        assert!(!hover_after_move(false, &mut stale, Some(100.0), 336.0));
        assert!(!stale);
        assert!(hover_after_move(false, &mut stale, Some(5.0), 336.0));
    }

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
    fn a_click_closes_only_what_is_already_on_screen() {
        use OverviewMode::{Hidden, Off};
        use OverviewPage::{Diff, Home};
        // Pinned and hover-opened panels share these inputs, so both behave alike.
        assert!(closes_panel(Hidden, true, Diff, Diff, true));
        // Another pane, Home showing, panel shut, panel off.
        assert!(!closes_panel(Hidden, true, Diff, Diff, false));
        assert!(!closes_panel(Hidden, true, Home, Diff, true));
        assert!(!closes_panel(Hidden, false, Diff, Diff, true));
        assert!(!closes_panel(Off, true, Diff, Diff, true));
    }

    #[test]
    fn overview_panel_width_expands_for_diff() {
        let w = overview_panel_width;
        assert!(w(OverviewPage::Diff) > w(OverviewPage::Home));
    }

    #[test]
    fn panel_gaps_to_header_and_pane_borders_are_even() {
        let header_line = MENUBAR_PX + PANE_BORDER_PX + HEADER_PX;
        let bottom_border = STATUS_BAR_PX + PANE_BORDER_PX;
        let gaps = [
            PANEL_TOP_PX - header_line,
            PANEL_BOTTOM_PX - bottom_border,
            PANEL_RIGHT_PX - PANE_BORDER_PX,
        ];
        assert_eq!(gaps, [10.0; 3]);
    }

    #[test]
    fn sections_map_to_every_other_home_child_in_order() {
        let sections = [
            Section::Worktrees,
            Section::Prs,
            Section::Barn,
            Section::Commits,
            Section::Branches,
        ];
        assert_eq!(sections.map(Section::home_child), [0, 2, 4, 6, 8]);
    }

    #[test]
    fn expanded_sections_list_every_row() {
        assert!(!has_more(0, 3) && !has_more(3, 3) && has_more(4, 3));
        assert_eq!((0..9).take(rows_shown(3, false)).count(), 3);
        assert_eq!((0..9).take(rows_shown(3, true)).count(), 9);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_overview_lines.rs"]
mod selfcheck_lines;
