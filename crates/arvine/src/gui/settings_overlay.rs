use std::time::Instant;

use arvine_mux::review::{PendingReview, ReviewMode};
use gpui::{
    canvas, div, prelude::*, px, relative, Bounds, Context, DispatchPhase, Keystroke, MouseButton,
    MouseMoveEvent, Pixels, Window,
};

use super::settings_rows::{rows, visible, Control, Page};
use super::sheen::sheen;
use crate::gui::{icons, panels, tooltips, ArvineView, STATUS_BAR_PX};
use crate::shortcuts::{is_leader, leader_action, leader_hint, leader_live};
use crate::terminal_input::{map_keystroke, AppShortcut, InputAction};
use crate::theme::{save_ui_prefs, Appearance, GlassStyle, Radius, Space, Theme};

/// The buttons and the status text. It never shrinks, so the shortcut hint gives way first.
/// It is never wider than the bar, so a long status text is then cut inside it.
fn status_left_box() -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(Space::sm())
        .flex_shrink_0()
        .max_w(relative(1.))
}

/// A text of the status bar: cut at its end, on one line, when there is no room.
fn status_text_box() -> gpui::Div {
    div().min_w(px(0.)).truncate()
}

/// A button of the status bar; it keeps its size in any window.
fn status_button(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(Space::xs())
        .h(px(24.))
        .flex_shrink_0()
        .rounded(Radius::sm())
        .flex()
        .items_center()
        .justify_center()
        .gap(Space::xs())
        .cursor_pointer()
}

/// One choice of a segmented control; the caller attaches the click.
pub(super) fn segment(
    t: Theme,
    id: &'static str,
    label: &'static str,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(12.))
        .py(px(3.))
        .rounded(Radius::pill())
        .when(active, |el| el.bg(t.bg_card_active()))
        .text_xs()
        .text_color(if active {
            t.text_primary()
        } else {
            t.text_muted()
        })
        .cursor_pointer()
        .hover(|s| s.text_color(t.text_primary()))
        .child(label)
}

pub(super) fn segmented(
    t: Theme,
    segments: impl IntoIterator<Item = gpui::Stateful<gpui::Div>>,
) -> gpui::Div {
    div()
        .flex()
        .gap(px(2.))
        .p(px(2.))
        .rounded(Radius::pill())
        .border_1()
        .border_color(t.border())
        .bg(t.bg_card())
        .children(segments)
}

/// An on/off switch; the caller attaches the click.
fn toggle(t: Theme, id: &'static str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .w(px(34.))
        .h(px(20.))
        .px(px(2.))
        .rounded(Radius::pill())
        .border_1()
        .border_color(if on { t.border_focus() } else { t.border() })
        .bg(if on { t.icon() } else { t.bg_card() })
        .flex()
        .items_center()
        .when(on, |el| el.justify_end())
        .cursor_pointer()
        .child(
            div()
                .w(px(14.))
                .h(px(14.))
                .rounded(Radius::pill())
                .bg(if on { t.on_accent() } else { t.text_muted() }),
        )
}

/// The least widths of the opacity row's text and control. With the row's 24px gap they
/// fit the 322px row of a 620px window.
const OPACITY_TEXT_MIN_PX: f32 = 130.;
const OPACITY_MIN_PX: f32 = 160.;

/// The slider step under `x`, on a track from `left` that is `width` wide; past an end it is
/// that end's value, and a track with no width gives none.
fn opacity_at(x: f32, left: f32, width: f32) -> Option<u8> {
    // `as u8` cuts the fraction and turns a negative into 0.
    (width > 0.).then(|| (((x - left) / width * 51.) as u8).min(50) * 2)
}

/// What a key pressed while the settings window is open does.
#[derive(Debug, PartialEq, Eq)]
enum WindowKey {
    /// Left to the usual shortcuts and leader.
    Pass,
    Swallow,
    Erase,
    Type(String),
}

