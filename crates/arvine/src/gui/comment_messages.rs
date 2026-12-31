//! Comment messages above the diff: the ones that could not be pasted, and the last pasted one.
//! Names and reasons are untrusted and only ever drawn as text.

use arvine_mux::workspace::PaneId;
use gpui::{div, prelude::*, ClipboardItem, Context, Div, MouseButton, Stateful};

use super::code_peek_diff::visible;
use super::ArvineView;
use crate::edit_review::Message;
use crate::theme::{Radius, Space, Theme};

/// Most unsent messages listed; the rest are counted and move up as these are dismissed.
const SHOWN: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Unsent {
    name: String,
    text: String,
    reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sent {
    name: String,
    text: String,
    pane: PaneId,
}

/// The line a message is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    Unsent(usize),
    Sent,
}

/// Comment messages still on screen. An unsent one leaves only by its Dismiss; the sent one also
/// leaves once Enter reaches its pane, and turns unsent if the program there ends first.
#[derive(Debug, Default)]
pub(super) struct Messages {
    /// Oldest first.
    unsent: Vec<Unsent>,
    sent: Option<Sent>,
}

impl Messages {
    /// Pastes each message into the pane that wrote its file, and keeps what became of it.
    pub(super) fn deliver(
        &mut self,
        new: Vec<Message>,
        mut paste: impl FnMut(PaneId, &str) -> Result<(), String>,
    ) {
        for Message { name, text, to } in new {
            let pasted = match to {
                Ok(context) => paste(context.pane, &text).map(|()| context.pane),
                Err(why) => Err(why.to_string()),
            };
            match pasted {
                Ok(pane) => self.sent = Some(Sent { name, text, pane }),
                Err(reason) => self.unsent.push(Unsent { name, text, reason }),
            }
        }
    }

    fn dismiss_unsent(&mut self, index: usize) {
        if index < self.unsent.len() {
            self.unsent.remove(index);
        }
    }

    fn dismiss_sent(&mut self) {
        self.sent = None;
    }

    /// Writes `bytes` to `pane`. One Enter that got there submits the comments pasted into it.
    pub(super) fn write(
        &mut self,
        pane: PaneId,
        bytes: &[u8],
        write: impl FnOnce(&[u8]) -> Result<(), String>,
    ) {
        let entered = write(bytes).is_ok() && bytes == b"\r";
        if entered && self.sent.as_ref().is_some_and(|m| m.pane == pane) {
            self.dismiss_sent();
        }
    }

    /// Makes the sent message unsent if the program in its pane has ended; true if it did.
    pub(super) fn program_ended(&mut self, ended: impl FnOnce(PaneId) -> bool) -> bool {
        let Some(Sent { name, text, pane }) = self.sent.take_if(|m| ended(m.pane)) else {
            return false;
        };
        let reason = format!("the program in pane {pane} ended");
        self.unsent.push(Unsent { name, text, reason });
        true
    }

    /// Each line with a message: what it says and the text its Copy takes.
    fn lines(&self) -> Vec<(Which, String, &str)> {
        let unsent = self.unsent.iter().take(SHOWN).enumerate().map(|(i, m)| {
            let (name, reason) = (visible(&m.name), visible(&m.reason));
            let says = format!("Comments on {name} were not sent: {reason}");
            (Which::Unsent(i), says, m.text.as_str())
        });
        let sent = self.sent.iter().map(|m| {
            let (name, pane) = (visible(&m.name), m.pane);
            let says =
                format!("Comments on {name} are in pane {pane}. Press Enter there to send them.");
            (Which::Sent, says, m.text.as_str())
        });
        unsent.chain(sent).collect()
    }

    /// How many unsent messages have no line of their own.
    fn more(&self) -> usize {
        self.unsent.len().saturating_sub(SHOWN)
    }
}

