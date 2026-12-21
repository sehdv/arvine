//! Whiteboard drawer: workspace shared notes, pin state, and expandable reply threads.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{div, prelude::*, px, rgba, Context, MouseButton};
use zmux_mux::whiteboard::WhiteboardNote;
use zmux_mux::workspace::Workspace;

use super::tooltips::tip;
use super::ZmuxView;
use crate::theme::{warm_orange, Radius, Space, Theme};

/// Drawer width in px (used for both rendering and PTY canvas sizing).
pub(super) const WHITEBOARD_DRAWER_W_PX: f32 = 360.0;

fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Sort whiteboard notes with pinned items first, then most recently touched (`last_seq` desc).
pub fn sorted_whiteboard_notes(
    notes: &BTreeMap<String, WhiteboardNote>,
    pinned_only: bool,
) -> Vec<&WhiteboardNote> {
    let mut out: Vec<&WhiteboardNote> = notes
        .values()
        .filter(|n| !pinned_only || n.pinned)
        .collect();
    out.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.last_seq.cmp(&a.last_seq))
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

/// Compact human-readable age suffix matching mux digest formatting.
pub fn format_relative_age(now_ms: u64, then_ms: u64) -> String {
    let secs = now_ms.saturating_sub(then_ms) / 1000;
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86399 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86400),
    }
}

fn chip_button(
    t: Theme,
    id: impl Into<gpui::ElementId>,
    label: String,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(Space::sm())
        .py(px(3.))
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
            t.text_muted()
        })
        .cursor_pointer()
        .child(label)
}

