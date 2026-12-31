//! The top bar's button for the panes that wait for the user, and the list under it.

use std::time::Duration;

use arvine_mux::waiting::Waiting;
use arvine_mux::workspace::{NoticeKind, PaneId, WorkspaceId};
use gpui::{
    anchored, deferred, div, point, prelude::*, px, Context, KeyDownEvent, MouseButton,
    MouseDownEvent, Task, Window,
};

use super::menu::peek_count;
use super::tooltips::tip;
use super::{icons, ArvineView};
use crate::palette::PaletteAction;
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space};

/// Most rows the list shows; the rest are only counted.
const ROWS: usize = 10;
/// Most characters kept of a text a program sent; the row cuts it again to its width.
const CUT: usize = 120;

/// The open list.
pub(super) struct Open {
    /// The rows as first shown, so that none jumps while the list is read.
    order: Vec<(WorkspaceId, PaneId)>,
    /// Redraws the ages once a minute; dropped, and so stopped, with the list.
    _minute: Task<()>,
}

fn age(waited: Option<Duration>) -> String {
    match waited.map_or(0, |d| d.as_secs() / 60) {
        0 => "now".to_string(),
        m @ 1..=59 => format!("{m} min"),
        m => format!("{} h", m / 60),
    }
}

/// Characters that take no room or turn the text around.
fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{61c}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
    )
}

