use std::path::Path;

use arvine_mux::flatten_line;
use arvine_mux::git::FolderGit;
use arvine_mux::workspace::{AgentKind, PaneId, PaneState, SplitNode, Workspace, WorkspaceId};
use gpui::{
    canvas, div, point, prelude::*, px, turns, Context, Div, MouseButton, MouseDownEvent,
    PathBuilder, Transformation, Window,
};

use super::ring::WsStatus;
use super::sheen::sheen;
use crate::gui::tooltips::tip;
use crate::gui::{feed_view, icons, ArvineView};
use crate::palette::{build_palette_entries, filter_palette, name_branches, PaletteAction};
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space, Theme};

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
pub(super) fn render_layered_glass_icon(t: Theme, size: f32) -> gpui::AnyElement {
    let (tint, glass) = (t.icon(), t.glass_fill());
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
                window.paint_path(path, glass);
            }

            // Top diamond outline.
            let mut top = PathBuilder::stroke(px(1.35));
            top.move_to(p(8.0, 1.8));
            top.line_to(p(14.2, 5.4));
            top.line_to(p(8.0, 9.0));
            top.line_to(p(1.8, 5.4));
            top.close();
            if let Ok(path) = top.build() {
                window.paint_path(path, tint);
            }

            // Middle stacked glass layer.
            let mut mid = PathBuilder::stroke(px(1.35));
            mid.move_to(p(1.8, 8.7));
            mid.line_to(p(8.0, 12.2));
            mid.line_to(p(14.2, 8.7));
            if let Ok(path) = mid.build() {
                window.paint_path(path, tint);
            }

            // Bottom stacked glass layer.
            let mut bot = PathBuilder::stroke(px(1.35));
            bot.move_to(p(1.8, 11.6));
            bot.line_to(p(8.0, 15.0));
            bot.line_to(p(14.2, 11.6));
            if let Ok(path) = bot.build() {
                window.paint_path(path, tint);
            }
        },
    )
    .flex_shrink_0()
    .size(px(size))
    .into_any_element()
}

/// The most characters of a pane's name in a tooltip, before the "…".
const TIP_NAME_CHARS: usize = 48;

/// What one pane's row or tile in the sidebar shows.
struct PaneRow {
    ws: WorkspaceId,
    pane: PaneId,
    agent: Option<AgentKind>,
    name: String,
    folder: String,
    branch: Option<String>,
    changed: Option<(usize, usize)>,
    unread: bool,
    status: WsStatus,
    marked: bool,
}

impl PaneRow {
    /// "folder · branch"; the folder alone without a branch.
    fn place(&self) -> String {
        match &self.branch {
            Some(branch) => format!("{} · {branch}", self.folder),
            None => self.folder.clone(),
        }
    }

    /// The name as the tooltips show it: a program's title can be kilobytes long, and the
    /// rest of the tooltip has to stay readable.
    fn short_name(&self) -> String {
        match self.name.char_indices().nth(TIP_NAME_CHARS) {
            Some((end, _)) => format!("{}…", &self.name[..end]),
            None => self.name.clone(),
        }
    }

    fn tooltip(&self) -> String {
        let mut text = format!("{} · {}", self.short_name(), self.place());
        if let Some((added, removed)) = self.changed {
            text.push_str(&format!(" · +{added} -{removed}"));
        }
        if let Some(state) = self.status.label() {
            text.push_str(&format!(" · {state}"));
        }
        text
    }
}

pub(super) fn leaves(node: &SplitNode, out: &mut Vec<PaneId>) {
    match node {
        SplitNode::Leaf(pane) => out.push(*pane),
        SplitNode::Split { first, second, .. } => {
            leaves(first, out);
            leaves(second, out);
        }
    }
}

