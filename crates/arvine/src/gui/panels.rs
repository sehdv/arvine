use std::time::Duration;

use arvine_mux::flatten_line;
use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{
    canvas, div, point, prelude::*, px, turns, Context, Div, MouseButton, MouseDownEvent,
    PathBuilder, Transformation, Window,
};

use super::sheen::sheen;
use crate::gui::canvas::agent_breakdown;
use crate::gui::tooltips::tip;
use crate::gui::{feed_view, icons, ArvineView, MENUBAR_PX, SIDEBAR_COMPACT_W_PX, STATUS_BAR_PX};
use crate::palette::{build_palette_entries, filter_palette, PaletteAction};
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space, Theme};

/// How long the pointer stays over the collapsed strip before the sidebar opens.
const HOVER_REST: Duration = Duration::from_millis(300);

#[derive(Debug, PartialEq)]
enum HoverStep {
    Keep,
    Start,
    Cancel,
    Close,
}

/// `over` means the strip while the sidebar is shut and all of it once open.
fn hover_step(open: bool, waiting: bool, over: bool, allowed: bool) -> HoverStep {
    match (open, over && allowed) {
        (true, false) => HoverStep::Close,
        (false, true) if !waiting => HoverStep::Start,
        (false, false) if waiting => HoverStep::Cancel,
        _ => HoverStep::Keep,
    }
}

/// Whether `y` is between the menu bar and the status bar.
pub(super) fn in_band(y: f32, viewport_h: f32) -> bool {
    y >= MENUBAR_PX && y <= viewport_h - STATUS_BAR_PX
}

/// Whether the pointer is over the strip of the shut sidebar.
fn over_strip(x: f32, y: f32, viewport_h: f32) -> bool {
    in_band(y, viewport_h) && (0.0..=SIDEBAR_COMPACT_W_PX).contains(&x)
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

fn workspaces_label(count: usize) -> String {
    format!("Workspaces\u{2002}{count}")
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
        PaletteAction::FocusWorkspace(_) | PaletteAction::FocusPane(..) => "Workspaces and panes",
        _ => "Commands",
    };
    let heading = group(action);
    (query.is_empty() && previous.map(group) != Some(heading)).then_some(heading)
}