/// The first line of `text` with something to read in it, as plain text of at most CUT characters.
fn line(text: &str) -> String {
    let breaks = [
        '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    let unseen = |c: char| c.is_whitespace() || c.is_control() || hidden(c);
    let plain = |part: &str| {
        // Trimmed first: the spaces that pad a line are not text that was cut off.
        let mut chars = part
            .trim_matches(unseen)
            .chars()
            .filter(|&c| !hidden(c))
            .map(|c| if c.is_control() { ' ' } else { c });
        let mut out: String = chars.by_ref().take(CUT).collect();
        if chars.next().is_some() {
            out.push('…');
        }
        out
    };
    text.split(breaks)
        .map(plain)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
}

fn row_text(title: Option<&str>, body: &str) -> String {
    let body = line(body);
    match title {
        Some(title) if body.is_empty() => line(title),
        _ => body,
    }
}

/// Drops what left `now` from `order` and puts what is new at the end.
fn keep_order<K: PartialEq + Copy>(order: &mut Vec<K>, now: &[K]) {
    order.retain(|k| now.contains(k));
    let new: Vec<K> = now.iter().filter(|k| !order.contains(k)).copied().collect();
    order.extend(new);
}

/// How many rows are shown and how many only counted.
fn split(len: usize) -> (usize, usize) {
    (len.min(ROWS), len.saturating_sub(ROWS))
}

fn needs_input(waiting: &[Waiting]) -> bool {
    waiting.iter().any(|w| w.kind == NoticeKind::NeedsInput)
}

impl ArvineView {
    /// Nothing while no pane waits.
    pub(super) fn waiting_button(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let t = self.theme;
        let waiting = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.waiting()
        };
        // Anything else that opens takes the list's place.
        let taken = self.show_menu
            || self.show_palette
            || self.show_view_settings
            || self.wiring.close_ask.is_some()
            || !self.approvals.pending().is_empty();
        let count = peek_count(waiting.len());
        if taken || count.is_none() {
            self.waiting_list.take();
        }
        let count = count?;
        let color = if needs_input(&waiting) {
            t.warm_orange(0xff)
        } else {
            t.text_muted()
        };
        let panel = (self.waiting_list.borrow_mut().as_mut())
            .map(|open| self.waiting_panel(&mut open.order, &waiting, window, cx));
        let button = div()
            .id("tb-waiting")
            .min_w(px(26.))
            .h(px(26.))
            .px(Space::xs())
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .rounded(Radius::sm())
            .bg(if panel.is_some() {
                t.bg_card_active()
            } else {
                t.bg_menubar()
            })
            .cursor_pointer()
            .tooltip(tip(
                t,
                crate::shortcuts::tip("Waiting", Some(AppShortcut::NextUnread)),
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    let minute = cx.spawn(async move |view, cx| loop {
                        let wait = Duration::from_secs(60);
                        cx.background_executor().timer(wait).await;
                        if view.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                    });
                    this.waiting_list.replace(Some(Open {
                        order: Vec::new(),
                        _minute: minute,
                    }));
                    cx.notify();
                }),
            )
            .child(icons::icon(icons::DOT, 10., color))
            .child(div().text_size(px(11.)).text_color(color).child(count));
        Some(
            div()
                .flex_shrink_0()
                .child(button)
                .children(panel)
                .into_any_element(),
        )
    }

    /// The list, over a layer that takes the next press outside it and closes it.
    fn waiting_panel(
        &self,
        order: &mut Vec<(WorkspaceId, PaneId)>,
        waiting: &[Waiting],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = self.theme;
        let view = window.viewport_size();
        let now: Vec<_> = waiting.iter().map(|w| (w.tab, w.pane)).collect();
        keep_order(order, &now);
        let (shown, more) = split(order.len());
        let mut panel = div()
            .id("waiting-list")
            .w(px(320.))
            .max_h((view.height - px(48.)).max(px(0.)))
            .overflow_y_scroll()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .occlude()
            .p(Space::xs())
            .rounded(Radius::md())
            .bg(t.bg_dropdown())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .text_xs()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let rows = order.iter().take(shown).filter_map(|&(tab, pane)| {
            let w = waiting.iter().find(|w| (w.tab, w.pane) == (tab, pane))?;
            let ws = mgr.workspace(tab)?;
            Some((w, ws, ws.panes.get(&pane)?.agent.is_some()))
        });
        for (i, (w, ws, agent)) in rows.enumerate() {
            let (tab, pane) = (w.tab, w.pane);
            let icon = if agent { icons::AGENT } else { icons::TERMINAL };
            panel = panel.child(
                div()
                    .id(("waiting-row", i))
                    .flex_shrink_0()
                    .px(Space::sm())
                    .py(px(6.))
                    .rounded(Radius::sm())
                    .flex()
                    .items_center()
                    .gap(Space::sm())
                    .cursor_pointer()
                    .hover(|s| s.bg(t.bg_card_active()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.waiting_list.take();
                            let jump = PaletteAction::FocusPane(tab, pane);
                            this.execute_palette_action(jump, window, cx);
                            // Also when it already had the focus and was scrolled away.
                            this.reveal_again();
                        }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(icons::icon(icon, 14., t.icon())),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(96.))
                            .truncate()
                            .text_color(t.text_primary())
                            .child(line(&ws.name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_color(t.text_secondary())
                            .child(row_text(w.title.as_deref(), &w.text)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(t.text_muted())
                            .child(age(w.since.map(|at| at.elapsed()))),
                    ),
            );
        }
        if more > 0 {
            panel = panel.child(
                div()
                    .flex_shrink_0()
                    .px(Space::sm())
                    .py(px(4.))
                    .text_color(t.text_muted())
                    .child(format!("+{more} more")),
            );
        }
        let close =
            |this: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.waiting_list.take();
                cx.notify();
            };
        let outside = div()
            .w(view.width)
            .h(view.height)
            // Nothing below gets the press, the pointer or the wheel.
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(close))
            .on_mouse_down(MouseButton::Right, cx.listener(close));
        div()
            .relative()
            .child(deferred(
                anchored().position(point(px(0.), px(0.))).child(outside),
            ))
            // Under the button; moved left as far as the window needs.
            .child(deferred(anchored().snap_to_window().child(panel)))
    }

    /// Esc closes the list first; true when it did.
    pub(super) fn waiting_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = &ev.keystroke.key;
        if !key.eq_ignore_ascii_case("escape") || self.waiting_list.take().is_none() {
            return false;
        }
        // Held, the same Esc reaches nothing behind the list.
        self.wiring.edits.closer = Some(key.clone());
        self.leader_armed = None;
        cx.notify();
        true
    }
}

