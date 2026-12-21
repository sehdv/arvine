use std::time::Instant;

use gpui::{div, prelude::*, px, Context, MouseButton, Window};

use crate::gui::{panels, tooltips, ZmuxView, STATUS_BAR_PX};
use crate::shortcuts::{leader_hint, leader_live};
use crate::theme::{save_ui_prefs, GlassStyle, Radius, Space};

impl ZmuxView {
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
                            .tooltip(tooltips::tip(t, "View settings".to_string()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.show_view_settings = !this.show_view_settings;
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

    pub(super) fn render_view_settings_popover(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let current_pct = t.opacity_pct;
        let pill = |id: &'static str, label: &'static str, active: bool| {
            div()
                .id(id)
                .px(Space::sm())
                .py(px(4.))
                .rounded(Radius::sm())
                .bg(if active {
                    t.bg_card_active()
                } else {
                    t.bg_card()
                })
                .border_1()
                .border_color(if active { t.border_focus() } else { t.border() })
                .text_xs()
                .text_color(if active {
                    t.text_primary()
                } else {
                    t.text_secondary()
                })
                .cursor_pointer()
                .child(label)
        };

        let slider_steps = (0u8..=20).map(|step| {
            let pct = step * 5;
            let filled = pct <= current_pct;
            let is_thumb = (i16::from(pct) - i16::from(current_pct)).abs() <= 2;
            div()
                .id(("opacity-step", usize::from(step)))
                .flex_1()
                .h(px(18.))
                .flex()
                .items_center()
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
                .child(
                    div()
                        .w_full()
                        .h(if is_thumb { px(10.) } else { px(4.) })
                        .rounded(Radius::pill())
                        .bg(if is_thumb {
                            t.text_primary()
                        } else if filled {
                            t.border_focus()
                        } else {
                            t.border()
                        }),
                )
        });

        let card = div()
            .id("view-settings-popover")
            .absolute()
            .left(Space::sm())
            .bottom(px(STATUS_BAR_PX + 8.0))
            .w(px(280.))
            .p(Space::md())
            .rounded(Radius::md())
            .bg(t.bg_dropdown())
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .gap(Space::md())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(t.text_primary())
                            .child("View Settings"),
                    )
                    .child(
                        div()
                            .id("view-settings-close")
                            .px(px(5.))
                            .rounded(Radius::sm())
                            .text_xs()
                            .text_color(t.text_muted())
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.show_view_settings = false;
                                    cx.notify();
                                }),
                            )
                            .child("x"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(Space::xs())
                    .child(div().text_xs().text_color(t.text_muted()).child("BACKDROP"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(Space::xs())
                            .child(
                                pill(
                                    "vs-frosted-liquid",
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
                                pill(
                                    "vs-liquid",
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
                            .child(pill("vs-solid", "Solid", !t.frosted).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.set_glass_mode(false, this.theme.glass_style, window, cx);
                                }),
                            )),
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
                            .text_xs()
                            .child(div().text_color(t.text_muted()).child("OPACITY"))
                            .child(
                                div()
                                    .text_color(t.text_primary())
                                    .child(format!("{current_pct}%")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(2.))
                            .children(slider_steps),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .child(div().text_color(t.text_muted()).child("SIDEBAR"))
                    .child(
                        pill(
                            "vs-sidebar-pin",
                            if self.show_sidebar {
                                "Expanded"
                            } else {
                                "Compact"
                            },
                            self.show_sidebar,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_sidebar = !this.show_sidebar;
                                cx.notify();
                            }),
                        ),
                    ),
            );

        div()
            .id("view-settings-backdrop")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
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