fn render_note_card(
    t: Theme,
    ws_id: u64,
    note: &WhiteboardNote,
    is_expanded: bool,
    now_ms: u64,
    cx: &mut Context<ZmuxView>,
) -> gpui::AnyElement {
    let key_for_select = note.key.clone();
    let key_for_pin = note.key.clone();
    let text_for_pin = note.text.clone();
    let author_for_pin = note.author_pane;
    let next_pinned = !note.pinned;
    let key_for_del = note.key.clone();
    let age_label = format_relative_age(now_ms, note.updated_ms);
    let reply_count = note.replies.len();

    div()
        .id(("wb-note", note.last_seq))
        .p(Space::sm())
        .rounded(Radius::md())
        .bg(if is_expanded {
            t.bg_card_active()
        } else {
            t.bg_card()
        })
        .border_1()
        .border_color(if note.pinned {
            warm_orange(0x88)
        } else if is_expanded {
            t.border_focus()
        } else {
            t.border()
        })
        .flex()
        .flex_col()
        .gap(Space::xs())
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                if this.selected_wb_note.as_deref() == Some(key_for_select.as_str()) {
                    this.selected_wb_note = None;
                } else {
                    this.selected_wb_note = Some(key_for_select.clone());
                }
                cx.notify();
            }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(Space::xs())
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
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(Radius::sm())
                                .bg(t.bg_base())
                                .border_1()
                                .border_color(t.border())
                                .font_family("Consolas")
                                .text_color(t.text_primary())
                                .child(note.key.clone()),
                        )
                        .when(note.pinned, |el| {
                            el.child(
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(Radius::sm())
                                    .bg(rgba(0xfb923c1f))
                                    .border_1()
                                    .border_color(warm_orange(0x80))
                                    .text_size(px(10.))
                                    .text_color(warm_orange(0xff))
                                    .child("PIN"),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .id(("wb-pin", note.last_seq))
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(Radius::sm())
                                .bg(t.bg_header())
                                .border_1()
                                .border_color(if note.pinned {
                                    warm_orange(0x80)
                                } else {
                                    t.border()
                                })
                                .text_color(if note.pinned {
                                    warm_orange(0xff)
                                } else {
                                    t.text_muted()
                                })
                                .cursor_pointer()
                                .tooltip(tip(
                                    t,
                                    if note.pinned {
                                        "Unpin note".into()
                                    } else {
                                        "Pin note".into()
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let mut mgr =
                                            this.manager.lock().unwrap_or_else(|e| e.into_inner());
                                        let _ = mgr.whiteboard_set(
                                            ws_id,
                                            key_for_pin.clone(),
                                            text_for_pin.clone(),
                                            author_for_pin,
                                            next_pinned,
                                        );
                                        drop(mgr);
                                        cx.notify();
                                    }),
                                )
                                .child(if note.pinned { "★" } else { "☆" }),
                        )
                        .child(
                            div()
                                .id(("wb-del", note.last_seq))
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(Radius::sm())
                                .bg(t.bg_header())
                                .border_1()
                                .border_color(t.border())
                                .text_color(t.text_muted())
                                .cursor_pointer()
                                .hover(|s| s.text_color(t.diff_del()))
                                .tooltip(tip(t, "Delete note".into()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let mut mgr =
                                            this.manager.lock().unwrap_or_else(|e| e.into_inner());
                                        let _ = mgr.whiteboard_delete(ws_id, &key_for_del);
                                        drop(mgr);
                                        if this.selected_wb_note.as_deref()
                                            == Some(key_for_del.as_str())
                                        {
                                            this.selected_wb_note = None;
                                        }
                                        cx.notify();
                                    }),
                                )
                                .child("✕"),
                        ),
                ),
        )
        .child(
            div()
                .text_color(t.text_secondary())
                .child(note.text.clone()),
        )
        .child(
            div()
                .pt(px(2.))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .text_size(px(10.))
                .text_color(t.text_muted())
                .child(format!(
                    "{} · r{} · {}",
                    note.author_pane
                        .map_or_else(|| "host".to_string(), |p| format!("p{p}")),
                    note.revision,
                    age_label
                ))
                .child(if reply_count > 0 {
                    format!(
                        "{reply_count} {} {}",
                        if reply_count == 1 { "reply" } else { "replies" },
                        if is_expanded { "▾" } else { "▸" }
                    )
                } else {
                    "0 replies".to_string()
                }),
        )
        .when(is_expanded && !note.replies.is_empty(), |el| {
            el.child(
                div()
                    .mt(px(2.))
                    .pl(Space::sm())
                    .border_l_2()
                    .border_color(t.border_focus())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(note.replies.iter().map(|reply| {
                        let author = reply
                            .author_pane
                            .map_or_else(|| "host".to_string(), |p| format!("p{p}"));
                        div()
                            .p(px(6.))
                            .rounded(Radius::sm())
                            .bg(t.bg_base())
                            .border_1()
                            .border_color(t.border())
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_between()
                                    .text_size(px(10.))
                                    .text_color(t.text_muted())
                                    .child(author)
                                    .child(format_relative_age(now_ms, reply.at_ms)),
                            )
                            .child(
                                div()
                                    .text_color(t.text_secondary())
                                    .child(reply.text.clone()),
                            )
                    })),
            )
        })
        .into_any_element()
}