fn palette_icon(action: &PaletteAction, color: gpui::Rgba) -> gpui::Svg {
    let path = match action {
        PaletteAction::NewWorkspace => icons::PLUS,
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
        PaletteAction::FocusWorkspace(_) => icons::SIDEBAR,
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
        let all = build_palette_entries(&open);
        let count = filter_palette(&all, &self.palette_query).len();
        self.palette_selected.min(count.saturating_sub(1))
    }

    pub(super) fn render_palette_overlay(
        &self,
        workspaces: &[Workspace],
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let all = build_palette_entries(workspaces);
        let filtered = filter_palette(&all, &self.palette_query);
        let total_matches = filtered.len();
        let matches: Vec<_> = filtered.into_iter().cloned().collect();
        let selected = self.palette_selected.min(matches.len().saturating_sub(1));
        let query_display = if self.palette_query.is_empty() {
            "Type a command, workspace, or pane...".to_string()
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
                                        .child("No matching commands, workspaces, or panes"),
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
        let in_review = self.workspaces_in_review();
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
                    .child(workspaces_label(workspaces.len()))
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
                    .children(workspaces.iter().map(|ws| {
                        let ws_id = ws.id;
                        let ws_name = ws.name.clone();
                        let is_active = Some(ws_id) == active_ws_id;
                        let status = self.status_of(ws, &in_review);
                        let logo_tip = match status.label() {
                            Some(state) => format!("{} · {state}", ws.name),
                            None => ws.name.clone(),
                        };
                        let editing = matches!(&self.rename_edit, Some(e) if e.ws == ws_id);
                        let label = self.sidebar_label(ws_id, &ws.name);
                        sidebar_card(t, is_active)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    let mut mgr =
                                        this.manager.lock().unwrap_or_else(|e| e.into_inner());
                                    let _ = mgr.select_workspace(ws_id);
                                    drop(mgr);
                                    this.wiring.tab.leave();
                                    this.rename_edit = None;
                                    if ev.click_count >= 2 {
                                        this.begin_rename(ws_id, &ws_name);
                                    }
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        self.ring(
                                            status,
                                            sidebar_tile(t)
                                                .font_family("Consolas")
                                                .text_size(px(10.))
                                                .text_color(t.text_secondary())
                                                .child(workspace_initials(&ws.name)),
                                        )
                                        .id(("ws-logo", ws_id))
                                        .tooltip(tip(t, logo_tip)),
                                    )
                                    .child(div().flex_1().min_w(px(0.)).map(|el| {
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
                                    })),
                            )
                            .child(
                                div()
                                    .id(("ws-close", ws_id))
                                    .flex_shrink_0()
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
                                    .child(icons::icon(icons::CLOSE, 12., t.icon())),
                            )
                    }))
                    .children(self.render_peek_entry(false, cx)),
            )
            .into_any_element()
    }

    fn may_hover_open(&self) -> bool {
        !self.zen_mode
            && !self.show_sidebar
            && !self.show_view_settings
            && !self.show_menu
            && !self.show_palette
            && !self.dragging_opacity
    }

    /// Opens the sidebar after a rest over the strip and closes it at once.
    pub(super) fn hover_sidebar(
        &mut self,
        over: bool,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A held button (a drag) never opens it but leaves an open one alone.
        let allowed = self.may_hover_open() && (self.sidebar_hover || !held);
        let waiting = self.sidebar_rest.is_some();
        match hover_step(self.sidebar_hover, waiting, over, allowed) {
            HoverStep::Keep => {}
            HoverStep::Cancel => self.sidebar_rest = None,
            HoverStep::Close => {
                self.sidebar_hover = false;
                cx.notify();
            }
            HoverStep::Start => {
                self.sidebar_rest = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(HOVER_REST).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.sidebar_rest = None;
                        // A keyboard overlay, leaving the window or a jump onto
                        // a floating panel sends no move.
                        let at = window.mouse_position();
                        let height = f32::from(window.viewport_size().height);
                        if window.is_window_hovered()
                            && this.may_hover_open()
                            && over_strip(f32::from(at.x), f32::from(at.y), height)
                        {
                            this.sidebar_hover = true;
                            cx.notify();
                        }
                    });
                }));
            }
        }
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
            // A press waits again from its release, so the icon stays under it.
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.sidebar_rest = None))
            .capture_any_mouse_up(
                cx.listener(|this, _, window, cx| this.hover_sidebar(true, false, window, cx)),
            )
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
                    .children(workspaces.iter().map(|ws| {
                        let ws_id = ws.id;
                        let is_active = Some(ws_id) == active_ws_id;
                        let status = self.status_of(ws, &in_review);
                        let initials = workspace_initials(&ws.name);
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
                        if let Some(state) = status.label() {
                            tip_text.push_str(&format!(" · {state}"));
                        }

                        let tile = div()
                            .id(("ws-compact", ws_id))
                            .size(px(32.))
                            .flex_shrink_0()
                            .rounded(Radius::sm())
                            .bg(if is_active {
                                t.bg_card_active()
                            } else {
                                t.bg_card()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family("Consolas")
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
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
                                    this.wiring.tab.leave();
                                    this.rename_edit = None;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                }),
                            )
                            .child(initials);
                        self.ring(status, tile)
                    }))
                    .children(self.render_peek_entry(true, cx)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        hover_step, in_band, over_strip, palette_heading, workspace_initials, workspaces_label,
        HoverStep,
    };
    use crate::palette::{build_palette_entries, filter_palette, PaletteAction};

    #[test]
    fn built_lists_of_any_size_get_one_heading_per_group() {
        let mut manager = arvine_mux::workspace::WorkspaceManager::new();
        for workspaces in 0..5 {
            let open: Vec<_> = manager.workspaces().into_iter().cloned().collect();
            assert_eq!(open.len(), workspaces);
            let entries = build_palette_entries(&open);
            for query in ["", " ", "pane", "Switch", "zzzz"] {
                let shown = filter_palette(&entries, query);
                let first_target = shown.iter().position(|e| {
                    e.title.starts_with("Switch Workspace") || e.title.starts_with("Focus Pane")
                });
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
                    want.extend(
                        first_target.map(|i| ("Workspaces and panes", shown[i].title.as_str())),
                    );
                }
                assert_eq!(got, want, "{workspaces} workspaces, query {query:?}");
            }
            manager.create_workspace(format!("ws{workspaces}"), std::env::temp_dir());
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
        let workspace = PaletteAction::FocusWorkspace(1);
        let pane = PaletteAction::FocusPane(1, 2);
        let (new, close) = (PaletteAction::NewWorkspace, PaletteAction::ClosePane);
        let (cmds, targets) = (Some("Commands"), Some("Workspaces and panes"));
        for (previous, action, heading) in [
            (None, &new, cmds),
            (Some(&new), &close, None),
            (Some(&close), &workspace, targets),
            (Some(&close), &pane, targets),
            (Some(&workspace), &pane, None),
            (Some(&pane), &workspace, None),
            (None, &workspace, targets),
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

    #[test]
    fn the_sidebar_waits_before_it_opens_and_closes_at_once() {
        use HoverStep::{Cancel, Close, Keep, Start};
        // open, waiting, over, allowed
        for (state, want, case) in [
            ([false, false, true, true], Start, "enter the strip"),
            ([false, true, true, true], Keep, "move within the strip"),
            ([false, true, false, true], Cancel, "leave early"),
            (
                [false, true, true, false],
                Cancel,
                "overlay, zen or a held button",
            ),
            ([false, false, false, true], Keep, "at rest elsewhere"),
            (
                [false, false, true, false],
                Keep,
                "not allowed over the strip",
            ),
            ([false, false, false, false], Keep, "not allowed elsewhere"),
            (
                [false, true, false, false],
                Cancel,
                "leave as an overlay opens",
            ),
            (
                [true, false, true, true],
                Keep,
                "move within the open sidebar",
            ),
            ([true, false, false, true], Close, "leave the open sidebar"),
            (
                [true, false, true, false],
                Close,
                "overlay over the open sidebar",
            ),
            ([true, false, false, false], Close, "leave under an overlay"),
        ] {
            let [open, waiting, over, allowed] = state;
            assert_eq!(hover_step(open, waiting, over, allowed), want, "{case}");
        }
    }

    #[test]
    fn only_a_pointer_over_the_closed_strip_is_over_it() {
        // x, y, viewport height
        for (at, want, case) in [
            ([24.0, 400.0, 800.0], true, "middle"),
            ([900.0, 400.0, 800.0], false, "jumped to the Overview"),
            ([0.0, 400.0, 800.0], true, "left edge"),
            ([48.0, 400.0, 800.0], true, "right edge"),
            ([48.5, 400.0, 800.0], false, "past the right edge"),
            ([-1.0, 400.0, 800.0], false, "left of the window"),
            ([24.0, 36.0, 800.0], true, "top edge"),
            ([24.0, 35.5, 800.0], false, "menu bar"),
            ([24.0, 768.0, 800.0], true, "bottom edge"),
            ([24.0, 768.5, 800.0], false, "status bar"),
            ([24.0, 500.0, 400.0], false, "below a short window"),
            ([24.0, 900.0, 1000.0], true, "low in a tall window"),
        ] {
            let [x, y, height] = at;
            assert_eq!(over_strip(x, y, height), want, "{case}");
        }
    }

    // Edges, both sides of them and broken values.
    const YS: [f32; 16] = [
        f32::NEG_INFINITY,
        -1.,
        0.,
        35.5,
        36.,
        36.5,
        368.,
        368.5,
        400.,
        767.5,
        768.,
        768.5,
        968.,
        968.5,
        f32::INFINITY,
        f32::NAN,
    ];
    const HEIGHTS: [f32; 11] = [
        -5.,
        0.,
        32.,
        67.,
        68.,
        400.,
        800.,
        1000.,
        2160.,
        f32::INFINITY,
        f32::NAN,
    ];

    /// The band the root handler had: a 36 px menu bar and a 32 px status bar.
    fn old_band(y: f32, height: f32) -> bool {
        (36. ..=height - 32.).contains(&y)
    }

    #[test]
    fn the_band_ends_at_the_bars() {
        let mut cases = 0;
        for height in HEIGHTS {
            for y in YS {
                assert_eq!(in_band(y, height), old_band(y, height), "{y}, {height}");
                cases += 1;
            }
        }
        assert_eq!(cases, 16 * 11);
    }

    #[test]
    fn the_strip_ends_at_the_bars_and_its_width() {
        const N: f32 = f32::NAN;
        const I: f32 = f32::INFINITY;
        let xs = [
            -I, -1e9, -48., -0.5, -0., 0., 0.5, 24., 47.5, 48., 48.5, 236., 900., 1e9, I, N,
        ];
        let mut cases = 0;
        for height in HEIGHTS {
            for y in YS {
                for x in xs {
                    let strip = old_band(y, height) && (0. ..=48.).contains(&x);
                    assert_eq!(over_strip(x, y, height), strip, "{x}, {y}, {height}");
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 16 * 16 * 11);
    }

    #[test]
    fn every_hover_state_obeys_the_rules() {
        for bits in 0..16u8 {
            let [open, waiting, over, allowed] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
            let step = hover_step(open, waiting, over, allowed);
            let here = over && allowed;
            let want_close = open && !here;
            let want_start = !open && here && !waiting;
            let want_cancel = !open && !here && waiting;
            assert_eq!(step == HoverStep::Close, want_close, "{bits:04b}");
            assert_eq!(step == HoverStep::Start, want_start, "{bits:04b}");
            assert_eq!(step == HoverStep::Cancel, want_cancel, "{bits:04b}");
        }
    }

    #[test]
    fn workspaces_label_shows_the_count() {
        for count in [0, 1, 12] {
            assert_eq!(
                workspaces_label(count),
                format!("Workspaces\u{2002}{count}")
            );
        }
    }

    #[test]
    fn workspace_initials_derives_two_letter_monograms() {
        assert_eq!(workspace_initials("hyperglass-gpui"), "HG");
        assert_eq!(workspace_initials("arvine"), "AR");
        assert_eq!(workspace_initials("workspace-2"), "W2");
        assert_eq!(workspace_initials("api_worker/main"), "AW");
        assert_eq!(workspace_initials("---"), "WS");
    }
}