/// Nothing that would write to a pane passes, a paste included.
fn window_key(ks: &Keystroke, armed: bool) -> WindowKey {
    let m = ks.modifiers;
    let leader = is_leader(&ks.key, m.control, m.shift, m.alt);
    if armed {
        // A second leader sends a NUL to the pane.
        return if leader || leader_action(&ks.key) == Some(AppShortcut::PasteClipboard) {
            WindowKey::Swallow
        } else {
            WindowKey::Pass
        };
    }
    if leader {
        return WindowKey::Pass;
    }
    // The search gets the text the pane would have got, AltGr and all.
    let sent = map_keystroke(&ks.key, ks.key_char.as_deref(), m.control, m.shift, m.alt);
    let text = match sent {
        InputAction::Shortcut(AppShortcut::PasteClipboard) => return WindowKey::Swallow,
        InputAction::Shortcut(_) => return WindowKey::Pass,
        InputAction::WritePty(bytes) => String::from_utf8(bytes).unwrap_or_default(),
        InputAction::Ignore => String::new(),
    };
    if !text.is_empty() && !text.chars().any(char::is_control) {
        WindowKey::Type(text)
    } else if ks.key.eq_ignore_ascii_case("backspace") {
        WindowKey::Erase
    } else {
        WindowKey::Swallow
    }
}

/// Forces the OS window to the chosen appearance and resolves the theme against it.
pub(super) fn apply_appearance(theme: &mut Theme, cx: &mut gpui::App) {
    cx.set_window_appearance(theme.appearance.window_override());
    theme.resolve(cx.window_appearance());
}

impl ArvineView {
    /// Every way of opening the window goes through here: it starts at Appearance, unsearched.
    pub(super) fn toggle_view_settings(&mut self, cx: &mut Context<Self>) {
        self.show_view_settings = !self.show_view_settings;
        self.settings_page = Page::Appearance;
        self.settings_query.clear();
        cx.notify();
    }

    /// Takes the keys that belong to the open window; true when `ks` was one of them.
    pub(super) fn settings_key(
        &mut self,
        ks: &Keystroke,
        armed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        match window_key(ks, armed) {
            WindowKey::Pass => return false,
            WindowKey::Swallow => {}
            WindowKey::Erase => {
                self.settings_query.pop();
            }
            WindowKey::Type(text) => self.settings_query.push_str(&text),
        }
        self.leader_armed = None;
        cx.notify();
        true
    }

    pub(super) fn end_dragging_opacity(&mut self) {
        if self.dragging_opacity {
            self.dragging_opacity = false;
            let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
        }
    }

