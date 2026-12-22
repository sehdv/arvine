use std::time::Instant;

use arvine_mux::review::ReviewMode;
use gpui::{div, prelude::*, px, Context, MouseButton, Window};

use crate::gui::overview::OverviewPage;
use crate::gui::{panels, tooltips, ArvineView, STATUS_BAR_PX};
use crate::shortcuts::{leader_hint, leader_live};
use crate::theme::{save_ui_prefs, EditorChoice, GlassStyle, Radius, Space, Theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsSection {
    View,
    Review,
    Editor,
    Worktrees,
}

const SECTIONS: [(SettingsSection, &str, &str); 4] = [
    (SettingsSection::View, "settings-rail-view", "View"),
    (SettingsSection::Review, "settings-rail-review", "Review"),
    (
        SettingsSection::Editor,
        "settings-rail-editor",
        "Editor & Openers",
    ),
    (
        SettingsSection::Worktrees,
        "settings-rail-worktrees",
        "Worktrees",
    ),
];

/// Selectable row with a state dot; the house toggle.
fn mode_row(
    t: Theme,
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .w_full()
        .px(Space::sm())
        .py(px(6.))
        .rounded(Radius::md())
        .bg(if active {
            t.bg_card_active()
        } else {
            t.bg_card()
        })
        .border_1()
        .border_color(if active { t.border_focus() } else { t.border() })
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
                        .text_xs()
                        .text_color(if active {
                            t.text_primary()
                        } else {
                            t.text_muted()
                        })
                        .child(icon),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if active {
                            t.text_primary()
                        } else {
                            t.text_secondary()
                        })
                        .child(label),
                ),
        )
        .child(
            div()
                .w(px(7.))
                .h(px(7.))
                .rounded(Radius::pill())
                .bg(if active { t.text_primary() } else { t.border() }),
        )
}

fn caption(t: Theme, text: &'static str) -> gpui::Div {
    div()
        .text_size(px(10.))
        .text_color(t.text_muted())
        .child(text)
}

fn group(t: Theme, title: &'static str) -> gpui::Div {
    div().flex().flex_col().gap(px(4.)).child(caption(t, title))
}

impl ArvineView {
    fn save_prefs(&self) {
        let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
    }

    fn set_review_mode(&mut self, mode: ReviewMode, cx: &mut Context<Self>) {
        self.theme.review_mode = mode;
        self.manager
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_review_mode(mode);
        self.save_prefs();
        cx.notify();
    }

    pub(super) fn set_glass_mode(
        &mut self,
        frosted: bool,
        style: GlassStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme.frosted = frosted;
        self.theme.glass_style = style;
        window.set_background_appearance(self.theme.window_background());
        let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
        cx.notify();
    }

    pub(super) fn set_opacity_pct(&mut self, pct: u8, persist: bool, cx: &mut Context<Self>) {
        let clamped = pct.min(100);
        if self.theme.opacity_pct != clamped {
            self.theme.opacity_pct = clamped;
            if persist {
                let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
            }
            cx.notify();
        } else if persist {
            let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
        }
    }

    pub(super) fn render_status_bar(
        &self,
        status_left: String,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        div()
            .h(px(STATUS_BAR_PX))
            .w_full()
            .flex_shrink_0()
            .px(Space::sm())
            .bg(t.bg_header())
            .border_t_1()
            .border_color(t.border())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .text_xs()
            .text_color(t.text_muted())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(Space::sm())
                    .child(
                        div()
                            .id("status-view-btn")
                            .w(px(24.))
                            .h(px(24.))
                            .flex_shrink_0()
                            .rounded(Radius::sm())
                            .bg(if self.show_view_settings {
                                t.bg_card_active()
                            } else {
                                t.bg_card()
                            })
                            .border_1()
                            .border_color(if self.show_view_settings {
                                t.border_focus()
                            } else {
                                t.border()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(tooltips::tip(t, "View Settings".to_string()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.show_view_settings = !this.show_view_settings;
                                    this.settings_section = SettingsSection::View;
                                    cx.notify();
                                }),
                            )
                            .child(panels::render_layered_glass_icon(
                                t.text_primary(),
                                t.text_muted(),
                                16.0,
                            )),
                    )
                    .child(status_left),
            )
            .child(if leader_live(self.leader_armed, Instant::now()) {
                leader_hint()
            } else {
                crate::shortcuts::status_hint()
            })
            .into_any_element()
    }

