use std::time::Instant;

use arvine_mux::review::{PendingReview, ReviewMode};
use gpui::{div, prelude::*, px, Context, MouseButton, Window};

use super::sheen::{scroll_sheen, sheen};
use crate::gui::{icons, panels, tooltips, ArvineView, STATUS_BAR_PX};
use crate::shortcuts::{leader_hint, leader_live};
use crate::terminal_input::AppShortcut;
use crate::theme::{save_ui_prefs, Appearance, GlassStyle, Radius, Space, Theme};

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
                .flex_1()
                .min_w(px(0.))
                .gap(Space::sm())
                .child(icons::icon(icon, 12., t.icon()))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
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

/// Forces the OS window to the chosen appearance and resolves the theme against it.
pub(super) fn apply_appearance(theme: &mut Theme, cx: &mut gpui::App) {
    cx.set_window_appearance(theme.appearance.window_override());
    theme.resolve(cx.window_appearance());
}

impl ArvineView {
    fn set_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        self.theme.appearance = appearance;
        apply_appearance(&mut self.theme, cx);
        let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
        cx.notify();
    }

    fn appearance_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let choices = [
            ("vs-dark", "Dark", Appearance::Dark),
            ("vs-light", "Light", Appearance::Light),
            ("vs-auto", "Auto", Appearance::Auto),
        ];
        let buttons = choices.map(|(id, label, appearance)| {
            let active = t.appearance == appearance;
            div()
                .id(id)
                .flex_1()
                .py(px(3.))
                .rounded(Radius::sm())
                .bg(if active {
                    t.bg_card_active()
                } else {
                    t.bg_card()
                })
                .border_1()
                .border_color(if active { t.border_focus() } else { t.border() })
                .flex()
                .justify_center()
                .text_xs()
                .text_color(if active {
                    t.text_primary()
                } else {
                    t.text_muted()
                })
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.set_appearance(appearance, cx)),
                )
                .child(label)
        });
        div()
            .flex()
            .flex_col()
            .gap(Space::xs())
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(t.text_muted())
                    .child("APPEARANCE"),
            )
            .child(div().flex().flex_row().gap(px(4.)).children(buttons))
    }

    fn edit_review_rows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let (next, keep) = (t.auto_advance, t.keep_history);
        let next_row = mode_row(
            t,
            "vs-auto-advance",
            icons::ARROW_RIGHT,
            "Go to the next file after a decision",
            next,
        );
        let keep_row = mode_row(t, "vs-history", icons::FILE_TEXT, "Keep history", keep);
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(t.text_muted())
                    .child("EDIT REVIEW"),
            )
            .child(next_row.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.set_edit_prefs(!next, keep, cx)),
            ))
            .child(keep_row.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.set_edit_prefs(next, !keep, cx)),
            ))
    }

    pub(super) fn set_review_mode(&mut self, mode: ReviewMode, cx: &mut Context<Self>) {
        self.theme.review_mode = mode;
        self.manager
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_review_mode(mode);
        let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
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
            .child(sheen(px(0.), t.light))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(Space::sm())
                    .child(
                        div()
                            .id("status-view-btn")
                            .px(Space::xs())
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
                            .gap(Space::xs())
                            .cursor_pointer()
                            .tooltip(tooltips::tip(t, "View Settings".to_string()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.show_view_settings = !this.show_view_settings;
                                    cx.notify();
                                }),
                            )
                            .child(panels::render_layered_glass_icon(t, 16.0))
                            .child("View"),
                    )
                    .child(self.code_peek_button(cx))
                    .child(status_left),
            )
            .child(if leader_live(self.leader_armed, Instant::now()) {
                leader_hint()
            } else {
                crate::shortcuts::status_hint()
            })
            .into_any_element()
    }

    fn code_peek_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let shown = self.wiring.tab.shown();
        let pending = self.pending_number();
        div()
            .id("status-peek-btn")
            .px(Space::xs())
            .h(px(24.))
            .flex_shrink_0()
            .rounded(Radius::sm())
            .bg(if shown {
                t.bg_card_active()
            } else {
                t.bg_card()
            })
            .border_1()
            .border_color(if shown { t.border_focus() } else { t.border() })
            .flex()
            .items_center()
            .justify_center()
            .gap(Space::xs())
            .cursor_pointer()
            .tooltip(tooltips::tip(
                t,
                crate::shortcuts::tip("Code Peek", Some(AppShortcut::CodePeek)),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_peek(cx);
                }),
            )
            .child(icons::code_peek(14.0))
            .child("Code Peek")
            .when(pending > 0, |el| {
                el.child(div().text_color(t.text_muted()).child(pending.to_string()))
            })
    }

    fn view_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let current_pct = t.opacity_pct;
        let appearance_row = self.appearance_row(cx);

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
            .child(appearance_row)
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
                                    icons::FROST,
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
                                    icons::GLASS,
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
                                mode_row(t, "vs-solid", icons::SOLID, "Solid", !t.frosted)
                                    .on_mouse_down(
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

    pub(super) fn render_view_settings_popover(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let card = div()
            .id("view-settings-popover")
            .occlude()
            .w(px(228.))
            // Shrinks and scrolls rather than leaving a short window.
            .min_h(px(0.))
            .overflow_y_scroll()
            .p(Space::md())
            .rounded(Radius::lg())
            .bg(t.bg_floating())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .gap(Space::md())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(scroll_sheen(Radius::lg() - px(1.), t.light))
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
                            .child(panels::render_layered_glass_icon(t, 15.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(t.text_primary())
                                    .child("View Settings"),
                            ),
                    )
                    .child(
                        div()
                            .id("view-settings-close")
                            .px(Space::xs())
                            .py(px(2.))
                            .rounded(Radius::sm())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_card_active()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.show_view_settings = false;
                                    cx.notify();
                                }),
                            )
                            .child(icons::icon(icons::CLOSE, 12., t.icon())),
                    ),
            )
            .child(self.view_section(cx))
            .child(self.edit_review_rows(cx));

        div()
            .id("view-settings-backdrop")
            .occlude()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .items_start()
            .pl(Space::sm())
            .pt(Space::sm())
            .pb(px(STATUS_BAR_PX + 8.0))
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

/// Files still waiting for a verdict across every queued review.
pub(super) fn pending_files<'a>(reviews: impl Iterator<Item = &'a PendingReview>) -> usize {
    reviews
        .flat_map(|r| r.files.iter().filter(|f| !r.verdicts.contains_key(&f.path)))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use arvine_mux::review::{FileVerdict, ReviewFile, ReviewKind};

    fn review(files: &[&str], decided: &[&str]) -> PendingReview {
        PendingReview {
            id: 0,
            ws_id: 1,
            pane_id: 2,
            cwd: "repo".into(),
            kind: ReviewKind::GitCommit,
            argv: Vec::new(),
            files: files
                .iter()
                .map(|p| ReviewFile {
                    path: (*p).to_string(),
                })
                .collect(),
            snapshot: String::new(),
            verdicts: decided
                .iter()
                .map(|p| ((*p).to_string(), FileVerdict::Approved))
                .collect(),
        }
    }

    #[test]
    fn pending_counts_undecided_files_across_reviews() {
        assert_eq!(pending_files([].into_iter()), 0);
        let reviews = [review(&["a", "b"], &["a"]), review(&["c"], &[])];
        assert_eq!(pending_files(reviews.iter()), 2);
        assert_eq!(pending_files([review(&["a"], &["a"])].iter()), 0);
    }
}
