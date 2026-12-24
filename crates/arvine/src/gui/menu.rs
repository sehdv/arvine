use arvine_mux::flatten_line;
use arvine_mux::review::ReviewMode;
use arvine_mux::workspace::{AgentKind, PaneId, SplitAxis, Workspace, WorkspaceId};
use gpui::{div, prelude::*, px, Context, MouseButton, Window, WindowControlArea};

use super::sheen::{scroll_sheen, sheen};
use crate::gui::icons;
use crate::gui::overview::{toggle_overview_mode, OverviewMode, OverviewPage, Section};
use crate::gui::panels::{leaves, render_arvine_mark};
use crate::gui::tooltips::{tip as tip_for, tip_shortcut};
use crate::gui::{focused_pane, ArvineView};
use crate::menu_state::{crumb_parts, menu_after, wrap_index, MenuEvent};
use crate::shortcuts::{label as chord_label, long_label};
use crate::terminal_input::AppShortcut;
use crate::theme::{GlassStyle, Radius, Space};
use crate::window_controls::{controls_for, Os, CONTROL_H, CONTROL_W};

#[derive(Clone, Copy)]
enum MenuItem {
    NewWorkspace,
    NewWorktree,
    SplitRight,
    SplitDown,
    Sync,
    Zoom,
    Frosted,
    Overview,
    Review,
    CodePeek,
    ViewSettings,
    Zen,
    Barn,
    Diff,
    Quit,
}

type Row = (MenuItem, &'static str, &'static str, Option<AppShortcut>);

const SECTIONS: [(&str, &[Row]); 3] = [
    (
        "PANES",
        &[
            (
                MenuItem::NewWorkspace,
                icons::PLUS,
                "New Pane",
                Some(AppShortcut::NewWorkspace),
            ),
            (
                MenuItem::NewWorktree,
                icons::BRANCH,
                "New Git Worktree",
                None,
            ),
            (
                MenuItem::SplitRight,
                icons::SPLIT_RIGHT,
                "Split Right",
                Some(AppShortcut::SplitRight),
            ),
            (
                MenuItem::SplitDown,
                icons::SPLIT_DOWN,
                "Split Down",
                Some(AppShortcut::SplitDown),
            ),
            (
                MenuItem::Sync,
                icons::SYNC,
                "Broadcast Sync Input",
                Some(AppShortcut::ToggleSync),
            ),
            (
                MenuItem::Zoom,
                icons::ZOOM,
                "Zoom Active Pane",
                Some(AppShortcut::ToggleZoom),
            ),
        ],
    ),
    (
        "VIEW",
        &[
            (MenuItem::Overview, icons::OVERVIEW, "Overview", None),
            (
                MenuItem::Frosted,
                icons::GLASS,
                "Frosted Glass",
                Some(AppShortcut::ToggleFrost),
            ),
            (MenuItem::Review, icons::CHECK, "Review", None),
            (
                MenuItem::CodePeek,
                icons::CODE_PEEK,
                "Code Peek",
                Some(AppShortcut::CodePeek),
            ),
            (
                MenuItem::ViewSettings,
                icons::SETTINGS,
                "View Settings",
                None,
            ),
            (
                MenuItem::Zen,
                icons::ZEN,
                "Zen Focus Mode",
                Some(AppShortcut::ToggleZen),
            ),
            (
                MenuItem::Barn,
                icons::BARN,
                "Barn",
                Some(AppShortcut::ToggleBarn),
            ),
            (
                MenuItem::Diff,
                icons::DIFF,
                "Git Diff Inspector",
                Some(AppShortcut::ToggleDiff),
            ),
        ],
    ),
    (
        "APP",
        &[(MenuItem::Quit, icons::CLOSE, "Quit arvine", None)],
    ),
];

const MENU_TOP: f32 = 40.;

/// Every pane in the order of the sidebar list (`pane_rows` in panels.rs).
fn list_order(workspaces: &[&Workspace]) -> Vec<(WorkspaceId, PaneId)> {
    let mut order = Vec::new();
    for ws in workspaces {
        let mut panes = Vec::new();
        leaves(&ws.layout, &mut panes);
        panes.retain(|pane| ws.panes.contains_key(pane));
        order.extend(panes.into_iter().map(|pane| (ws.id, pane)));
    }
    order
}

/// The pane `delta` rows from the focused one, wrapping; none with fewer than two panes.
fn step_pane(
    order: &[(WorkspaceId, PaneId)],
    focused: Option<(WorkspaceId, PaneId)>,
    delta: isize,
) -> Option<(WorkspaceId, PaneId)> {
    let cur = order.iter().position(|p| Some(*p) == focused).unwrap_or(0);
    wrap_index(order.len(), cur, delta).map(|next| order[next])
}