/// The messages as lines above the diff, or nothing.
pub(super) fn render(messages: &Messages, t: Theme, cx: &mut Context<ArvineView>) -> Option<Div> {
    let mut rows = Vec::new();
    let mut more = messages.more();
    for (which, says, text) in messages.lines() {
        // The count belongs under the unsent lines, above the sent one.
        if which == Which::Sent && more > 0 {
            rows.push(line(t).child(format!("and {more} more")));
            more = 0;
        }
        let (copy_id, dismiss_id) = match which {
            Which::Unsent(i) => (("unsent-copy", i), ("unsent-dismiss", i)),
            Which::Sent => (("sent-copy", 0), ("sent-dismiss", 0)),
        };
        let text = text.to_string();
        let copy = pill(t, copy_id, "Copy", cx, move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        });
        let dismiss = pill(t, dismiss_id, "Dismiss", cx, move |view, cx| {
            let messages = &mut view.wiring.edits.messages;
            match which {
                Which::Unsent(i) => messages.dismiss_unsent(i),
                Which::Sent => messages.dismiss_sent(),
            }
            cx.notify();
        });
        let says = div().flex_1().min_w_0().child(says);
        rows.push(line(t).child(says).child(copy).child(dismiss));
    }
    if more > 0 {
        rows.push(line(t).child(format!("and {more} more")));
    }
    (!rows.is_empty()).then(|| div().flex_shrink_0().flex().flex_col().children(rows))
}

/// One line, spaced like the tool line.
fn line(t: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(Space::sm())
        .px(Space::md())
        .py(Space::sm())
        .border_b_1()
        .border_color(t.border())
}