/// Every pane of every workspace, in the order of the workspaces and of their split trees.
/// The marked row is the focused pane of `lit`.
fn pane_rows(
    workspaces: &[Workspace],
    lit: Option<WorkspaceId>,
    status: impl Fn(&PaneState) -> WsStatus,
    git: impl Fn(&Path) -> Option<FolderGit>,
) -> Vec<PaneRow> {
    let mut rows = Vec::new();
    for ws in workspaces {
        let mut order = Vec::new();
        leaves(&ws.layout, &mut order);
        for pane in order.iter().filter_map(|id| ws.panes.get(id)) {
            let found = git(&pane.cwd);
            let changed = found.as_ref().map(|g| (g.insertions, g.deletions));
            let folder = pane.cwd.file_name().unwrap_or(pane.cwd.as_os_str());
            rows.push(PaneRow {
                ws: ws.id,
                pane: pane.id,
                agent: pane.agent,
                name: flatten_line(pane.label()),
                folder: flatten_line(&folder.to_string_lossy()),
                branch: found.and_then(|g| g.branch),
                changed: changed.filter(|&lines| lines != (0, 0)),
                unread: pane.notification.is_some(),
                status: status(pane),
                marked: lit == Some(ws.id) && ws.active_pane == pane.id,
            });
        }
    }
    rows
}

/// The app has no agent logos: an agent shows two letters, any other pane an icon.
fn agent_letters(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "Cl",
        AgentKind::Codex => "Cx",
        AgentKind::Agy => "Ag",
    }
}

fn pane_mark(t: Theme, agent: Option<AgentKind>) -> gpui::AnyElement {
    match agent {
        Some(agent) => div()
            .font_family("Consolas")
            .text_size(px(10.))
            .text_color(t.text_secondary())
            .child(agent_letters(agent))
            .into_any_element(),
        None => icons::icon(icons::SOLID, 13., t.icon()).into_any_element(),
    }
}

/// The sidebar card shared by workspace rows and the Code Peek entry.
pub(super) fn sidebar_card(t: Theme, lit: bool) -> Div {
    div()
        .h(px(42.))
        .flex_shrink_0()
        .px(Space::sm())
        .gap(Space::sm())
        .rounded(Radius::md())
        .border_1()
        .border_color(gpui::transparent_black())
        .when(lit, |el| el.bg(t.bg_card_active()))
        .hover(|s| s.bg(t.bg_card_active()))
        .cursor_pointer()
        .flex()
        .items_center()
        .text_xs()
        .text_color(t.text_primary())
}

fn panes_label(count: usize) -> String {
    format!("Panes\u{2002}{count}")
}

/// The 24px logo tile on a sidebar card.
pub(super) fn sidebar_tile(t: Theme) -> Div {
    div()
        .size(px(24.))
        .flex_shrink_0()
        .rounded(Radius::sm())
        .bg(t.bg_card_active())
        .flex()
        .items_center()
        .justify_center()
}

/// The heading above a palette row: it opens a group, and only while nothing is searched.
fn palette_heading(
    query: &str,
    previous: Option<&PaletteAction>,
    action: &PaletteAction,
) -> Option<&'static str> {
    let group = |action: &PaletteAction| match action {
        PaletteAction::FocusPane(..) => "Panes",
        _ => "Commands",
    };
    let heading = group(action);
    (query.is_empty() && previous.map(group) != Some(heading)).then_some(heading)
}

fn palette_icon(action: &PaletteAction, color: gpui::Rgba) -> gpui::Svg {
    let path = match action {
        PaletteAction::NewPane => icons::PLUS,
        PaletteAction::NewWorktree => icons::BRANCH,
        PaletteAction::SplitRight => icons::SPLIT_RIGHT,
        PaletteAction::SplitDown => icons::SPLIT_DOWN,
        PaletteAction::ToggleBarn => icons::BARN,
        PaletteAction::ToggleDiff => icons::DIFF,
        PaletteAction::CodePeek => icons::CODE_PEEK,
        PaletteAction::ToggleGlass => icons::GLASS,
        PaletteAction::ToggleSync => icons::SYNC,
        PaletteAction::ToggleZoom => icons::ZOOM,
        PaletteAction::ToggleZen => icons::ZEN,
        PaletteAction::NextUnread => icons::DOT,
        PaletteAction::CopyBuffer => icons::FILE_TEXT,
        PaletteAction::ScrollBottom => icons::ARROW_RIGHT,
        PaletteAction::ClosePane => icons::CLOSE,
        PaletteAction::FocusPane(..) => icons::SOLID,
    };
    let glyph = icons::icon(path, 15., color);
    if *action == PaletteAction::ScrollBottom {
        glyph.with_transformation(Transformation::rotate(turns(0.25)))
    } else {
        glyph
    }
}