/// Tallest the menu can be and still leave a small gap above the window's bottom edge.
fn menu_max_height(viewport_h: f32) -> f32 {
    (viewport_h - MENU_TOP - 8.).max(0.)
}

impl ArvineView {
    /// Previous (-1) and Next (1): what a click on that row of the list does (`show_pane`).
    fn cycle_pane(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let order = list_order(&mgr.workspaces());
        let next = step_pane(&order, focused_pane(&mgr), delta);
        drop(mgr);
        if let Some((ws, pane)) = next {
            self.show_pane(ws, pane, window, cx);
        }
    }

    fn run_menu_item(&mut self, item: MenuItem, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            MenuItem::NewWorkspace => self.spawn_new_workspace(window, cx),
            // Opens its flyout; the menu stays open.
            MenuItem::NewWorktree => {
                self.spawn_worktree_workspace(window, cx);
                return;
            }
            MenuItem::SplitRight => self.split_active(SplitAxis::Horizontal, window, cx),
            MenuItem::SplitDown => self.split_active(SplitAxis::Vertical, window, cx),
            MenuItem::Sync => self.sync_input = !self.sync_input,
            MenuItem::Zoom => self.toggle_zoom(cx),
            MenuItem::Frosted => self.toggle_frosted(window, cx),
            MenuItem::Overview => {
                self.overview_mode = toggle_overview_mode(self.overview_mode, self.zen_mode);
                self.overview_hover = false;
            }
            // Opens its flyout; the menu stays open.
            MenuItem::Review => {
                self.show_review_flyout = true;
                self.worktree_input = None;
                cx.notify();
                return;
            }
            MenuItem::ViewSettings => self.show_view_settings = !self.show_view_settings,
            MenuItem::Zen => self.toggle_zen_mode(),
            MenuItem::CodePeek => self.open_peek(cx),
            MenuItem::Barn => self.open_overview_section(Section::Barn, cx),
            MenuItem::Diff => self.open_overview_page(OverviewPage::Diff, cx),
            MenuItem::Quit => cx.quit(),
        }
        self.show_menu = menu_after(self.show_menu, MenuEvent::ItemActivated);
        cx.notify();
    }

    fn menu_item_live(&self, item: MenuItem) -> bool {
        let ov_enabled = self.overview_mode == OverviewMode::Hidden;
        match item {
            MenuItem::Sync => self.sync_input,
            MenuItem::Zoom => self.zoomed_pane.is_some(),
            MenuItem::Frosted => self.theme.frosted,
            MenuItem::Overview => ov_enabled,
            MenuItem::ViewSettings => self.show_view_settings,
            MenuItem::CodePeek => self.wiring.tab.shown(),
            MenuItem::Zen => self.zen_mode,
            MenuItem::Barn => {
                ov_enabled
                    && self.overview_hover
                    && self.overview_page == OverviewPage::Home
                    && self.overview_expanded.contains(&Section::Barn)
            }
            MenuItem::Diff => {
                ov_enabled && self.overview_hover && self.overview_page == OverviewPage::Diff
            }
            _ => false,
        }
    }

    pub(super) fn render_menubar(
        &self,
        active_ws: Option<&Workspace>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let os = Os::current();
        let maximized = window.is_maximized();
        let icon = |path: &'static str,
                    active: bool,
                    id: &'static str,
                    label: &'static str,
                    shortcut: Option<String>| {
            div()
                .id(id)
                .w(px(26.))
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(Radius::sm())
                .bg(if active {
                    t.bg_card_active()
                } else {
                    t.bg_menubar()
                })
                .cursor_pointer()
                .tooltip(tip_shortcut(t, label, shortcut))
                .child(icons::icon(path, 14., t.icon()))
        };
        // The focused pane's folder and branch, as its row in the list shows them.
        let focused = active_ws.and_then(|w| w.panes.get(&w.active_pane));
        let (crumb, agent) = match focused {
            Some(pane) => {
                let folder = pane.cwd.file_name().unwrap_or(pane.cwd.as_os_str());
                let folder = flatten_line(&folder.to_string_lossy());
                let crumb = match self.folder_git(&pane.cwd).and_then(|g| g.branch) {
                    Some(branch) => crumb_parts(&folder, &branch),
                    None => (folder, String::new()),
                };
                let agent = match pane.agent {
                    Some(AgentKind::Claude) => Some("claude"),
                    Some(AgentKind::Codex) => Some("codex"),
                    Some(AgentKind::Agy) => Some("agy"),
                    None => None,
                };
                (crumb, agent)
            }
            None => Default::default(),
        };
        let badge = |label: &'static str| {
            div()
                .px(px(5.))
                .rounded(Radius::sm())
                .border_1()
                .border_color(t.warm_orange(0xff))
                .text_color(t.warm_orange(0xff))
                .text_size(px(9.))
                .child(label)
        };

        div()
            .h(px(36.))
            .w_full()
            .flex_shrink_0()
            .bg(t.bg_menubar())
            .border_b_1()
            .border_color(t.border())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(sheen(px(0.), t.light))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(Space::xs())
                    .pl(Space::md())
                    .child(
                        div()
                            .px(Space::sm())
                            .id("tb-menu")
                            .h(px(26.))
                            .rounded(Radius::sm())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .tooltip(tip_for(t, "Menu".to_string()))
                            .bg(if self.show_menu {
                                t.bg_card_active()
                            } else {
                                t.bg_menubar()
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.show_menu =
                                        menu_after(this.show_menu, MenuEvent::TriggerClick);
                                    this.show_review_flyout = false;
                                    this.worktree_input = None;
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .min_w(px(18.))
                                    .h(px(16.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(render_arvine_mark(t.text_primary())),
                            ),
                    )
                    .child(div().w(px(1.)).h(px(16.)).mx(Space::xs()).bg(t.border()))
                    .child(
                        icon(
                            icons::SIDEBAR,
                            self.show_sidebar,
                            "tb-sidebar",
                            "Toggle Sidebar",
                            None,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_sidebar = !this.show_sidebar;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        icon(icons::ARROW_LEFT, false, "tb-prev", "Previous Pane", None)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| this.cycle_pane(-1, window, cx)),
                            ),
                    )
                    .child(
                        icon(icons::ARROW_RIGHT, false, "tb-next", "Next Pane", None)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| this.cycle_pane(1, window, cx)),
                            ),
                    )
                    .child(
                        icon(
                            icons::SEARCH,
                            self.show_palette,
                            "tb-palette",
                            "Command Palette",
                            long_label(AppShortcut::TogglePalette),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.toggle_palette(cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(Space::sm())
                    .window_control_area(WindowControlArea::Drag)
                    .when(!os.native_hit_test(), |el| {
                        el.on_mouse_down(MouseButton::Left, |_, window, _| {
                            window.start_window_move()
                        })
                    })
                    .text_xs()
                    .text_color(t.text_secondary())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .child(div().font_weight(gpui::FontWeight::BOLD).child(crumb.0))
                            .child(div().text_color(t.text_secondary()).child(crumb.1)),
                    )
                    .when_some(agent, |el, a| {
                        el.child(div().text_color(t.text_muted()).child(format!("· @{a}")))
                    })
                    .when(self.sync_input, |el| el.child(badge("SYNC")))
                    .when(self.zoomed_pane.is_some(), |el| el.child(badge("ZOOM"))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(Space::xs())
                    .child(
                        icon(
                            icons::SYNC,
                            self.sync_input,
                            "tb-sync",
                            "Toggle Sync Input",
                            long_label(AppShortcut::ToggleSync),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.sync_input = !this.sync_input;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        icon(
                            icons::ZEN,
                            self.zen_mode,
                            "tb-zen",
                            "Toggle Zen",
                            long_label(AppShortcut::ToggleZen),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_zen_mode();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div().relative().child(
                            icon(
                                icons::OVERVIEW,
                                self.overview_mode == OverviewMode::Hidden,
                                "tb-overview",
                                "Toggle Overview Panel",
                                None,
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.overview_mode =
                                        toggle_overview_mode(this.overview_mode, this.zen_mode);
                                    this.overview_hover = false;
                                    cx.notify();
                                }),
                            ),
                        ),
                    )
                    .when(os == Os::MacOs, |el| el.pr(Space::md()))
                    .children(controls_for(os).into_iter().map(|c| {
                        let glyph = |w: f32, h: f32| {
                            div()
                                .w(px(w))
                                .h(px(h))
                                .border_1()
                                .border_color(t.text_primary())
                        };
                        let shape = match c.area {
                            WindowControlArea::Min => div()
                                .w(px(10.))
                                .h(px(1.))
                                .bg(t.text_primary())
                                .into_any_element(),
                            WindowControlArea::Max if maximized => div()
                                .w(px(10.))
                                .h(px(10.))
                                .relative()
                                .child(glyph(8., 8.).absolute().top(px(0.)).right(px(0.)))
                                .child(
                                    glyph(8., 8.)
                                        .absolute()
                                        .bottom(px(0.))
                                        .left(px(0.))
                                        .bg(t.bg_menubar()),
                                )
                                .into_any_element(),
                            WindowControlArea::Max => glyph(10., 10.).into_any_element(),
                            _ => {
                                icons::icon(icons::CLOSE, 14., t.text_primary()).into_any_element()
                            }
                        };
                        let label = if c.area == WindowControlArea::Max && maximized {
                            "Restore"
                        } else {
                            c.label
                        };
                        div()
                            .id(label)
                            .w(px(CONTROL_W))
                            .h(px(CONTROL_H))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .window_control_area(c.area)
                            .tooltip(tip_for(t, label.to_string()))
                            .hover(move |s| {
                                s.bg(if c.danger {
                                    gpui::rgb(0xe81123)
                                } else {
                                    t.bg_card_active()
                                })
                            })
                            .when(!os.native_hit_test(), |el| {
                                el.on_click(move |_, window, _| match c.area {
                                    WindowControlArea::Min => window.minimize_window(),
                                    WindowControlArea::Max => window.zoom_window(),
                                    _ => window.remove_window(),
                                })
                            })
                            .child(shape)
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_menu_dropdown(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let mode_badge = if !t.frosted {
            "Solid".to_string()
        } else {
            match t.glass_style {
                GlassStyle::FrostedLiquid => format!("Frosted {}%", t.opacity_pct),
                GlassStyle::Liquid => format!("Liquid {}%", t.opacity_pct),
            }
        };
        let mut panel = div()
            .id("app-menu-dropdown")
            .absolute()
            .top(px(MENU_TOP))
            .left(Space::md())
            .max_h(px(menu_max_height(f32::from(
                window.viewport_size().height,
            ))))
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .occlude()
            .w(px(296.))
            .p(Space::sm())
            .rounded(Radius::lg())
            .bg(t.bg_dropdown())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .gap(px(2.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(scroll_sheen(Radius::lg() - px(1.), t.light))
            .child(
                div()
                    .px(Space::sm())
                    .pb(Space::xs())
                    .mb(px(2.))
                    .border_b_1()
                    .border_color(t.border())
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::sm())
                            .child(render_arvine_mark(t.text_primary()))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(t.text_primary())
                                    .child("arvine"),
                            ),
                    )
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
                            .child(mode_badge),
                    ),
            );
        for (sec_idx, (title, items)) in SECTIONS.into_iter().enumerate() {
            if sec_idx > 0 {
                panel = panel.child(div().h(px(1.)).flex_shrink_0().my(px(4.)).bg(t.border()));
            }
            panel = panel.child(
                div()
                    .px(Space::sm())
                    .py(px(2.))
                    .text_size(px(10.))
                    .text_color(t.text_muted())
                    .child(title),
            );
            for (item, path, label, keys) in items.iter().copied() {
                let is_quit = matches!(item, MenuItem::Quit);
                let live = self.menu_item_live(item);
                let is_review = matches!(item, MenuItem::Review);
                panel = panel.child(
                    div()
                        .id(label)
                        .relative()
                        .px(Space::sm())
                        .py(px(5.))
                        .rounded(Radius::sm())
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .text_color(t.text_primary())
                        .cursor_pointer()
                        .hover(move |s| {
                            if is_quit {
                                s.bg(gpui::Rgba {
                                    a: 0.13,
                                    ..t.diff_del()
                                })
                                .text_color(t.diff_del())
                            } else {
                                s.bg(t.bg_card_active())
                            }
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.run_menu_item(item, window, cx);
                            }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(Space::sm())
                                .child(
                                    div()
                                        .w(px(14.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icons::icon(path, 14., t.icon())),
                                )
                                .child(label)
                                .when(live, |el| {
                                    el.child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(Radius::pill())
                                            .bg(t.warm_orange(0x24))
                                            .border_1()
                                            .border_color(t.warm_orange(0x88))
                                            .text_size(px(9.))
                                            .text_color(t.warm_orange(0xff))
                                            .child("ON"),
                                    )
                                }),
                        )
                        .when(is_review, |el| {
                            el.on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if *hovered {
                                    this.show_review_flyout = true;
                                    this.worktree_input = None;
                                    cx.notify();
                                }
                            }))
                            .child(icons::icon(icons::CHEVRON_RIGHT, 12., t.icon()))
                            .when(self.show_review_flyout, |el| {
                                el.child(self.render_review_flyout(cx))
                            })
                        })
                        .when(matches!(item, MenuItem::NewWorktree), |el| {
                            el.child(icons::icon(icons::CHEVRON_RIGHT, 12., t.icon()))
                                .when(self.worktree_input.is_some(), |el| {
                                    el.child(self.render_worktree_flyout())
                                })
                        })
                        .when_some(keys.and_then(chord_label), |el, sc| {
                            el.child(
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(Radius::sm())
                                    .bg(t.bg_base())
                                    .border_1()
                                    .border_color(t.border())
                                    .font_family("Consolas")
                                    .text_size(px(10.))
                                    .text_color(t.text_muted())
                                    .child(sc),
                            )
                        }),
                );
            }
        }
        div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_menu = menu_after(this.show_menu, MenuEvent::OutsideClick);
                    cx.notify();
                }),
            )
            .child(panel)
            .into_any_element()
    }

    /// Review mode choices, beside the Review row and kept inside the window.
    fn render_review_flyout(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let rows = [
            ("menu-review-no", "No review", ReviewMode::No),
            ("menu-review-light", "Light review", ReviewMode::Light),
            ("menu-review-heavy", "Heavy review", ReviewMode::Heavy),
        ]
        .map(|(id, label, mode)| {
            div()
                .id(id)
                .px(Space::sm())
                .py(px(5.))
                .rounded(Radius::sm())
                .flex()
                .flex_row()
                .items_center()
                .gap(Space::sm())
                .text_color(t.text_primary())
                .cursor_pointer()
                .hover(|s| s.bg(t.bg_card_active()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.show_menu = menu_after(this.show_menu, MenuEvent::ItemActivated);
                        this.set_review_mode(mode, cx);
                    }),
                )
                .child(div().w(px(14.)).when(t.review_mode == mode, |el| {
                    el.child(icons::icon(icons::CHECK, 12., t.icon()))
                }))
                .child(label)
        });
        let flyout = div()
            .id("menu-review-flyout")
            .occlude()
            .ml(Space::md())
            .w(px(160.))
            .p(Space::xs())
            .rounded(Radius::lg())
            .bg(t.bg_dropdown())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .child(sheen(Radius::lg() - px(1.), t.light))
            .children(rows);
        beside_row(flyout)
    }
}