/// A small button. The second click of a double click does nothing: a dismissed line's neighbour
/// moves under the pointer.
fn pill(
    t: Theme,
    id: (&'static str, usize),
    label: &'static str,
    cx: &mut Context<ArvineView>,
    press: impl Fn(&mut ArvineView, &mut Context<ArvineView>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .px(Space::md())
        .rounded(Radius::pill())
        .border_1()
        .border_color(t.border())
        .bg(t.bg_card())
        .cursor_pointer()
        .hover(move |s| s.bg(t.bg_card_active()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count <= 1 {
                    press(view, cx);
                }
            }),
        )
        .child(label)
}

#[cfg(test)]
mod tests {
    use arvine_mux::edits::EditContext;

    use super::*;

    type To = Result<PaneId, &'static str>;

    fn message(name: &str, to: To) -> Message {
        Message {
            name: name.into(),
            text: format!("text of {name}\n- line 1: \u{1b}é"),
            to: to.map(|pane| EditContext {
                agent: "agent".into(),
                workspace: 1,
                pane,
            }),
        }
    }

    /// Delivers to panes of which the ones in `dead` refuse, and returns what was pasted.
    fn deliver(
        messages: &mut Messages,
        to: &[(&str, To)],
        dead: &[PaneId],
    ) -> Vec<(PaneId, String)> {
        let mut pasted = Vec::new();
        let new = to.iter().map(|&(name, to)| message(name, to)).collect();
        messages.deliver(new, |pane, text| {
            pasted.push((pane, text.to_string()));
            if dead.contains(&pane) {
                Err(format!("pane {pane} has ended"))
            } else {
                Ok(())
            }
        });
        pasted
    }

    fn unsent(messages: &Messages) -> Vec<(&str, &str)> {
        let all = messages.unsent.iter();
        all.map(|m| (m.name.as_str(), m.reason.as_str())).collect()
    }

    fn sent(messages: &Messages) -> Option<(&str, PaneId)> {
        messages.sent.as_ref().map(|m| (m.name.as_str(), m.pane))
    }

    #[test]
    fn each_target_ends_up_sent_or_unsent_with_its_reason() {
        type Case<'a> = (
            &'a [(&'a str, To)],
            &'a [PaneId],
            &'a [(&'a str, &'a str)],
            Option<(&'a str, PaneId)>,
        );
        let cases: [Case; 6] = [
            (&[], &[], &[], None),
            (&[("a", Ok(2))], &[], &[], Some(("a", 2))),
            (&[("a", Ok(2))], &[2], &[("a", "pane 2 has ended")], None),
            (&[("a", Err("gone"))], &[], &[("a", "gone")], None),
            (&[("a", Ok(2)), ("b", Ok(3))], &[], &[], Some(("b", 3))),
            (
                &[("a", Err("gone")), ("b", Ok(2)), ("c", Ok(3)), ("d", Ok(4))],
                &[3],
                &[("a", "gone"), ("c", "pane 3 has ended")],
                Some(("d", 4)),
            ),
        ];
        for (to, dead, want_unsent, want_sent) in cases {
            let mut messages = Messages::default();
            let pasted = deliver(&mut messages, to, dead);
            let want_pasted: Vec<_> = to
                .iter()
                .filter_map(|&(name, to)| Some((to.ok()?, message(name, to).text)))
                .collect();
            assert_eq!(pasted, want_pasted, "{to:?}");
            assert_eq!(unsent(&messages), want_unsent, "{to:?}");
            assert_eq!(sent(&messages), want_sent, "{to:?}");
            for (_, _, text) in messages.lines() {
                assert!(text.starts_with("text of ") && text.ends_with("\u{1b}é"));
            }
        }
    }

    #[test]
    fn unsent_messages_stay_until_dismissed() {
        let mut messages = Messages::default();
        deliver(&mut messages, &[("a", Err("x")), ("b", Err("y"))], &[]);
        deliver(&mut messages, &[("c", Ok(1)), ("d", Err("z"))], &[]);
        deliver(&mut messages, &[("e", Ok(2))], &[]);
        assert_eq!(unsent(&messages), [("a", "x"), ("b", "y"), ("d", "z")]);
        assert_eq!(sent(&messages), Some(("e", 2)));

        messages.dismiss_unsent(1);
        assert_eq!(unsent(&messages), [("a", "x"), ("d", "z")]);
        messages.dismiss_unsent(2);
        assert_eq!(unsent(&messages), [("a", "x"), ("d", "z")]);
        assert_eq!(sent(&messages), Some(("e", 2)));
        messages.dismiss_sent();
        assert_eq!(sent(&messages), None);
        assert_eq!(unsent(&messages), [("a", "x"), ("d", "z")]);
    }

    /// Writes each entry to its pane, then returns what reached the panes.
    fn write(messages: &mut Messages, to: &[(PaneId, &[u8])]) -> Vec<(PaneId, Vec<u8>)> {
        let mut written = Vec::new();
        for &(pane, bytes) in to {
            messages.write(pane, bytes, |b| {
                written.push((pane, b.to_vec()));
                Ok(())
            });
        }
        written
    }

    #[test]
    fn only_one_enter_in_the_sent_pane_drops_the_sent_message() {
        let pasted = |text| crate::paste::paste_bytes(text, true);
        let kept: [&[u8]; 9] = [
            b"",
            b"a",
            b"\n",
            b"\r\n",
            b"\r\r",
            b"a\r",
            b"a\rb",
            b"\x1b[13;2u",
            b"\x1b\r",
        ];
        let mut cases: Vec<(PaneId, Vec<u8>, bool)> =
            kept.iter().map(|b| (2, b.to_vec(), true)).collect();
        cases.extend([
            (2, vec![0], true),
            (2, b"\r".to_vec(), false),
            (3, b"\r".to_vec(), true),
        ]);
        cases.extend(["\r", "\n", "a\nb"].map(|text| (2, pasted(text), true)));
        // Without bracketed paste a lone line break reaches the pane as an Enter.
        cases.push((2, crate::paste::paste_bytes("\n", false), false));
        for (pane, bytes, keeps) in cases {
            let mut messages = Messages::default();
            deliver(&mut messages, &[("u", Err("x")), ("s", Ok(2))], &[]);
            let written = write(&mut messages, &[(pane, &bytes)]);
            assert_eq!(written, [(pane, bytes.clone())]);
            assert_eq!(
                sent(&messages),
                keeps.then_some(("s", 2)),
                "{pane} {bytes:?}"
            );
            assert_eq!(unsent(&messages), [("u", "x")], "{pane} {bytes:?}");
        }
    }

    #[test]
    fn of_all_short_pastes_only_a_lone_unbracketed_line_break_drops_it() {
        let parts = ["", "a", " ", "é", "\r", "\n", "\t", "\u{1b}", "\u{1b}[201~"];
        let mut run = 0;
        for text in parts
            .iter()
            .flat_map(|a| parts.iter().map(move |b| format!("{a}{b}")))
        {
            for bracketed in [false, true] {
                let mut messages = Messages::default();
                deliver(&mut messages, &[("s", Ok(2))], &[]);
                let bytes = crate::paste::paste_bytes(&text, bracketed);
                write(&mut messages, &[(2, &bytes)]);
                let enter = !bracketed && ["\r", "\n", "\r\n"].contains(&text.as_str());
                assert_eq!(sent(&messages).is_none(), enter, "{text:?} {bracketed}");
                run += 1;
            }
        }
        assert_eq!(run, 162);
    }

    #[test]
    fn every_pane_of_synced_input_counts() {
        let cases: [(&[PaneId], bool); 5] = [
            (&[2, 3, 4], false),
            (&[1, 2, 3], false),
            (&[0, 1, 2], false),
            (&[1, 3, 4], true),
            (&[], true),
        ];
        for (panes, keeps) in cases {
            let mut messages = Messages::default();
            deliver(&mut messages, &[("s", Ok(2))], &[]);
            let to: Vec<(PaneId, &[u8])> = panes.iter().map(|&p| (p, &b"\r"[..])).collect();
            assert_eq!(write(&mut messages, &to).len(), panes.len());
            assert_eq!(sent(&messages), keeps.then_some(("s", 2)), "{panes:?}");
        }
    }

    #[test]
    fn a_failed_write_and_an_older_pane_keep_the_sent_message() {
        let mut messages = Messages::default();
        write(&mut messages, &[(1, b"\r")]);
        assert_eq!(sent(&messages), None);
        deliver(&mut messages, &[("a", Ok(1)), ("b", Ok(2))], &[]);
        messages.write(2, b"\r", |_| Err("gone".to_string()));
        write(&mut messages, &[(1, b"\r")]);
        assert_eq!(sent(&messages), Some(("b", 2)));
    }

    /// The line of an unsent message of `name` that got the reason "x" or lost its program.
    fn said(name: &str, why: &str) -> String {
        format!("Comments on {name} were not sent: {why}")
    }

    #[test]
    fn a_sent_message_whose_program_ended_becomes_the_last_unsent_one() {
        let sent_says = "Comments on s are in pane 2. Press Enter there to send them.";
        let text = |name| message(name, Ok(2)).text;
        for before in [0, 1, 3] {
            for (has_sent, ended) in [(true, true), (true, false), (false, true), (false, false)] {
                let case = format!("{before} {has_sent} {ended}");
                let mut messages = Messages::default();
                deliver(&mut messages, &vec![("u", Err("x")); before], &[]);
                if has_sent {
                    deliver(&mut messages, &[("s", Ok(2))], &[]);
                }
                let moves = has_sent && ended;
                let mut asked = Vec::new();
                let mut ask = |m: &mut Messages| {
                    m.program_ended(|pane| {
                        asked.push(pane);
                        ended
                    })
                };
                assert_eq!(ask(&mut messages), moves, "{case}");
                // A moved message does not move again.
                assert!(!ask(&mut messages), "{case}");
                let want_asked = match (has_sent, ended) {
                    (false, _) => vec![],
                    (true, true) => vec![2],
                    (true, false) => vec![2, 2],
                };
                assert_eq!(asked, want_asked, "{case}");

                let mut want: Vec<(Which, String, String)> = (0..before)
                    .map(|i| (Which::Unsent(i), said("u", "x"), text("u")))
                    .collect();
                if moves {
                    let says = said("s", "the program in pane 2 ended");
                    want.push((Which::Unsent(before), says, text("s")));
                }
                let listed = want.len().min(3);
                let more = want.len() - listed;
                want.truncate(listed);
                if has_sent && !ended {
                    want.push((Which::Sent, sent_says.to_string(), text("s")));
                }
                let lines = |m: &Messages| -> Vec<(Which, String, String)> {
                    let all = m.lines().into_iter();
                    all.map(|(w, says, text)| (w, says, text.to_string()))
                        .collect()
                };
                assert_eq!(lines(&messages), want, "{case}");
                assert_eq!(messages.more(), more, "{case}");

                // Enter in the same pane id, where a new shell may run by now.
                write(&mut messages, &[(2, b"\r")]);
                if has_sent && !ended {
                    want.pop();
                }
                assert_eq!(lines(&messages), want, "after Enter, {case}");
                assert_eq!(messages.more(), more, "after Enter, {case}");
                if moves {
                    let last = messages.unsent.last().map(|m| m.text.clone());
                    assert_eq!(last, Some(text("s")), "{case}");
                }
            }
        }
    }

    #[test]
    fn a_moved_message_leaves_later_ones_to_the_same_pane_alone() {
        let ended = "the program in pane 2 ended";
        for before in [0, 2] {
            for second_ends in [false, true] {
                let case = format!("{before} {second_ends}");
                let mut messages = Messages::default();
                deliver(&mut messages, &vec![("u", Err("x")); before], &[]);
                deliver(&mut messages, &[("s", Ok(2))], &[]);
                assert!(messages.program_ended(|_| true), "{case}");
                // A new shell in pane 2 gets the next message.
                deliver(&mut messages, &[("t", Ok(2))], &[]);
                assert_eq!(sent(&messages), Some(("t", 2)), "{case}");
                let mut want = vec![("u", "x"); before];
                want.push(("s", ended));
                if second_ends {
                    assert!(messages.program_ended(|_| true), "{case}");
                    want.push(("t", ended));
                } else {
                    write(&mut messages, &[(2, b"\r")]);
                }
                assert_eq!(sent(&messages), None, "{case}");
                assert_eq!(unsent(&messages), want, "{case}");

                messages.dismiss_unsent(before);
                want.remove(before);
                assert_eq!(unsent(&messages), want, "after Dismiss, {case}");
            }
        }
    }

    #[test]
    fn a_move_keeps_any_name_and_text_and_names_its_own_pane() {
        let long = "é\n".repeat(10_000);
        let names = ["", "s", "é ü", "a\nb\u{202e}", long.as_str()];
        let texts = [
            "",
            "\r",
            "a\r\nb\r\n",
            "\u{1b}[201~\0",
            " é ",
            long.as_str(),
        ];
        let mut run = 0;
        for pane in [0, 1, 2, 7, PaneId::MAX] {
            for name in names {
                for text in texts {
                    let case = format!("{pane} {} {}", name.len(), text.len());
                    let mut new = message(name, Ok(pane));
                    new.text = text.to_string();
                    let mut messages = Messages::default();
                    messages.deliver(vec![new], |_, _| Ok(()));
                    let mut asked = Vec::new();
                    let moved = messages.program_ended(|p| {
                        asked.push(p);
                        true
                    });
                    assert!(moved, "{case}");
                    assert_eq!(asked, [pane], "{case}");
                    assert_eq!(sent(&messages), None, "{case}");
                    let reason = format!("the program in pane {pane} ended");
                    assert_eq!(unsent(&messages), [(name, reason.as_str())], "{case}");
                    let copies: Vec<_> = messages.lines().into_iter().map(|l| l.2).collect();
                    assert_eq!(copies, [text], "{case}");
                    run += 1;
                }
            }
        }
        assert_eq!(run, 150);
    }

    #[test]
    fn three_unsent_are_listed_and_the_rest_counted() {
        for count in [0, 1, 3, 4, 9] {
            let mut messages = Messages::default();
            deliver(&mut messages, &vec![("a", Err("x")); count], &[]);
            assert_eq!(messages.lines().len(), count.min(3), "{count}");
            assert_eq!(messages.more(), count.saturating_sub(3), "{count}");
            deliver(&mut messages, &[("s", Ok(1))], &[]);
            assert_eq!(messages.lines().len(), count.min(3) + 1, "{count}");
        }
    }

    #[test]
    fn lines_mark_text_that_hides_or_reorders() {
        let mut messages = Messages::default();
        let to = [("a\u{202e}\nb", Err("no\u{200b}pe")), ("s\u{202e}", Ok(7))];
        deliver(&mut messages, &to, &[]);
        let says: Vec<_> = messages.lines().into_iter().map(|l| l.1).collect();
        assert_eq!(
            says,
            [
                "Comments on a⟨U+202E⟩⟨U+000A⟩b were not sent: no⟨U+200B⟩pe",
                "Comments on s⟨U+202E⟩ are in pane 7. Press Enter there to send them.",
            ]
        );
    }
}
