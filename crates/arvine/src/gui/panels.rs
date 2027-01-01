use arvine_mux::flatten_line;
use arvine_mux::workspace::{SplitAxis, Workspace};
use gpui::{
    canvas, div, point, prelude::*, px, turns, Context, Modifiers, MouseButton, PathBuilder,
    Transformation, Window,
};

use super::sheen::sheen;
use crate::gui::file_search::{name_and_line, Group};
use crate::gui::{feed_view, icons, overview, ArvineView};
use crate::palette::{build_palette_entries, filter_palette, PaletteAction};
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space, Theme};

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

/// The heading above a palette row: it opens a group, and except for files only while nothing
/// is searched.
pub(super) fn palette_heading(
    query: &str,
    previous: Option<&PaletteAction>,
    action: &PaletteAction,
) -> Option<&'static str> {
    let heading = Group::of(action);
    let headed = query.is_empty() || heading == Group::Files;
    (headed && previous.map(Group::of) != Some(heading)).then_some(heading.label())
}

/// Which way Tab steps the groups of command search, `true` for back; none with Ctrl or Alt.
fn chip_step(control: bool, alt: bool, shift: bool) -> Option<bool> {
    (!control && !alt).then_some(shift)
}

/// What command search says when its list is empty.
fn empty_text(group: Group, query: &str) -> &'static str {
    if group == Group::Files && name_and_line(query).is_none() {
        "Type at least two letters of a file name"
    } else {
        "No matching commands, tabs, panes, or files"
    }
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
        // A file's row draws the icon of its type instead.
        PaletteAction::OpenFile { .. } => icons::FILE_TEXT,
    };
    let glyph = icons::icon(path, 15., color);
    if *action == PaletteAction::ScrollBottom {
        glyph.with_transformation(Transformation::rotate(turns(0.25)))
    } else {
        glyph
    }
}

impl ArvineView {
    pub(super) fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_palette = false;
        self.palette_query.clear();
        self.palette_selected = 0;
        self.file_search.close();
        match action {
            PaletteAction::NewWorkspace => self.spawn_new_workspace(window, cx),
            PaletteAction::NewWorktree => self.spawn_worktree_workspace(window, cx),
            PaletteAction::SplitRight => self.split_active(SplitAxis::Horizontal, window, cx),
            PaletteAction::SplitDown => self.split_active(SplitAxis::Vertical, window, cx),
            PaletteAction::ClosePane => self.run_shortcut(AppShortcut::ClosePane, window, cx),
            PaletteAction::CodePeek => self.open_peek(cx),
            PaletteAction::ToggleBarn => {
                self.open_overview_section(overview::Section::Barn, cx);
            }
            PaletteAction::ToggleDiff => {
                self.open_overview_page(overview::OverviewPage::Diff, cx);
            }
            PaletteAction::ToggleGlass => self.toggle_frosted(window, cx),
            PaletteAction::ToggleSync => {
                self.sync_input = !self.sync_input;
                cx.notify();
            }
            PaletteAction::ToggleZoom => self.toggle_zoom(cx),
            PaletteAction::ToggleZen => {
                self.toggle_zen_mode();
                cx.notify();
            }
            PaletteAction::NextUnread => self.jump_next_unread(window, cx),
            PaletteAction::CopyBuffer => self.run_shortcut(AppShortcut::CopyBuffer, window, cx),
            PaletteAction::ScrollBottom => self.scroll_active_pty(false, usize::MAX, cx),
            PaletteAction::FocusWorkspace(ws_id) => {
                self.wiring.tab.leave();
                let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                let _ = mgr.select_workspace(ws_id);
                drop(mgr);
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            PaletteAction::OpenFile { root, path, line } => {
                self.open_file_page(root, path, line, cx);
            }
            PaletteAction::FocusPane(ws_id, pane_id) => {
                self.wiring.tab.leave();
                let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                let _ = mgr.focus_pane(ws_id, pane_id);
                drop(mgr);
                self.reveal_again();
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
        }
    }

    /// The highlighted row of command search: the stored one, limited to what matches now.
    pub(super) fn palette_row(&self) -> usize {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let open: Vec<_> = mgr.workspaces().into_iter().cloned().collect();
        let all = self
            .file_search
            .with_files(build_palette_entries(&open), &self.palette_query);
        let count = filter_palette(&all, &self.palette_query).len();
        self.palette_selected.min(count.saturating_sub(1))
    }

    /// Tab in command search: the next group, or the previous one with Shift.
    pub(super) fn tab_palette_group(&mut self, keys: Modifiers, cx: &mut Context<Self>) {
        if let Some(back) = chip_step(keys.control, keys.alt, keys.shift) {
            self.file_search.step(back);
            self.show_palette_group(cx);
        }
    }

    /// Marks the first row of the group just chosen.
    fn show_palette_group(&mut self, cx: &mut Context<Self>) {
        self.select_palette(0);
        cx.notify();
    }

    /// One chip for each group. A narrow window cuts the row.
    fn render_palette_chips(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        div()
            .flex_shrink_0()
            .min_w(px(0.))
            .overflow_hidden()
            .flex()
            .flex_row()
            .gap(Space::xs())
            .px(px(8.))
            .pt(px(8.))
            .children(Group::EACH.into_iter().map(|group| {
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(Radius::md())
                    .text_size(px(11.))
                    .cursor_pointer()
                    .map(|el| {
                        if group == self.file_search.group() {
                            el.bg(t.bg_card_active()).text_color(t.text_primary())
                        } else {
                            el.text_color(t.text_muted()).hover(|s| s.bg(t.bg_card()))
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.file_search.choose(group);
                            this.show_palette_group(cx);
                        }),
                    )
                    .child(group.label())
            }))
    }

    pub(super) fn render_palette_overlay(
        &self,
        workspaces: &[Workspace],
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let all = self
            .file_search
            .with_files(build_palette_entries(workspaces), &self.palette_query);
        let filtered = filter_palette(&all, &self.palette_query);
        let total_matches = filtered.len();
        let matches: Vec<_> = filtered.into_iter().cloned().collect();
        let selected = self.palette_selected.min(matches.len().saturating_sub(1));
        let query_display = if self.palette_query.is_empty() {
            "Type a command, tab, or pane...".to_string()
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
                    this.file_search.close();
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
                    .child(self.render_palette_chips(cx))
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
                                        .child(empty_text(
                                            self.file_search.group(),
                                            &self.palette_query,
                                        )),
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
                                    .child(match &entry.action {
                                        PaletteAction::OpenFile { path, .. } => {
                                            icons::file_icon(t, path).into_any_element()
                                        }
                                        action => palette_icon(action, t.icon()).into_any_element(),
                                    })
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
                                "Agent tool hooks and tab activity appear here automatically.",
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
}

#[cfg(test)]
mod tests {
    use super::palette_heading;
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
                    e.title.starts_with("Switch Tab") || e.title.starts_with("Focus Pane")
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
                    want.extend(first_target.map(|i| ("Tabs and panes", shown[i].title.as_str())));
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
        let (cmds, targets) = (Some("Commands"), Some("Tabs and panes"));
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
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_search_chips.rs"]
mod chip_tests;