/// Puts `flyout` beside the menu row it is a child of, kept inside the window.
pub(super) fn beside_row(flyout: impl IntoElement) -> gpui::Div {
    // Deferred so the menu's scroll area does not clip it.
    div()
        .absolute()
        .top(px(0.))
        .left(gpui::relative(1.))
        .child(gpui::deferred(
            gpui::anchored().snap_to_window().child(flyout),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use arvine_mux::workspace::WorkspaceManager;

    #[test]
    fn menu_height_stays_inside_the_window() {
        assert_eq!(menu_max_height(600.), 552.);
        assert!(MENU_TOP + menu_max_height(600.) < 600.);
        assert_eq!(menu_max_height(20.), 0.);
    }

    #[test]
    fn a_step_goes_to_the_neighbour_in_the_list_and_wraps() {
        // Two holders: (1, 10) and (1, 11), then (2, 20).
        let all = [(1, 10), (1, 11), (2, 20)];
        let cases = [
            (&all[..0], None, 1, None),
            (&all[..0], Some((1, 10)), -1, None),
            (&all[..1], Some((1, 10)), 1, None),
            (&all[..1], Some((1, 10)), -1, None),
            (&all[..], Some((1, 10)), 1, Some((1, 11))),
            (&all[..], Some((1, 11)), 1, Some((2, 20))),
            (&all[..], Some((2, 20)), -1, Some((1, 11))),
            (&all[..], Some((2, 20)), 1, Some((1, 10))),
            (&all[..], Some((1, 10)), -1, Some((2, 20))),
            // A focused pane that is gone, or none, counts from the first row.
            (&all[..], Some((9, 99)), 1, Some((1, 11))),
            (&all[..], None, -1, Some((2, 20))),
        ];
        for (order, focused, delta, want) in cases {
            assert_eq!(
                step_pane(order, focused, delta),
                want,
                "{order:?} {focused:?} {delta}"
            );
        }
    }

    #[test]
    fn the_list_order_follows_the_holders_and_their_split_trees() {
        let mut mgr = WorkspaceManager::new();
        assert!(list_order(&mgr.workspaces()).is_empty());
        let (a, first) = mgr.create_workspace("a", "a".into());
        let (b, other) = mgr.create_workspace("b", "b".into());
        // The second split of the first pane lands between it and the first split.
        let older = mgr.split_pane(a, first, SplitAxis::Horizontal).unwrap();
        let newer = mgr.split_pane(a, first, SplitAxis::Vertical).unwrap();
        assert_eq!(
            list_order(&mgr.workspaces()),
            [(a, first), (a, newer), (a, older), (b, other)]
        );
    }
}
