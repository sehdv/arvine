use gpui::{div, prelude::*, px, Context, MouseButton, Window, WindowControlArea};
use zmux_mux::workspace::{AgentKind, SplitAxis, Workspace};

use crate::gui::panels::render_zmux_mark;
use crate::gui::tooltips::tip as tip_for;
use crate::gui::ZmuxView;
use crate::menu_state::{crumb_parts, menu_after, MenuEvent};
use crate::shortcuts::{label as chord_label, tip as chord_tip};
use crate::terminal_input::AppShortcut;
use crate::theme::{warm_orange, Radius, Space};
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
    Zen,
    Barn,
    Diff,
    Quit,
}

/// In-app mark size: the old L mark inked about 14/24 of its 16 px slot (about 9 px), so the
/// ribbon is drawn at 10 px centred in the same 16 px slot.
const MARK_PX: f32 = 10.0;

type Row = (MenuItem, &'static str, Option<AppShortcut>);

const SECTIONS: [(&str, &[Row]); 4] = [
    (
        "Workspace",
        &[
            (
                MenuItem::NewWorkspace,
                "New Workspace",
                Some(AppShortcut::NewWorkspace),
            ),
            (MenuItem::NewWorktree, "New Git Worktree", None),
        ],
    ),
    (
        "Panes",
        &[
            (
                MenuItem::SplitRight,
                "Split Right",
                Some(AppShortcut::SplitRight),
            ),
            (
                MenuItem::SplitDown,
                "Split Down",
                Some(AppShortcut::SplitDown),
            ),
            (
                MenuItem::Sync,
                "Broadcast Sync Input",
                Some(AppShortcut::ToggleSync),
            ),
            (
                MenuItem::Zoom,
                "Zoom Active Pane",
                Some(AppShortcut::ToggleZoom),
            ),
        ],
    ),
    (
        "View",
        &[
            (
                MenuItem::Frosted,
                "Frosted Glass",
                Some(AppShortcut::ToggleFrost),
            ),
            (
                MenuItem::Zen,
                "Zen Focus Mode",
                Some(AppShortcut::ToggleZen),
            ),
            (
                MenuItem::Barn,
                "Workspace Barn",
                Some(AppShortcut::ToggleBarn),
            ),
            (
                MenuItem::Diff,
                "Git Diff Inspector",
                Some(AppShortcut::ToggleDiff),
            ),
        ],
    ),
    ("App", &[(MenuItem::Quit, "Quit zmux", None)]),
];

impl ZmuxView {
    fn run_menu_item(&mut self, item: MenuItem, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            MenuItem::NewWorkspace => self.spawn_new_workspace(window, cx),
            MenuItem::NewWorktree => self.spawn_worktree_workspace(window, cx),
            MenuItem::SplitRight => self.split_active(SplitAxis::Horizontal, window, cx),
            MenuItem::SplitDown => self.split_active(SplitAxis::Vertical, window, cx),
            MenuItem::Sync => self.sync_input = !self.sync_input,
            MenuItem::Zoom => self.toggle_zoom(cx),
            MenuItem::Frosted => self.toggle_frosted(window, cx),
            MenuItem::Zen => self.zen_mode = !self.zen_mode,
            MenuItem::Barn => self.show_barn = !self.show_barn,
            MenuItem::Diff => self.show_diff = !self.show_diff,
            MenuItem::Quit => cx.quit(),
        }
        self.show_menu = menu_after(self.show_menu, MenuEvent::ItemActivated);
        cx.notify();
    }

    fn menu_item_live(&self, item: MenuItem) -> bool {
        match item {
            MenuItem::Sync => self.sync_input,
            MenuItem::Zoom => self.zoomed_pane.is_some(),
            MenuItem::Frosted => self.theme.frosted,
            MenuItem::Zen => self.zen_mode,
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
        let icon = |glyph: &'static str, active: bool, id: &'static str, tip: String| {
            div()
                .id(id)
                .w(px(26.))
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(Radius::sm())
                .text_sm()
                .text_color(if active {
                    t.text_primary()
                } else {
                    t.text_secondary()
                })
                .bg(if active {
                    t.bg_card_active()
                } else {
                    t.bg_menubar()
                })
                .cursor_pointer()
                .tooltip(tip_for(t, tip))
                .child(glyph)
        };
        let (crumb, agent) = match active_ws {
            Some(w) => {
                let branch = w
                    .git
                    .as_ref()
                    .and_then(|g| g.branch.as_deref())
                    .or(w.worktree_branch.as_deref())
                    .unwrap_or("local");
                let agent = match w.panes.get(&w.active_pane).and_then(|p| p.agent) {
                    Some(AgentKind::Claude) => Some("claude"),
                    Some(AgentKind::Codex) => Some("codex"),
                    Some(AgentKind::Agy) => Some("agy"),
                    None => None,
                };
                (crumb_parts(&w.name, branch), agent)
            }
            None => (("no workspace".to_string(), String::new()), None),
        };
        let badge = |label: &'static str| {
            div()
                .px(px(5.))
                .rounded(Radius::sm())
                .border_1()
                .border_color(warm_orange(0xff))
                .text_color(warm_orange(0xff))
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
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w(px(16.))
                                    .h(px(16.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(render_zmux_mark(
                                        t.text_primary(),
                                        t.text_secondary(),
                                        MARK_PX,
                                    )),
                            ),
                    )
                    .child(div().w(px(1.)).h(px(16.)).mx(Space::xs()).bg(t.border()))
                    .child(
                        icon(
                            "▤",
                            self.show_sidebar,
                            "tb-sidebar",
                            "Toggle sidebar".into(),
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
                        icon("←", false, "tb-prev", "Previous workspace".into()).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.cycle_workspace(-1);
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        icon("→", false, "tb-next", "Next workspace".into()).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.cycle_workspace(1);
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        icon(
                            "⌕",
                            self.show_palette,
                            "tb-palette",
                            chord_tip("Command palette", Some(AppShortcut::TogglePalette)),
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
                            "⇄",
                            self.sync_input,
                            "tb-sync",
                            chord_tip("Broadcast sync input", Some(AppShortcut::ToggleSync)),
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
                            "▣",
                            self.zen_mode,
                            "tb-zen",
                            chord_tip("Zen focus mode", Some(AppShortcut::ToggleZen)),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.zen_mode = !this.zen_mode;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        icon(
                            "▦",
                            self.show_barn,
                            "tb-barn",
                            chord_tip("Barn", Some(AppShortcut::ToggleBarn)),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_barn = !this.show_barn;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        icon(
                            "±",
                            self.show_diff,
                            "tb-diff",
                            chord_tip("Git diff", Some(AppShortcut::ToggleDiff)),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_diff = !this.show_diff;
                                cx.notify();
                            }),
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
                            _ => div()
                                .text_size(px(13.))
                                .text_color(t.text_primary())
                                .child("✕")
                                .into_any_element(),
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

    pub(super) fn render_menu_dropdown(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let mut panel = div()
            .absolute()
            .top(px(38.))
            .left(Space::md())
            .w(px(280.))
            .py(Space::xs())
            .rounded(Radius::md())
            .bg(t.bg_dropdown())
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (title, items) in SECTIONS {
            panel = panel.child(
                div()
                    .px(Space::md())
                    .pt(Space::xs())
                    .text_size(px(10.))
                    .text_color(t.text_muted())
                    .child(title),
            );
            for (item, label, keys) in items.iter().copied() {
                panel = panel.child(
                    div()
                        .px(Space::md())
                        .py(px(4.))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .text_color(t.text_primary())
                        .cursor_pointer()
                        .hover(|s| s.bg(t.bg_card_active()))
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
                                .child(label)
                                .when(self.menu_item_live(item), |el| {
                                    el.child(
                                        div()
                                            .w(px(6.))
                                            .h(px(6.))
                                            .rounded(Radius::pill())
                                            .bg(warm_orange(0xff)),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_color(t.text_muted())
                                .child(keys.and_then(chord_label).unwrap_or_default()),
                        ),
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
}
