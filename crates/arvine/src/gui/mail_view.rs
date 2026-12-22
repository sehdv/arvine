//! Mail section of the barn drawer: the active pane's inbox with per-message ack.
use arvine_mux::mailbox::MessageId;
use arvine_mux::workspace::Workspace;
use gpui::{div, prelude::*, px, rgba, Context, ElementId, MouseButton};

use super::tooltips::tip;
use super::ArvineView;
use crate::mail_view::{rows, unread_count};
use crate::theme::{warm_orange, Radius, Space};

impl ArvineView {
    /// None when the active pane has no mail at all.
    pub(super) fn render_mail_section(
        &self,
        ws: &Workspace,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let t = self.theme;
        let (ws_id, pid) = (ws.id, ws.active_pane);
        let mail: Vec<_> = ws.mailbox.iter().cloned().collect();
        let list = rows(&mail, pid);
        if list.is_empty() {
            return None;
        }
        let total = list.len();
        let unread = unread_count(&list);
        let selected = self.selected_mail;
        let button = |label: &'static str, id: ElementId| {
            div()
                .id(id)
                .px(Space::sm())
                .py(px(2.))
                .rounded(Radius::sm())
                .bg(t.bg_header())
                .border_1()
                .border_color(t.border())
                .text_color(t.text_secondary())
                .cursor_pointer()
                .hover(|s| s.bg(t.bg_card_active()).text_color(t.text_primary()))
                .child(label)
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(Space::xs())
                .child(
                    div()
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
                                        .text_size(px(10.))
                                        .text_color(t.text_muted())
                                        .child(format!("MAIL ({total})")),
                                )
                                .when(unread > 0, |el| {
                                    el.child(
                                        div()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(Radius::pill())
                                            .bg(rgba(0xfb923c1f))
                                            .border_1()
                                            .border_color(warm_orange(0x88))
                                            .text_size(px(10.))
                                            .text_color(warm_orange(0xff))
                                            .child(format!("{unread} unread")),
                                    )
                                }),
                        )
                        .when(unread > 0, |el| {
                            el.child(
                                button("Mark all read", "mail-all".into())
                                    .tooltip(tip(t, "Acknowledge every unread message".into()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.ack_all_pane_mail(ws_id, pid, cx);
                                        }),
                                    ),
                            )
                        }),
                )
                .children(list.into_iter().map(|row| {
                    let id: MessageId = row.id;
                    let is_open = selected == Some(id);
                    let body = mail.iter().find(|m| m.id == id).map(|m| m.body.clone());
                    div()
                        .id(("mail-row", id))
                        .p(Space::sm())
                        .rounded(Radius::md())
                        .bg(if is_open {
                            t.bg_card_active()
                        } else {
                            t.bg_card()
                        })
                        .border_1()
                        .border_color(if row.unread {
                            warm_orange(0x99)
                        } else if is_open {
                            t.border_focus()
                        } else {
                            t.border()
                        })
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap(Space::xs())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.selected_mail = if this.selected_mail == Some(id) {
                                    None
                                } else {
                                    Some(id)
                                };
                                cx.notify();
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
                                        .flex_shrink_0()
                                        .w(px(6.))
                                        .h(px(6.))
                                        .rounded(Radius::pill())
                                        .bg(if row.unread {
                                            warm_orange(0xff)
                                        } else {
                                            t.border()
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(Radius::sm())
                                        .bg(t.bg_base())
                                        .border_1()
                                        .border_color(t.border())
                                        .font_family("Consolas")
                                        .text_size(px(10.))
                                        .text_color(t.text_secondary())
                                        .child(format!("p{}", row.from)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .font_weight(if row.unread {
                                                    gpui::FontWeight::BOLD
                                                } else {
                                                    gpui::FontWeight::NORMAL
                                                })
                                                .text_color(t.text_primary())
                                                .child(if row.subject.is_empty() {
                                                    "(no subject)".to_string()
                                                } else {
                                                    row.subject.clone()
                                                }),
                                        )
                                        .when(!is_open, |el| {
                                            el.child(
                                                div().text_color(t.text_muted()).child(row.preview),
                                            )
                                        }),
                                )
                                .when(row.unread, |el| {
                                    el.child(
                                        button("Ack", ("mail-ack", id).into())
                                            .tooltip(tip(t, "Acknowledge this message".into()))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    let mut mgr = this
                                                        .manager
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner());
                                                    let _ = mgr.ack_mail(ws_id, pid, id);
                                                    drop(mgr);
                                                    cx.notify();
                                                }),
                                            ),
                                    )
                                }),
                        )
                        .when(is_open, |el| {
                            el.when_some(body, |el, text| {
                                el.child(
                                    div()
                                        .p(Space::sm())
                                        .rounded(Radius::sm())
                                        .bg(t.bg_base())
                                        .border_1()
                                        .border_color(t.border())
                                        .font_family("Consolas")
                                        .text_color(t.text_secondary())
                                        .child(text),
                                )
                            })
                        })
                }))
                .into_any_element(),
        )
    }
}