impl ZmuxView {
    pub(super) fn render_whiteboard_drawer(
        &self,
        active_ws: Option<&Workspace>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let ws_id = active_ws.map(|w| w.id);
        let now_ms = current_epoch_ms();
        let total_notes = active_ws.map_or(0, |w| w.whiteboard.notes.len());
        let pinned_count = active_ws.map_or(0, |w| {
            w.whiteboard.notes.values().filter(|n| n.pinned).count()
        });
        let visible_notes: Vec<WhiteboardNote> = active_ws
            .map(|w| {
                sorted_whiteboard_notes(&w.whiteboard.notes, self.wb_pinned_only)
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        div()
            .id("whiteboard-scroll")
            .w(px(WHITEBOARD_DRAWER_W_PX))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .bg(t.bg_panel())
            .border_l_1()
            .border_color(t.border())
            .p(Space::md())
            .flex()
            .flex_col()
            .gap(Space::sm())
            .text_xs()
            .child(
                div()
                    .pb(Space::xs())
                    .border_b_1()
                    .border_color(t.border())
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(t.text_primary())
                                    .child("◫ Whiteboard"),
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
                                    .child(format!("{total_notes}")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .child(
                                chip_button(
                                    t,
                                    "wb-filter-pinned",
                                    format!("★ {pinned_count}"),
                                    self.wb_pinned_only,
                                )
                                .tooltip(tip(t, "Show pinned notes only".into()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.wb_pinned_only = !this.wb_pinned_only;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .when_some(ws_id, |el, id| {
                                el.when(total_notes > 0, |el| {
                                    el.child(
                                        chip_button(t, "wb-clear", "Clear".into(), false)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    let mut mgr = this
                                                        .manager
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner());
                                                    let _ = mgr.whiteboard_clear(id);
                                                    drop(mgr);
                                                    this.selected_wb_note = None;
                                                    cx.notify();
                                                }),
                                            ),
                                    )
                                })
                            })
                            .child(
                                div()
                                    .id("whiteboard-close")
                                    .px(Space::sm())
                                    .py(px(2.))
                                    .rounded(Radius::sm())
                                    .text_color(t.text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(t.bg_card_active()).text_color(t.text_primary())
                                    })
                                    .tooltip(tip(t, "Close (Esc)".to_string()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.show_whiteboard = false;
                                            cx.notify();
                                        }),
                                    )
                                    .child("✕"),
                            ),
                    ),
            )
            .when(visible_notes.is_empty(), |el| {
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
                        .child(
                            div()
                                .text_color(t.text_primary())
                                .child(if self.wb_pinned_only {
                                    "No pinned notes"
                                } else {
                                    "Whiteboard is empty"
                                }),
                        )
                        .child(div().text_color(t.text_muted()).child(
                            "Post shared notes & review threads from any pane or MCP agent.",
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
                                .child("zmux board set <key> <text>"),
                        ),
                )
            })
            .when_some(ws_id, |el, id| {
                el.children(visible_notes.iter().map(|note| {
                    let is_expanded = self.selected_wb_note.as_deref() == Some(note.key.as_str());
                    render_note_card(t, id, note, is_expanded, now_ms, cx)
                }))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zmux_mux::whiteboard::Whiteboard;

    #[test]
    fn sorted_whiteboard_notes_puts_pinned_first_then_newest_seq() {
        let mut wb = Whiteboard::default();
        wb.set("alpha".into(), "first".into(), Some(1), false, 1_000)
            .expect("set alpha");
        wb.set("beta".into(), "pinned old".into(), Some(2), true, 2_000)
            .expect("set beta");
        wb.set(
            "gamma".into(),
            "newest unpinned".into(),
            Some(1),
            false,
            3_000,
        )
        .expect("set gamma");
        wb.set("delta".into(), "pinned new".into(), Some(3), true, 4_000)
            .expect("set delta");

        let all_keys: Vec<&str> = sorted_whiteboard_notes(&wb.notes, false)
            .into_iter()
            .map(|n| n.key.as_str())
            .collect();
        assert_eq!(all_keys, ["delta", "beta", "gamma", "alpha"]);

        let pinned_keys: Vec<&str> = sorted_whiteboard_notes(&wb.notes, true)
            .into_iter()
            .map(|n| n.key.as_str())
            .collect();
        assert_eq!(pinned_keys, ["delta", "beta"]);
    }

    #[test]
    fn format_relative_age_scales_units_and_handles_clock_skew() {
        assert_eq!(format_relative_age(1_000, 5_000), "0s");
        assert_eq!(format_relative_age(45_000, 0), "45s");
        assert_eq!(format_relative_age(180_000, 0), "3m");
        assert_eq!(format_relative_age(7_200_000, 0), "2h");
        assert_eq!(format_relative_age(172_800_000, 0), "2d");
    }
}