    pub(super) fn toggle_frosted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme.frosted = !self.theme.frosted;
        window.set_background_appearance(self.theme.window_background());
        let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
        cx.notify();
    }

    fn set_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        self.theme.appearance = appearance;
        apply_appearance(&mut self.theme, cx);
        let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
        cx.notify();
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
            .gap(Space::sm())
            .text_xs()
            .text_color(t.text_muted())
            .child(sheen(px(0.), t.light))
            .child(
                status_left_box()
                    .child(
                        status_button("status-view-btn")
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
                            .tooltip(tooltips::tip(t, "View Settings".to_string()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_view_settings(cx);
                                }),
                            )
                            .child(panels::render_layered_glass_icon(t, 16.0))
                            .child("View"),
                    )
                    .child(self.code_peek_button(cx))
                    .child(status_text_box().child(status_left)),
            )
            .child(
                status_text_box().child(if leader_live(self.leader_armed, Instant::now()) {
                    leader_hint()
                } else {
                    crate::shortcuts::status_hint()
                }),
            )
            .into_any_element()
    }

    fn code_peek_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let shown = self.wiring.tab.shown();
        let pending = self.pending_number();
        status_button("status-peek-btn")
            .bg(if shown {
                t.bg_card_active()
            } else {
                t.bg_card()
            })
            .border_1()
            .border_color(if shown { t.border_focus() } else { t.border() })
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
            .child(icons::code_peek(14.0, t))
            .child("Code Peek")
            .when(pending > 0, |el| {
                el.child(div().text_color(t.text_muted()).child(pending.to_string()))
            })
    }

    /// The rows of the open page, or of every page that matches the search.
    fn view_section(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let t = self.theme;
        let all = rows();
        let shown = visible(&all, self.settings_page, &self.settings_query);
        let last = shown.len().saturating_sub(1);
        shown
            .iter()
            .enumerate()
            .map(|(i, row)| {
                // Only the opacity control gives way in a small window.
                let (text_min, control) = match row.control {
                    Control::Opacity => (
                        OPACITY_TEXT_MIN_PX,
                        // A column, so the control stretches to whatever width is left.
                        div()
                            .w(px(240.))
                            .min_w(px(OPACITY_MIN_PX))
                            .flex()
                            .flex_col(),
                    ),
                    _ => (0., div().flex_shrink_0()),
                };
                div()
                    .flex_shrink_0()
                    .py(px(10.))
                    .when(i < last, |el| el.border_b_1().border_color(t.border()))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(24.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(text_min))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(t.text_primary())
                                    .child(row.title),
                            )
                            .when(!row.detail.is_empty(), |el| {
                                el.child(div().text_color(t.text_muted()).child(row.detail))
                            }),
                    )
                    .child(control.child(self.control(&row.control, cx)))
            })
            .collect()
    }

    fn control(&self, control: &Control, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        match control {
            Control::Theme => {
                let choices = [
                    ("vs-dark", "Dark", Appearance::Dark),
                    ("vs-light", "Light", Appearance::Light),
                    ("vs-auto", "Auto", Appearance::Auto),
                ];
                let segments = choices.map(|(id, label, appearance)| {
                    segment(t, id, label, t.appearance == appearance).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.set_appearance(appearance, cx)),
                    )
                });
                segmented(t, segments).into_any_element()
            }
            Control::Surface => {
                // Solid keeps the glass style, so that turning glass on again restores it.
                let choices = [
                    (
                        "vs-frosted-liquid",
                        "Frosted",
                        Some(GlassStyle::FrostedLiquid),
                    ),
                    ("vs-liquid", "Liquid", Some(GlassStyle::Liquid)),
                    ("vs-solid", "Solid", None),
                ];
                let segments = choices.map(|(id, label, style)| {
                    let active = match style {
                        Some(style) => t.frosted && t.glass_style == style,
                        None => !t.frosted,
                    };
                    segment(t, id, label, active).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            let kept = this.theme.glass_style;
                            this.set_glass_mode(style.is_some(), style.unwrap_or(kept), window, cx);
                        }),
                    )
                });
                segmented(t, segments).into_any_element()
            }
            Control::Opacity => self.opacity_control(cx).into_any_element(),
            Control::ReviewMode => {
                let choices = [
                    ("vs-review-no", "No", ReviewMode::No),
                    ("vs-review-light", "Light", ReviewMode::Light),
                    ("vs-review-heavy", "Heavy", ReviewMode::Heavy),
                ];
                let segments = choices.map(|(id, label, mode)| {
                    segment(t, id, label, t.review_mode == mode).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.set_review_mode(mode, cx)),
                    )
                });
                segmented(t, segments).into_any_element()
            }
            Control::AutoAdvance => {
                let (next, keep) = (t.auto_advance, t.keep_history);
                toggle(t, "vs-auto-advance", next)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.set_edit_prefs(!next, keep, cx)),
                    )
                    .into_any_element()
            }
            Control::KeepHistory => {
                let (next, keep) = (t.auto_advance, t.keep_history);
                toggle(t, "vs-history", keep)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.set_edit_prefs(next, !keep, cx)),
                    )
                    .into_any_element()
            }
            Control::TerminalFont => self.terminal_font_control(cx),
            Control::TerminalSize => self.terminal_size_control(cx),
            Control::Keys(keys) => div()
                .px(px(5.))
                .py(px(1.))
                .rounded(Radius::sm())
                .bg(t.bg_base())
                .border_1()
                .border_color(t.border())
                .font_family("Consolas")
                .text_size(px(10.))
                .text_color(t.text_muted())
                .child(keys.clone())
                .into_any_element(),
        }
    }

    fn opacity_control(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let current_pct = t.opacity_pct;

        let thumb_pct = current_pct.min(100).div_ceil(2) * 2;
        let slider_steps = (0u8..=50).map(|step| {
            let pct = step * 2;
            let filled = pct <= current_pct;
            div()
                .id(("opacity-step", usize::from(step)))
                // Equal widths, so that where a value sits never depends on the current one.
                .flex_1()
                .min_w(px(0.))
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
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, _| {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.end_dragging_opacity();
                    }
                }))
                .child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .bg(if filled { t.icon() } else { t.border() }),
                )
        });
        // Drawn over the steps and centred on its own, taking no width from them. Two colours,
        // as no one colour stands out on both the filled and the empty steps.
        let knob = div()
            .absolute()
            .top(px(4.))
            .left(gpui::relative((f32::from(thumb_pct / 2) + 0.5) / 51.))
            .ml(px(-6.))
            .size(px(12.))
            .rounded(Radius::pill())
            .bg(t.text_primary())
            .border_2()
            .border_color(t.on_accent());
        // Heard by the window, not by an element: the settings window blocks the root's
        // listeners, and a drag goes on past the track and past the window.
        let view = cx.entity();
        let drag = canvas(
            |_, _, _| (),
            move |track, _, window, _| {
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && view.read(cx).dragging_opacity {
                        view.update(cx, |this, cx| this.drag_opacity(ev, track, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(Space::sm())
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .px(Space::xs())
                            .py(px(2.))
                            .rounded(Radius::pill())
                            .bg(t.bg_card())
                            .border_1()
                            .border_color(t.border())
                            .child(
                                div()
                                    .relative()
                                    .flex()
                                    .flex_row()
                                    .children(slider_steps)
                                    .child(knob)
                                    .child(drag),
                            ),
                    )
                    .child(
                        div()
                            .w(px(36.))
                            .flex()
                            .justify_end()
                            .font_family("Consolas")
                            .text_size(px(10.))
                            .text_color(t.text_primary())
                            .child(format!("{current_pct}%")),
                    ),
            )
            .child(div().flex().flex_row().gap(px(4.)).children(
                [20u8, 36, 60, 85].into_iter().map(|preset| {
                    let active = current_pct == preset;
                    div()
                        .id(("vs-opacity-preset", usize::from(preset)))
                        .flex_1()
                        .min_w(px(0.))
                        .py(px(3.))
                        .rounded(Radius::pill())
                        .bg(if active {
                            t.bg_card_active()
                        } else {
                            t.bg_card()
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
            ))
    }

    /// One pointer move of a slider drag; `track` is where the steps were painted.
    fn drag_opacity(&mut self, ev: &MouseMoveEvent, track: Bounds<Pixels>, cx: &mut Context<Self>) {
        if ev.pressed_button != Some(MouseButton::Left) {
            return self.end_dragging_opacity();
        }
        let x = f32::from(ev.position.x);
        let (left, width) = (f32::from(track.left()), f32::from(track.size.width));
        if let Some(pct) = opacity_at(x, left, width) {
            self.set_opacity_pct(pct, false, cx);
        }
    }

    pub(super) fn render_view_settings_popover(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let query = self.settings_query.clone();
        let searching = !query.trim().is_empty();

        let search = div()
            .flex()
            .items_center()
            .gap(Space::sm())
            .px(px(10.))
            .py(px(5.))
            .mb(Space::sm())
            .rounded(Radius::pill())
            .bg(t.bg_card())
            .border_1()
            .border_color(t.border_focus())
            .child(icons::icon(icons::SEARCH, 13., t.icon()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_color(if query.is_empty() {
                        t.text_muted()
                    } else {
                        t.text_primary()
                    })
                    .child(if query.is_empty() {
                        "Search settings".to_string()
                    } else {
                        query
                    }),
            );
        let pages = Page::ALL.map(|page| {
            let open = !searching && self.settings_page == page;
            div()
                .id(page.label())
                .flex()
                .items_center()
                .gap(Space::sm())
                .px(px(10.))
                .py(px(5.))
                .rounded(Radius::md())
                .text_size(px(13.))
                .when(open, |el| el.bg(t.bg_card_active()))
                .text_color(if open {
                    t.text_primary()
                } else {
                    t.text_secondary()
                })
                .cursor_pointer()
                .hover(|s| s.bg(t.bg_card_active()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.settings_page = page;
                        this.settings_query.clear();
                        cx.notify();
                    }),
                )
                .child(icons::icon(page.icon(), 14., t.icon()))
                .child(page.label())
        });
        let title = if searching {
            "Search results"
        } else {
            self.settings_page.label()
        };
        let close = div()
            .id("view-settings-close")
            .size(px(24.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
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
            .child(icons::icon(icons::CLOSE, 14., t.icon()));
        let found = self.view_section(cx);
        let none = found.is_empty();
        let list = div()
            // Each page keeps its own scroll position.
            .id(("settings-rows", self.settings_page as usize))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(found)
            .when(none, |el| {
                el.child(div().text_color(t.text_muted()).child("No settings match."))
            });

        let card = div()
            .id("view-settings-popover")
            .occlude()
            .w(px(760.))
            .h(px(520.))
            // Shrinks rather than leaving a small window.
            .max_w_full()
            .max_h_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_hidden()
            .rounded(Radius::lg())
            .bg(t.bg_floating())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .text_xs()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(sheen(Radius::lg() - px(1.), t.light))
            .child(
                div()
                    .w(px(208.))
                    .flex_shrink_0()
                    .px(px(8.))
                    .py(px(12.))
                    .border_r_1()
                    .border_color(t.border())
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(search)
                    .children(pages),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .px(px(24.))
                    .py(px(20.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .pb(Space::sm())
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(t.text_primary())
                                    .child(title),
                            )
                            .child(close),
                    )
                    .child(list),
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
            .p(px(12.))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_view_settings = false;
                    this.end_dragging_opacity();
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

    fn key(text: &'static str, key_char: Option<&str>) -> Keystroke {
        let mut ks = Keystroke::parse(text).unwrap();
        ks.key_char = key_char.map(str::to_string);
        ks
    }

    #[test]
    fn typing_edits_the_search() {
        let table = [
            ("a", Some("a"), WindowKey::Type("a".into())),
            ("shift-a", Some("A"), WindowKey::Type("A".into())),
            ("7", Some("7"), WindowKey::Type("7".into())),
            ("e", Some("\u{e9}"), WindowKey::Type("\u{e9}".into())),
            ("space", Some(" "), WindowKey::Type(" ".into())),
            ("space", None, WindowKey::Type(" ".into())),
            ("backspace", None, WindowKey::Erase),
        ];
        for (name, key_char, want) in table {
            assert_eq!(window_key(&key(name, key_char), false), want, "{name}");
        }
    }

    /// Whatever the terminal would be sent is typed, erased or dropped, never passed on.
    #[test]
    fn nothing_that_writes_to_a_pane_passes() {
        let names = [
            "enter",
            "tab",
            "up",
            "down",
            "left",
            "right",
            "home",
            "end",
            "delete",
            "pageup",
            "f5",
            "ctrl-c",
            "ctrl-d",
            "ctrl-z",
            "alt-b",
            "ctrl-v",
            "ctrl-shift-v",
            "a",
            "space",
            "backspace",
            "shift-enter",
            "ctrl-backspace",
        ];
        for name in names {
            let got = window_key(&key(name, None), false);
            assert_ne!(got, WindowKey::Pass, "{name}");
        }
        // After the leader: a second leader is a NUL, and v pastes.
        for name in ["ctrl-space", "v"] {
            assert_eq!(
                window_key(&key(name, None), true),
                WindowKey::Swallow,
                "{name}"
            );
        }
    }

    #[test]
    fn shortcuts_and_the_leader_still_run() {
        for name in [
            "ctrl-shift-n",
            "ctrl-shift-p",
            "ctrl-shift-w",
            "ctrl-shift-t",
            "ctrl-shift-c",
            "ctrl-space",
        ] {
            assert_eq!(
                window_key(&key(name, None), false),
                WindowKey::Pass,
                "{name}"
            );
        }
        for name in ["h", "l", "i", "m"] {
            assert_eq!(
                window_key(&key(name, Some(name)), true),
                WindowKey::Pass,
                "{name}"
            );
        }
    }

    /// Every key with every modifier set, against what the terminal would have been sent.
    #[test]
    fn selfcheck_every_keystroke_types_passes_or_is_dropped() {
        let names = [
            "a",
            "b",
            "c",
            "h",
            "v",
            "y",
            "7",
            "2",
            "@",
            "[",
            "-",
            "space",
            "enter",
            "tab",
            "escape",
            "backspace",
            "delete",
            "insert",
            "up",
            "pageup",
            "f5",
        ];
        let chars = [
            None,
            Some(""),
            Some("a"),
            Some("A"),
            Some(" "),
            Some("@"),
            Some("\u{e9}"),
            Some("\u{65e5}\u{672c}"),
            Some("\r"),
            Some("\t"),
            Some("\u{7f}"),
        ];
        let mut cases = 0;
        for name in names {
            for bits in 0..8u8 {
                for key_char in chars {
                    for armed in [false, true] {
                        let mut ks = key("a", key_char);
                        ks.key = name.to_string();
                        ks.modifiers.control = bits & 1 != 0;
                        ks.modifiers.shift = bits & 2 != 0;
                        ks.modifiers.alt = bits & 4 != 0;
                        let m = ks.modifiers;
                        let got = window_key(&ks, armed);
                        let case = format!("{name} {bits} {key_char:?} {armed}: {got:?}");
                        cases += 1;
                        let leader = is_leader(name, m.control, m.shift, m.alt);
                        let paste = Some(AppShortcut::PasteClipboard);
                        if armed {
                            let writes = leader || leader_action(name) == paste;
                            assert_eq!(got == WindowKey::Swallow, writes, "{case}");
                            assert_eq!(got == WindowKey::Pass, !writes, "{case}");
                            continue;
                        }
                        if let WindowKey::Type(text) = &got {
                            assert!(!text.is_empty(), "{case}");
                            assert!(!text.chars().any(char::is_control), "{case}");
                        }
                        let sent = map_keystroke(name, key_char, m.control, m.shift, m.alt);
                        match sent {
                            _ if leader => assert_eq!(got, WindowKey::Pass, "{case}"),
                            InputAction::Shortcut(s) => {
                                assert_eq!(got == WindowKey::Pass, Some(s) != paste, "{case}")
                            }
                            InputAction::WritePty(bytes) => {
                                assert_ne!(got, WindowKey::Pass, "{case}");
                                // Text the terminal would get as typed, the search gets.
                                let typed = key_char.filter(|c| {
                                    !c.is_empty()
                                        && c.as_bytes() == bytes
                                        && !c.chars().any(char::is_control)
                                });
                                if let Some(c) = typed {
                                    assert_eq!(got, WindowKey::Type(c.to_string()), "{case}");
                                }
                            }
                            InputAction::Ignore => assert_ne!(got, WindowKey::Pass, "{case}"),
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 21 * 8 * 11 * 2);
    }

    #[test]
    fn switch_slider_and_text_sizes_look_as_specified() {
        let src = include_str!("settings_overlay.rs").replace("\r\n", "\n");
        let src = &src[..src.find("#[cfg(test)]").unwrap()];
        let part = |from: &str, to: &str| {
            let rest = &src[src.find(from).expect(from)..];
            rest[..rest.find(to).expect(to)].to_string()
        };
        let table = [
            ("fn toggle(", "enum WindowKey", "if on { t.icon() }"),
            (
                "fn toggle(",
                "enum WindowKey",
                ".bg(if on { t.on_accent() } else { t.text_muted() })",
            ),
            ("let filled =", "fn render_view_settings", "t.icon()"),
            ("let knob =", "let view =", ".border_color(t.on_accent())"),
            ("fn view_section(", "fn control(", ".text_size(px(13.))"),
            ("let pages =", "let title =", ".text_size(px(13.))"),
            (
                "fn view_section(",
                "fn control(",
                ".min_w(px(OPACITY_MIN_PX))",
            ),
            ("fn view_section(", "fn control(", ".flex_col(),"),
        ];
        for (from, to, needle) in table {
            assert!(part(from, to).contains(needle), "{from}: {needle}");
        }
    }

    /// The knob of a switch that is on against its track, and the slider knob against the
    /// steps under it: its ring on the filled ones, its core on the empty ones.
    #[test]
    fn the_knobs_stand_out_on_their_tracks() {
        let luminance = |c: gpui::Rgba| {
            let lin = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
        };
        for light in [false, true] {
            let mut t = Theme::from_prefs(Default::default());
            t.light = light;
            let table = [
                ("on knob", t.on_accent(), t.icon()),
                ("ring on filled", t.on_accent(), t.icon()),
                ("core on empty", t.text_primary(), t.border()),
                ("core in ring", t.text_primary(), t.on_accent()),
            ];
            for (what, a, b) in table {
                let (a, b) = (luminance(a), luminance(b));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(ratio >= 3.0, "{what}, light {light}: {ratio}");
            }
        }
    }

    /// No layout can run here, so the widths are added up and the source is read.
    #[test]
    fn the_opacity_row_fits_a_small_window_and_its_steps_are_equal() {
        let spare = 322. - (OPACITY_TEXT_MIN_PX + 24. + OPACITY_MIN_PX);
        assert!((4. ..=16.).contains(&spare), "{spare}");

        let src = include_str!("settings_overlay.rs").replace("\r\n", "\n");
        let src = &src[..src.find("#[cfg(test)]").unwrap()];
        let from = src.find("fn opacity_control(").unwrap();
        let body = &src[from..src.find("fn render_view_settings_popover").unwrap()];
        // Each on one line of its own; indentation is dropped.
        let lines: Vec<&str> = body.lines().map(str::trim).collect();
        let flat = lines.concat();
        let steps = &flat[flat.find(".id((\"opacity-step\"").unwrap()..];
        let steps = &steps[..steps.find("let knob").unwrap()];
        assert!(steps.contains(".flex_1().min_w(px(0.))"), "steps");
        assert!(!steps.contains("px(12.)"), "a step holds the knob");
        let knob = &flat[flat.find("let knob").unwrap()..];
        assert!(knob.starts_with("let knob = div().absolute()"), "knob");
        assert!(
            flat.contains(".children(slider_steps).child(knob)"),
            "knob on top"
        );
        let presets = &flat[flat.find("\"vs-opacity-preset\"").unwrap()..];
        assert!(presets.contains(".flex_1().min_w(px(0.))"), "presets");
        assert!(!flat.contains(".w(px(240.))"), "a fixed width");
    }

    #[test]
    fn a_drag_gives_the_step_under_the_pointer_and_stops_at_both_ends() {
        let (left, width) = (100., 255.); // 51 steps of 5px
        let table = [
            (left, 0),
            (left + width, 100),
            (left - 0.1, 0),
            (left - 5000., 0),
            (-5000., 0),
            (left + width + 0.1, 100),
            (left + 5000., 100),
            (left + 4.9, 0),
            (left + 5.1, 2),
            (left + 127.5, 50),
            (left + 249.9, 98),
            (left + 250.1, 100),
        ];
        for (x, pct) in table {
            assert_eq!(opacity_at(x, left, width), Some(pct), "{x}");
        }
        for width in [51., 160., 173.3, 255., 1000.] {
            for step in 0u8..=50 {
                let x = left + (f32::from(step) + 0.5) * width / 51.;
                let got = opacity_at(x, left, width);
                assert_eq!(got, Some(step * 2), "{width} {step}");
            }
        }
        for width in [0., -1., f32::NAN] {
            for x in [0., left, 5000.] {
                assert_eq!(opacity_at(x, left, width), None, "{width} {x}");
            }
        }
    }

    /// The rules of a narrow window: the hint is cut first, then the status text, never a
    /// button. No layout runs here, so the settings that make the rules are read.
    #[test]
    fn status_bar_texts_give_way_and_are_cut_on_one_line() {
        // The hint and the status text share this box.
        let mut text = status_text_box();
        let style = text.style();
        assert_ne!(style.flex_shrink, Some(0.), "it may give way");
        assert_eq!(style.min_size.width, Some(px(0.).into()), "down to nothing");
        assert_eq!(style.overflow.x, Some(gpui::Overflow::Hidden));
        assert_eq!(style.text.white_space, Some(gpui::WhiteSpace::Nowrap));
        assert!(matches!(
            style.text.text_overflow,
            Some(gpui::TextOverflow::Truncate(_))
        ));
    }

    /// In a wide window the boxes are the size of what they hold, as the bare texts were.
    #[test]
    fn status_bar_boxes_take_no_size_of_their_own() {
        for (name, mut el) in [("text", status_text_box()), ("left", status_left_box())] {
            let style = el.style();
            assert_eq!(style.size.width, None, "{name}");
            assert_eq!(style.flex_basis, None, "{name}");
            assert!(style.flex_grow.unwrap_or(0.) == 0., "{name}");
        }
        assert_eq!(status_text_box().style().max_size.width, None);
    }

    /// The rules above hold only if the bar is built from these boxes. It cannot be built
    /// without a window, so the source is read.
    #[test]
    fn status_bar_is_built_from_the_boxes_that_keep_the_rules() {
        let src = include_str!("settings_overlay.rs").replace("\r\n", "\n");
        let src = &src[..src.find("#[cfg(test)]").expect("tests")];
        let from = src.find("fn render_status_bar(").expect("bar");
        let body = &src[from..src.find("fn view_section(").expect("end of bar")];
        let body: String = body.split_whitespace().collect();
        for (needle, times) in [
            (".justify_between().gap(Space::sm())", 1),
            ("status_left_box()", 1),
            ("status_text_box().child(status_left)", 1),
            ("status_text_box().child(ifleader_live(", 1),
            ("status_button(\"status-view-btn\")", 1),
            ("status_button(\"status-peek-btn\")", 1),
        ] {
            assert_eq!(body.matches(needle).count(), times, "{needle}");
        }
    }

    #[test]
    fn status_bar_left_side_gives_way_only_after_the_hint() {
        let mut left = status_left_box();
        let style = left.style();
        assert_eq!(style.flex_shrink, Some(0.), "the hint shrinks first");
        assert_eq!(
            style.max_size.width,
            Some(relative(1.).into()),
            "never wider than the bar"
        );
    }

    #[test]
    fn status_bar_buttons_never_shrink() {
        for id in ["status-view-btn", "status-peek-btn"] {
            assert_eq!(status_button(id).style().flex_shrink, Some(0.), "{id}");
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

#[cfg(test)]
#[path = "selfcheck_slider_past_the_end.rs"]
mod slider_selfcheck;