    fn view_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let current_pct = t.opacity_pct;

        let thumb_pct = current_pct.min(100).div_ceil(2) * 2;
        let slider_steps = (0u8..=50).map(|step| {
            let pct = step * 2;
            let filled = pct <= current_pct;
            let is_thumb = pct == thumb_pct;
            div()
                .id(("opacity-step", usize::from(step)))
                .flex_1()
                .h(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.dragging_opacity = true;
                        this.set_opacity_pct(pct, true, cx);
                    }),
                )
                .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                    if this.dragging_opacity {
                        if ev.pressed_button == Some(MouseButton::Left) {
                            this.set_opacity_pct(pct, false, cx);
                        } else {
                            this.dragging_opacity = false;
                            let _ = save_ui_prefs(&this.home, &this.theme.to_prefs());
                        }
                    }
                }))
                .child(if is_thumb {
                    div()
                        .w(px(12.))
                        .h(px(12.))
                        .rounded(Radius::pill())
                        .bg(t.text_primary())
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .h(px(4.))
                        .bg(if filled {
                            t.text_secondary()
                        } else {
                            t.border()
                        })
                        .into_any_element()
                })
        });

        div()
            .flex()
            .flex_col()
            .gap(Space::md())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(t.text_muted())
                            .child("SURFACE MATERIAL"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                mode_row(
                                    t,
                                    "vs-frosted-liquid",
                                    "❄",
                                    "Frosted",
                                    t.frosted && t.glass_style == GlassStyle::FrostedLiquid,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.set_glass_mode(
                                            true,
                                            GlassStyle::FrostedLiquid,
                                            window,
                                            cx,
                                        );
                                    }),
                                ),
                            )
                            .child(
                                mode_row(
                                    t,
                                    "vs-liquid",
                                    "◈",
                                    "Liquid",
                                    t.frosted && t.glass_style == GlassStyle::Liquid,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.set_glass_mode(true, GlassStyle::Liquid, window, cx);
                                    }),
                                ),
                            )
                            .child(
                                mode_row(t, "vs-solid", "■", "Solid", !t.frosted).on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.set_glass_mode(
                                            false,
                                            this.theme.glass_style,
                                            window,
                                            cx,
                                        );
                                    }),
                                ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(t.text_muted())
                                    .child("OPACITY"),
                            )
                            .child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(Radius::sm())
                                    .bg(t.bg_card())
                                    .border_1()
                                    .border_color(t.border())
                                    .font_family("Consolas")
                                    .text_size(px(10.))
                                    .text_color(t.text_primary())
                                    .child(format!("{current_pct}%")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px(Space::xs())
                            .py(px(2.))
                            .rounded(Radius::pill())
                            .bg(t.bg_card())
                            .border_1()
                            .border_color(t.border())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(0.))
                            .children(slider_steps),
                    )
                    .child(div().flex().flex_row().gap(px(4.)).children(
                        [20u8, 36, 60, 85].into_iter().map(|preset| {
                            let active = current_pct == preset;
                            div()
                                .id(("vs-opacity-preset", usize::from(preset)))
                                .flex_1()
                                .py(px(3.))
                                .rounded(Radius::sm())
                                .bg(if active {
                                    t.bg_card_active()
                                } else {
                                    t.bg_base()
                                })
                                .border_1()
                                .border_color(if active { t.border_focus() } else { t.border() })
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family("Consolas")
                                .text_size(px(10.))
                                .text_color(if active {
                                    t.text_primary()
                                } else {
                                    t.text_muted()
                                })
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.set_opacity_pct(preset, true, cx);
                                    }),
                                )
                                .child(format!("{preset}%"))
                        }),
                    )),
            )
    }

    fn review_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let mode = |id, label, value: ReviewMode| {
            mode_row(t, id, "◇", label, t.review_mode == value).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.set_review_mode(value, cx)),
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(Space::md())
            .child(
                group(t, "REVIEW MODE")
                    .child(mode("settings-review-no", "No", ReviewMode::No))
                    .child(mode("settings-review-light", "Light", ReviewMode::Light))
                    .child(mode("settings-review-heavy", "Heavy", ReviewMode::Heavy)),
            )
            .child(
                group(t, "APPROVALS")
                    .child(
                        mode_row(
                            t,
                            "settings-deny-reason",
                            "✎",
                            "Require Deny Reason",
                            t.require_deny_reason,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.theme.require_deny_reason = !this.theme.require_deny_reason;
                                this.save_prefs();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        mode_row(
                            t,
                            "settings-auto-execute",
                            "▶",
                            "Auto-Execute on Full Approval",
                            t.auto_execute_approved,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.theme.auto_execute_approved =
                                    !this.theme.auto_execute_approved;
                                this.save_prefs();
                                cx.notify();
                            }),
                        ),
                    ),
            )
    }

    fn editor_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        group(t, "PREFERRED EDITOR").children(
            [
                (
                    "settings-editor-default",
                    "System Default",
                    EditorChoice::SystemDefault,
                ),
                ("settings-editor-vscode", "VS Code", EditorChoice::VsCode),
                ("settings-editor-cursor", "Cursor", EditorChoice::Cursor),
                ("settings-editor-zed", "Zed", EditorChoice::Zed),
            ]
            .map(|(id, label, value)| {
                mode_row(t, id, "↗", label, t.preferred_editor == value).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.theme.preferred_editor = value;
                        this.save_prefs();
                        cx.notify();
                    }),
                )
            }),
        )
    }

    fn worktrees_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        group(t, "GIT WORKTREES")
            .child(
                mode_row(t, "settings-worktree-new", "+", "New Git Worktree", false).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.show_view_settings = false;
                        this.spawn_worktree_workspace(window, cx);
                    }),
                ),
            )
            .child(
                mode_row(
                    t,
                    "settings-worktree-manage",
                    "⎇",
                    "Worktree Manager",
                    false,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.show_view_settings = false;
                        this.overview_hover = false; // open, never toggle shut
                        this.open_overview_page(OverviewPage::Worktrees, cx);
                    }),
                ),
            )
    }

    pub(super) fn render_settings_overlay(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let section = self.settings_section;
        let rail = div()
            .w(px(128.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(SECTIONS.map(|(value, id, label)| {
                mode_row(t, id, "›", label, section == value).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.settings_section = value;
                        cx.notify();
                    }),
                )
            }));
        let content = match section {
            SettingsSection::View => self.view_section(cx),
            SettingsSection::Review => self.review_section(cx),
            SettingsSection::Editor => self.editor_section(cx),
            SettingsSection::Worktrees => self.worktrees_section(cx),
        };

        let card = div()
            .id("view-settings-popover")
            .occlude()
            .w(px(440.))
            .p(Space::md())
            .rounded(Radius::lg())
            .bg(t.bg_floating())
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .gap(Space::md())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .pb(Space::xs())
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
                            .child(panels::render_layered_glass_icon(
                                t.text_primary(),
                                t.text_muted(),
                                15.0,
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(t.text_primary())
                                    .child("Settings"),
                            ),
                    )
                    .child(
                        div()
                            .id("view-settings-close")
                            .px(Space::xs())
                            .py(px(2.))
                            .rounded(Radius::sm())
                            .text_xs()
                            .text_color(t.text_muted())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_card_active()).text_color(t.text_primary()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.show_view_settings = false;
                                    cx.notify();
                                }),
                            )
                            .child("✕"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(Space::md())
                    .child(rail)
                    .child(content.flex_1().min_w(px(0.))),
            );

        div()
            .id("view-settings-backdrop")
            .occlude()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_view_settings = false;
                    if this.dragging_opacity {
                        this.dragging_opacity = false;
                        let _ = save_ui_prefs(&this.home, &this.theme.to_prefs());
                    }
                    cx.notify();
                }),
            )
            .child(card)
            .into_any_element()
    }
}