impl ArvineView {
    /// The highlighted row of command search: the stored one, limited to what matches now.
    pub(super) fn palette_row(&self) -> usize {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let open: Vec<_> = mgr.workspaces().into_iter().cloned().collect();
        let all = name_branches(build_palette_entries(&open), &open, |dir| {
            self.folder_git(dir).map(|g| g.branch)
        });
        let count = filter_palette(&all, &self.palette_query).len();
        self.palette_selected.min(count.saturating_sub(1))
    }

    pub(super) fn render_palette_overlay(
        &self,
        workspaces: &[Workspace],
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let all = name_branches(build_palette_entries(workspaces), workspaces, |dir| {
            self.folder_git(dir).map(|g| g.branch)
        });
        let filtered = filter_palette(&all, &self.palette_query);
        let total_matches = filtered.len();
        let matches: Vec<_> = filtered.into_iter().cloned().collect();
        let selected = self.palette_selected.min(matches.len().saturating_sub(1));
        let query_display = if self.palette_query.is_empty() {
            "Type a command or pane...".to_string()
        } else {
            format!("{}█", self.palette_query)
        };
        let mut previous = None;
        let last = matches.len().saturating_sub(1);

        div()
            .id("palette-backdrop")
            .occlude()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .bg(t.scrim(0x66))
            .flex()
            .flex_col()
            .items_center()
            .px(px(12.))
            .pt(px(64.))
            .pb(px(12.))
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
                    .w(px(640.))
                    .max_w_full()
                    .max_h(px(520.))
                    .min_h(px(0.))
                    .bg(t.bg_floating())
                    .shadow_lg()
                    .border_1()
                    .border_color(t.border())
                    .rounded(Radius::lg())
                    .flex()
                    .flex_col()
                    .child(sheen(Radius::lg() - px(1.), t.light))
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(14.))
                            .border_b_1()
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
                                    .child(icons::icon(icons::SEARCH, 14., t.icon()))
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
                    .child(
                        div()
                            .id("palette-list")
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .track_scroll(&self.palette_scroll)
                            .flex()
                            .flex_col()
                            .px(px(8.))
                            .gap(px(2.))
                            .when(matches.is_empty(), |el| {
                                el.child(
                                    div()
                                        .py(Space::md() + px(8.))
                                        .flex()
                                        .justify_center()
                                        .text_xs()
                                        .text_color(t.text_muted())
                                        .child("No matching commands or panes"),
                                )
                            })
                            .children(matches.into_iter().enumerate().map(|(idx, entry)| {
                                let action = entry.action.clone();
                                let heading = palette_heading(
                                    &self.palette_query,
                                    previous.replace(entry.action.clone()).as_ref(),
                                    &entry.action,
                                );
                                let row = div()
                                    .id(("palette-item", idx))
                                    .px(px(12.))
                                    .py(px(8.))
                                    .rounded(Radius::md())
                                    .when(idx == selected, |el| el.bg(t.bg_card_active()))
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
                                    .gap(Space::sm())
                                    .child(palette_icon(&entry.action, t.icon()))
                                    .child(
                                        div()
                                            .min_w(px(0.))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(13.))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(t.text_primary())
                                            .child(flatten_line(&entry.title)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .ml(px(12.) - Space::sm())
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(12.))
                                            .text_color(t.text_muted())
                                            .child(flatten_line(&entry.subtitle)),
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
                                    });
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .when(idx == 0, |el| el.pt(px(8.)))
                                    .when(idx == last, |el| el.pb(px(8.)))
                                    .when_some(heading, |el, heading| {
                                        el.child(
                                            div()
                                                .px(px(12.))
                                                .pt(px(8.))
                                                .pb(px(4.))
                                                .text_size(px(11.))
                                                .text_color(t.text_muted())
                                                .child(heading),
                                        )
                                    })
                                    .child(row)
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
            .w_full()
            .flex()
            .flex_col()
            .gap(Space::sm())
            .text_xs()
            .child(
                div().flex().flex_row().justify_end().child(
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
                                            s.bg(t.bg_card_active()).text_color(t.text_primary())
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
                        .child(
                            div().text_color(t.text_muted()).child(
                                "Agent tool hooks and pane activity appear here automatically.",
                            ),
                        )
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

    /// The rows, and whether any review waits, also one whose pane is closed.
    fn sidebar_rows(
        &self,
        workspaces: &[Workspace],
        lit: Option<WorkspaceId>,
    ) -> (Vec<PaneRow>, bool) {
        let in_review = self.panes_in_review();
        let rows = pane_rows(
            workspaces,
            lit,
            |pane| self.pane_status_of(pane, &in_review),
            |dir| self.folder_git(dir),
        );
        (rows, !in_review.is_empty())
    }

    /// A click on a row or tile: its workspace and pane become the focused ones, in view.
    pub(super) fn show_pane(
        &mut self,
        ws: WorkspaceId,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let _ = mgr.focus_pane(ws, pane);
        drop(mgr);
        self.wiring.tab.leave();
        self.rename_edit = None;
        self.reveal_again();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn render_sidebar(
        &self,
        workspaces: &[Workspace],
        active_ws_id: Option<WorkspaceId>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let (rows, waiting) = self.sidebar_rows(workspaces, active_ws_id);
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
            .child(sheen(px(0.), t.light))
            .child(
                div()
                    .px(Space::xs())
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(t.text_muted())
                    .child(panes_label(rows.len()))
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
                                crate::shortcuts::tip("New pane", Some(AppShortcut::NewWorkspace)),
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.spawn_new_workspace(window, cx)
                                }),
                            )
                            .child(icons::icon(icons::PLUS, 12., t.icon())),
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
                    .children(rows.iter().map(|row| {
                        let (ws_id, pane_id) = (row.ws, row.pane);
                        let label = self.sidebar_label(pane_id, &row.name);
                        let name = row.name.clone();
                        let editing = self
                            .rename_edit
                            .as_ref()
                            .is_some_and(|(e, _)| e.ws == pane_id);
                        let number = div()
                            .flex()
                            .items_center()
                            .gap(Space::xs())
                            .group_hover("pane-row", |s| s.invisible())
                            .map(|el| match row.changed {
                                _ if row.unread => {
                                    el.child(icons::icon(icons::DOT, 12., t.text_primary()))
                                }
                                Some((added, removed)) => el
                                    .child(
                                        div().text_color(t.diff_add()).child(format!("+{added}")),
                                    )
                                    .child(
                                        div().text_color(t.diff_del()).child(format!("-{removed}")),
                                    ),
                                None => el,
                            });
                        let close = div()
                            .id(("row-close", pane_id))
                            .absolute()
                            .right(px(0.))
                            .px(px(3.))
                            .invisible()
                            .group_hover("pane-row", |s| s.visible())
                            .cursor_pointer()
                            .tooltip(tip(t, "Close pane".to_string()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    // The next row moves under the pointer after a close.
                                    if ev.click_count > 1 {
                                        return cx.stop_propagation();
                                    }
                                    cx.stop_propagation();
                                    this.close_pane_or_workspace(ws_id, pane_id, window, cx);
                                }),
                            )
                            .child(icons::icon(icons::CLOSE, 12., t.icon()));
                        sidebar_card(t, row.marked)
                            .group("pane-row")
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    this.show_pane(ws_id, pane_id, window, cx);
                                    if ev.click_count >= 2 {
                                        this.begin_rename(pane_id, &name);
                                    }
                                }),
                            )
                            .child(
                                self.ring(
                                    row.status,
                                    sidebar_tile(t).child(pane_mark(t, row.agent)),
                                )
                                .id(("row-logo", pane_id))
                                .tooltip(tip(t, row.tooltip())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .flex_col()
                                    .child(div().map(|el| {
                                        if editing {
                                            // Right-aligned overflow keeps the caret in view.
                                            el.flex()
                                                .justify_end()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(div().flex_shrink_0().mr_auto().child(label))
                                        } else {
                                            el.truncate().child(label)
                                        }
                                    }))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(t.text_muted())
                                            .child(row.place()),
                                    ),
                            )
                            .child(
                                div()
                                    .relative()
                                    .flex_shrink_0()
                                    .min_w(px(18.))
                                    // A clean pane has no number; the close button still
                                    // needs a centred place.
                                    .h(px(20.))
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .child(number)
                                    .child(close),
                            )
                    }))
                    .children(self.render_sidebar_entry(false, waiting, cx)),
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
        let (rows, waiting) = self.sidebar_rows(workspaces, active_ws_id);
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
            .child(sheen(px(0.), t.light))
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
                    .children(rows.iter().map(|row| {
                        let (ws_id, pane_id) = (row.ws, row.pane);
                        let tile = div()
                            .id(("pane-compact", pane_id))
                            .size(px(32.))
                            .flex_shrink_0()
                            .rounded(Radius::sm())
                            .bg(if row.marked {
                                t.bg_card_active()
                            } else {
                                t.bg_card()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(tip(t, row.tooltip()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.show_pane(ws_id, pane_id, window, cx)
                                }),
                            )
                            .child(pane_mark(t, row.agent));
                        self.ring(row.status, tile)
                    }))
                    .children(self.render_sidebar_entry(true, waiting, cx)),
            )
            .into_any_element()
    }

    /// The Code Peek entry. While a review waits it is there also if Code Peek was never opened,
    /// in the review colour, and leads to that review: its pane may be closed, so no row does.
    fn render_sidebar_entry(
        &self,
        compact: bool,
        waiting: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !waiting {
            return self.render_peek_entry(compact, cx);
        }
        let t = self.theme;
        let shown = self.wiring.tab.shown();
        let entry = if compact {
            div()
                .id("peek-tab")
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
                .tooltip(tip(t, "Code Peek: a review waits".to_string()))
                .child(icons::code_peek(20.))
        } else {
            sidebar_card(t, shown)
                .id("peek-tab")
                .gap(px(10.))
                .child(sidebar_tile(t).child(icons::code_peek(16.)))
                .child("Code Peek")
        };
        let entry = entry.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.rename_edit = None;
                // Else a pull request's file picked earlier would show instead of the review.
                this.wiring.pr_list.deselect();
                this.open_held(cx);
            }),
        );
        Some(self.ring(WsStatus::Review, entry).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use arvine_mux::git::FolderGit;
    use arvine_mux::workspace::{
        AgentKind, PaneId, SplitAxis, Workspace, WorkspaceId, WorkspaceManager,
    };

    use super::{agent_letters, palette_heading, pane_rows, panes_label, PaneRow, WsStatus};
    use crate::palette::{build_palette_entries, filter_palette, PaletteAction};

    fn open(mgr: &WorkspaceManager) -> Vec<Workspace> {
        mgr.workspaces().into_iter().cloned().collect()
    }

    fn rows(workspaces: &[Workspace], lit: Option<WorkspaceId>) -> Vec<PaneRow> {
        pane_rows(workspaces, lit, |_| WsStatus::Idle, |_| None)
    }

    fn ids(rows: &[PaneRow]) -> Vec<(WorkspaceId, PaneId)> {
        rows.iter().map(|r| (r.ws, r.pane)).collect()
    }

    #[test]
    fn rows_follow_the_workspaces_and_their_split_trees() {
        let mut mgr = WorkspaceManager::new();
        assert!(rows(&open(&mgr), None).is_empty(), "no panes");

        let (one, a) = mgr.create_workspace("one", PathBuf::from("x"));
        assert_eq!(ids(&rows(&open(&mgr), Some(one))), [(one, a)]);

        let b = mgr
            .split_pane(one, a, SplitAxis::Horizontal)
            .expect("split");
        // Splitting `a` again puts `c` under it: before `b`, though made after it.
        let c = mgr.split_pane(one, a, SplitAxis::Vertical).expect("split");
        let (two, mut last) = mgr.create_workspace("two", PathBuf::from("x"));
        let mut want = vec![(one, a), (one, c), (one, b), (two, last)];
        for _ in 0..16 {
            last = mgr
                .split_pane(two, last, SplitAxis::Horizontal)
                .expect("split");
            want.push((two, last));
        }
        assert_eq!(want.len(), 20);
        assert_eq!(ids(&rows(&open(&mgr), Some(two))), want);
    }

    #[test]
    fn only_the_focused_pane_of_the_lit_workspace_is_marked() {
        let mut mgr = WorkspaceManager::new();
        let (one, a) = mgr.create_workspace("one", PathBuf::from("x"));
        let b = mgr
            .split_pane(one, a, SplitAxis::Horizontal)
            .expect("split");
        let (two, c) = mgr.create_workspace("two", PathBuf::from("x"));
        mgr.focus_pane(one, b).expect("focus");
        // No workspace is lit while Code Peek is shown.
        for (lit, want) in [(Some(one), vec![b]), (Some(two), vec![c]), (None, vec![])] {
            let marked: Vec<_> = rows(&open(&mgr), lit)
                .iter()
                .filter(|r| r.marked)
                .map(|r| r.pane)
                .collect();
            assert_eq!(marked, want, "lit {lit:?}");
        }
    }

    #[test]
    fn a_row_names_the_folder_the_branch_and_the_changed_lines() {
        let found = |branch: Option<&str>, insertions, deletions| {
            Some(FolderGit {
                branch: branch.map(str::to_string),
                insertions,
                deletions,
            })
        };
        let long = "n".repeat(500);
        let root = Path::new("/");
        let nested = Path::new("top").join("repo");
        let unicode = Path::new("top").join("проект 🦀");
        // (folder, its git data, place, changed lines)
        let table = [
            (nested.as_path(), None, "repo", None),
            (&nested, found(Some("main"), 0, 0), "repo · main", None),
            (
                &nested,
                found(Some("a/b"), 3, 0),
                "repo · a/b",
                Some((3, 0)),
            ),
            (&nested, found(None, 0, 2), "repo", Some((0, 2))),
            (
                &unicode,
                found(Some("ветка"), 1, 1),
                "проект 🦀 · ветка",
                Some((1, 1)),
            ),
            (root, None, "/", None),
        ];
        for name in ["pane", long.as_str(), "名前 🚀"] {
            for (dir, git, place, changed) in &table {
                let mut mgr = WorkspaceManager::new();
                let (ws, a) = mgr.create_workspace("w", dir.to_path_buf());
                // The same folder twice gives two rows that say the same.
                mgr.split_pane(ws, a, SplitAxis::Horizontal).expect("split");
                let mut open = open(&mgr);
                for pane in open[0].panes.values_mut() {
                    pane.name = Some(name.to_string());
                }
                let got = pane_rows(
                    &open,
                    None,
                    |_| WsStatus::Idle,
                    |asked| git.clone().filter(|_| asked == *dir),
                );
                assert_eq!(got.len(), 2);
                for row in got {
                    assert_eq!(row.name, name);
                    assert_eq!(row.place(), *place);
                    assert_eq!(row.changed, *changed, "{place}");
                }
            }
        }
    }

    #[test]
    fn names_stay_on_one_line_and_each_pane_has_its_own_notice_and_status() {
        let mut mgr = WorkspaceManager::new();
        let (ws, a) = mgr.create_workspace("w", PathBuf::from("x"));
        let b = mgr.split_pane(ws, a, SplitAxis::Horizontal).expect("split");
        mgr.notify_pane_as(ws, b, None, "done".into(), None)
            .expect("notify");
        let mut open = open(&mgr);
        let pane = open[0].panes.get_mut(&a).expect("pane");
        pane.title = "two\nlines".into();
        pane.agent = Some(AgentKind::Codex);
        let got = pane_rows(
            &open,
            None,
            |p| {
                if p.id == a {
                    WsStatus::Working
                } else {
                    WsStatus::Idle
                }
            },
            |_| None,
        );
        assert_eq!(got[0].name, "two lines");
        assert_eq!(got[0].agent, Some(AgentKind::Codex));
        assert_eq!((got[0].unread, got[0].status), (false, WsStatus::Working));
        assert_eq!(got[0].tooltip(), "two lines · x · working");
        assert_eq!((got[1].unread, got[1].status), (true, WsStatus::Idle));
    }

    #[test]
    fn each_pane_gets_the_data_of_its_own_folder_and_a_one_line_name() {
        let breaks = ["\n", "\r", "\t", "\u{85}", "\u{2028}", "\u{2029}", "\x1b"];
        let dirs = ["top/a", "top/b", "other/a"];
        let mut mgr = WorkspaceManager::new();
        let (ws, mut last) = mgr.create_workspace("w", PathBuf::from("x"));
        for _ in 1..dirs.len() {
            last = mgr
                .split_pane(ws, last, SplitAxis::Horizontal)
                .expect("split");
        }
        for cut in breaks {
            let mut open = open(&mgr);
            for (pane, dir) in open[0].panes.values_mut().zip(dirs) {
                pane.cwd = PathBuf::from(dir);
                pane.title = format!("{cut}two{cut}{cut}words{cut}");
            }
            let got = pane_rows(
                &open,
                None,
                |_| WsStatus::Idle,
                |dir| {
                    Some(FolderGit {
                        branch: Some(dir.to_string_lossy().into_owned()),
                        insertions: dir.to_string_lossy().len(),
                        deletions: 0,
                    })
                },
            );
            let places: Vec<_> = got.iter().map(PaneRow::place).collect();
            assert_eq!(places, ["a · top/a", "b · top/b", "a · other/a"]);
            let lines: Vec<_> = got.iter().map(|r| r.changed).collect();
            assert_eq!(lines, dirs.map(|d| Some((d.len(), 0))));
            for row in got {
                assert_eq!(row.name, " two  words ", "{cut:?}");
            }
        }
    }

    #[test]
    fn the_tooltip_has_the_changed_lines_and_each_agent_its_letters() {
        let mut mgr = WorkspaceManager::new();
        mgr.create_workspace("w", PathBuf::from("x"));
        let git = FolderGit {
            branch: Some("main".into()),
            insertions: 4,
            deletions: 5,
        };
        let got = pane_rows(
            &open(&mgr),
            None,
            |_| WsStatus::NeedsInput,
            |_| Some(git.clone()),
        );
        let want = format!("{} · x · main · +4 -5 · needs input", got[0].name);
        assert_eq!(got[0].tooltip(), want);
        let agents = [AgentKind::Claude, AgentKind::Codex, AgentKind::Agy];
        assert_eq!(agents.map(agent_letters), ["Cl", "Cx", "Ag"]);
    }

    #[test]
    fn tooltips_shorten_a_long_name_and_keep_the_rest_whole() {
        let folder = "f".repeat(100);
        let branch = "b".repeat(100);
        let at_limit = "é".repeat(48);
        // (name, the name as a tooltip shows it)
        let table = [
            ("pane".to_string(), "pane".to_string()),
            ("n".repeat(48), "n".repeat(48)),
            ("n".repeat(49), format!("{}…", "n".repeat(48))),
            ("n".repeat(1000), format!("{}…", "n".repeat(48))),
            (at_limit.clone(), at_limit.clone()),
            (format!("{at_limit}é"), format!("{at_limit}…")),
            ("🚀".repeat(1000), format!("{}…", "🚀".repeat(48))),
        ];
        for (name, shown) in table {
            let mut mgr = WorkspaceManager::new();
            mgr.create_workspace("w", PathBuf::from(&folder));
            let mut open = open(&mgr);
            for pane in open[0].panes.values_mut() {
                pane.name = Some(name.clone());
            }
            let git = |_: &Path| {
                Some(FolderGit {
                    branch: Some(branch.clone()),
                    insertions: 4,
                    deletions: 5,
                })
            };
            for (status, state) in [
                (WsStatus::Idle, ""),
                (WsStatus::NeedsInput, " · needs input"),
            ] {
                let got = pane_rows(&open, None, |_| status, git);
                assert_eq!(got[0].name, name, "the row keeps the whole name");
                assert_eq!(
                    got[0].tooltip(),
                    format!("{shown} · {folder} · {branch} · +4 -5{state}")
                );
            }
        }
    }

    #[test]
    fn built_lists_of_any_size_get_one_heading_per_group() {
        let mut manager = arvine_mux::workspace::WorkspaceManager::new();
        for workspaces in 0..5 {
            let open: Vec<_> = manager.workspaces().into_iter().cloned().collect();
            assert_eq!(open.len(), workspaces);
            let entries = build_palette_entries(&open);
            for query in ["", " ", "pane", "Focus", "zzzz"] {
                let shown = filter_palette(&entries, query);
                let first_target = shown.iter().position(|e| e.title.starts_with("Focus Pane"));
                let mut previous = None;
                let got: Vec<_> = shown
                    .iter()
                    .filter_map(|e| {
                        let heading = palette_heading(query, previous, &e.action);
                        previous = Some(&e.action);
                        heading.map(|h| (h, e.title.as_str()))
                    })
                    .collect();
                let mut want = Vec::new();
                if query.is_empty() {
                    want.push(("Commands", shown[0].title.as_str()));
                    want.extend(first_target.map(|i| ("Panes", shown[i].title.as_str())));
                }
                assert_eq!(got, want, "{workspaces} workspaces, query {query:?}");
            }
            manager.create_workspace(format!("ws{workspaces}"), std::env::temp_dir());
        }
    }

    #[test]
    fn a_rows_logo_has_the_compact_tiles_tooltip() {
        let source: String = include_str!("panels.rs")
            .split("mod tests")
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        let need = r#".id(("row-logo",pane_id)).tooltip(tip(t,row.tooltip())),"#;
        assert!(source.contains(need), "missing {need}");
    }

    /// The caret ends the label, so only the row being renamed keeps its right end in view.
    #[test]
    fn only_the_renamed_row_shows_the_end_of_its_name() {
        let source: String = include_str!("panels.rs")
            .split("mod tests")
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        for need in [
            "letediting=self.rename_edit.as_ref().is_some_and(|(e,_)|e.ws==pane_id);",
            ".child(div().map(|el|{ifediting{",
            "el.flex().justify_end().overflow_hidden().whitespace_nowrap()\
             .child(div().flex_shrink_0().mr_auto().child(label))",
            "}else{el.truncate().child(label)}})).child(div().truncate()\
             .text_color(t.text_muted()).child(row.place()),)",
        ] {
            let need: String = need.split_whitespace().collect();
            assert!(source.contains(&need), "missing {need}");
        }
    }

    /// Padding on the list itself would be scrolled past by `scroll_to_item(0)`.
    #[test]
    fn the_lists_top_and_bottom_space_is_on_its_end_children() {
        let source: String = include_str!("panels.rs")
            .split("mod tests")
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        for need in [
            ".px(px(8.)).gap(px(2.))",
            ".when(idx==0,|el|el.pt(px(8.)))",
            ".when(idx==last,|el|el.pb(px(8.)))",
            ".pt(px(64.)).pb(px(12.))",
        ] {
            assert!(source.contains(need), "missing {need}");
        }
        assert!(!source.contains(".p(px(8.)).gap(px(2.))"));
    }

    #[test]
    fn a_heading_opens_each_group_of_the_unsearched_list() {
        let other = PaletteAction::FocusPane(2, 3);
        let pane = PaletteAction::FocusPane(1, 2);
        let (new, close) = (PaletteAction::NewPane, PaletteAction::ClosePane);
        let (cmds, targets) = (Some("Commands"), Some("Panes"));
        for (previous, action, heading) in [
            (None, &new, cmds),
            (Some(&new), &close, None),
            (Some(&close), &pane, targets),
            (Some(&other), &pane, None),
            (Some(&pane), &other, None),
            (None, &other, targets),
        ] {
            assert_eq!(palette_heading("", previous, action), heading, "{action:?}");
            for query in ["a", " ", "split"] {
                assert_eq!(palette_heading(query, previous, action), None, "{query:?}");
            }
        }
    }

    /// The built list has its commands first, so one walk of it gives one heading.
    #[test]
    fn the_command_list_has_one_commands_heading_at_the_top() {
        let entries = build_palette_entries(&[]);
        let mut previous = None;
        for (idx, entry) in entries.iter().enumerate() {
            let heading = palette_heading("", previous, &entry.action);
            assert_eq!(heading, (idx == 0).then_some("Commands"), "{}", entry.title);
            previous = Some(&entry.action);
        }
    }

    /// The first click moves the next row under the pointer, so a repeated one closes nothing.
    #[test]
    fn a_rows_close_button_closes_on_a_first_click_only() {
        let source: String = include_str!("panels.rs")
            .split("mod tests")
            .next()
            .unwrap_or_default()
            .lines()
            .map(|l| l.split("//").next().unwrap_or_default())
            .flat_map(str::split_whitespace)
            .collect();
        let button = source
            .split_once("(\"row-close\",pane_id)")
            .and_then(|(_, rest)| rest.split_once("icons::CLOSE"))
            .map(|(button, _)| button)
            .unwrap_or_default();
        // A repeated click is still swallowed, or it would reach the row and focus its pane.
        let guarded = "cx.listener(move|this,ev:&MouseDownEvent,window,cx|{\
            ifev.click_count>1{returncx.stop_propagation();}\
            cx.stop_propagation();\
            this.close_pane_or_workspace(ws_id,pane_id,window,cx);}";
        assert!(button.contains(guarded), "{button}");
        assert_eq!(button.matches("close_pane_or_workspace(").count(), 1);
    }

    #[test]
    fn panes_label_shows_the_count() {
        for count in [0, 1, 12] {
            assert_eq!(panes_label(count), format!("Panes\u{2002}{count}"));
        }
    }
}