#[cfg(test)]
#[path = "selfcheck_waiting_button.rs"]
mod selfcheck;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_age_is_told_in_minutes_then_hours() {
        for (secs, want) in [
            (None, "now"),
            (Some(0), "now"),
            (Some(59), "now"),
            (Some(60), "1 min"),
            (Some(119), "1 min"),
            (Some(3599), "59 min"),
            (Some(3600), "1 h"),
            (Some(7199), "1 h"),
            (Some(7200), "2 h"),
            (Some(360_000), "100 h"),
        ] {
            assert_eq!(age(secs.map(Duration::from_secs)), want, "{secs:?}");
        }
    }

    #[test]
    fn a_text_from_a_program_stays_on_one_plain_line() {
        for (text, want) in [
            ("done", "done"),
            ("", ""),
            (" \n\t\r\n", ""),
            ("\n\n  first  \nsecond", "first"),
            ("a\rb", "a"),
            ("a\u{2028}b", "a"),
            ("a\u{2029}b", "a"),
            ("a\u{85}b", "a"),
            ("a\tb\u{0}c\u{1b}d\u{7f}e", "a b c d e"),
            ("\u{202e}live\u{2066}\u{2069}\u{200b}\u{feff}", "live"),
            ("\u{200b}\nnext", "next"),
            ("\u{1b}\nnext", "next"),
        ] {
            assert_eq!(line(text), want, "{text:?}");
        }
    }

    #[test]
    fn a_long_text_is_cut_on_a_character() {
        for c in ['a', 'é', '漢', '🦀'] {
            let whole = c.to_string().repeat(CUT);
            assert_eq!(line(&whole), whole);
            assert_eq!(line(&format!("{whole}{c}{c}")), format!("{whole}…"));
            assert_eq!(line(&c.to_string().repeat(100_000)), format!("{whole}…"));
        }
    }

    #[test]
    fn the_title_stands_in_for_an_empty_body() {
        for (title, body, want) in [
            (Some("Title"), "body", "body"),
            (Some("Title"), "", "Title"),
            (Some("Title"), " \n ", "Title"),
            (Some("Ti\ntle"), "", "Ti"),
            (None, "", ""),
        ] {
            assert_eq!(row_text(title, body), want, "{title:?} {body:?}");
        }
    }

    #[test]
    fn rows_keep_their_place_while_the_list_is_open() {
        let mut order = Vec::new();
        for (now, want) in [
            (vec![1, 2, 3], vec![1, 2, 3]),
            // Another order, as when one of them starts to need input.
            (vec![3, 1, 2], vec![1, 2, 3]),
            (vec![3, 1], vec![1, 3]),
            (vec![4, 3, 5, 1], vec![1, 3, 4, 5]),
            // One that left and came back is new.
            (vec![1, 4], vec![1, 4]),
            (vec![3, 1, 4], vec![1, 4, 3]),
            (vec![], vec![]),
        ] {
            keep_order(&mut order, &now);
            assert_eq!(order, want, "{now:?}");
        }
    }

    #[test]
    fn ten_rows_show_and_the_rest_are_counted() {
        for (len, rows, more) in [
            (0, 0, 0),
            (1, 1, 0),
            (10, 10, 0),
            (11, 10, 1),
            (250, 10, 240),
        ] {
            assert_eq!(split(len), (rows, more), "{len}");
        }
    }

    #[test]
    fn one_pane_that_needs_input_colours_the_button() {
        use NoticeKind::{Finished, NeedsInput};
        let pane = |kind| Waiting {
            tab: 1,
            pane: 1,
            kind,
            since: None,
            title: None,
            text: String::new(),
        };
        for (kinds, want) in [
            (vec![], false),
            (vec![Finished, Finished], false),
            (vec![NeedsInput], true),
            (vec![Finished, NeedsInput], true),
        ] {
            let list: Vec<Waiting> = kinds.iter().copied().map(pane).collect();
            assert_eq!(needs_input(&list), want, "{kinds:?}");
        }
    }
}
