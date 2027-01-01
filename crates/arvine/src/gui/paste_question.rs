//! Pasting several lines into a program that runs each line at once asks first.

use std::time::Instant;

use arvine_mux::workspace::{PaneId, WorkspaceId};
use gpui::{deferred, div, prelude::*, px, Context, KeyDownEvent, MouseButton, Window};

use super::approval::accepts_input;
use super::code_peek_diff::visible;
use super::edits_rail::pill_look;
use super::sheen::sheen;
use super::ArvineView;
use crate::paste::paste_bytes;
use crate::theme::{Radius, Space};

/// Lines shown in the question; the rest are only counted.
const LISTED: usize = 5;
/// Characters of a line that are laid out; the row is cut to the card anyway.
const COLUMNS: usize = 200;

/// The open question. The clipboard text stays in memory and goes with the answer.
pub(super) struct Ask {
    text: String,
    /// What is drawn of the text, made once: the text may be huge and every frame draws.
    title: String,
    rows: Vec<String>,
    workspace: WorkspaceId,
    /// The panes the paste was meant for when it was asked.
    targets: Vec<PaneId>,
    /// When the question was first drawn; None while it is not on screen.
    shown_at: Option<Instant>,
}

impl Ask {
    fn new(text: &str, workspace: WorkspaceId, targets: Vec<PaneId>) -> Self {
        let lines = lines(text);
        Ask {
            text: text.to_string(),
            title: title(lines.len()),
            rows: preview(&lines),
            workspace,
            targets,
            shown_at: None,
        }
    }

    /// A newer paste takes the place of the text and has to be seen before an answer counts.
    fn replace(&mut self, text: &str) {
        *self = Ask::new(text, self.workspace, std::mem::take(&mut self.targets));
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
    Cancel,
    Paste,
}

/// `modes`: whether each pane that would get the text has bracketed paste on.
fn needs_asking(text: &str, mut modes: impl Iterator<Item = bool>) -> bool {
    text.contains(['\n', '\r']) && modes.any(|bracketed| !bracketed)
}

/// The lines as they would run; a break at the end starts no further line.
fn lines(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.lines().map(str::to_string).collect()
}

fn title(count: usize) -> String {
    match count {
        1 => "Paste 1 line?".to_string(),
        _ => format!("Paste {count} lines?"),
    }
}

/// Clipboard text is untrusted: hidden characters are drawn as marks.
fn preview(lines: &[String]) -> Vec<String> {
    let row = |line: &String| {
        let mut rest = line.chars();
        let start: String = rest.by_ref().take(COLUMNS).collect();
        match visible(&start) {
            // An empty row would have no height.
            row if row.is_empty() => " ".to_string(),
            // Narrow characters may not fill the row, which would then end with no mark.
            row if rest.next().is_some() => row + "\u{2026}",
            row => row,
        }
    };
    let mut rows: Vec<String> = lines.iter().take(LISTED).map(row).collect();
    match lines.len().saturating_sub(LISTED) {
        0 => {}
        1 => rows.push("and 1 more line".to_string()),
        more => rows.push(format!("and {more} more lines")),
    }
    rows
}

/// The keys of the question before closing: Enter cancels, a held key never answers.
/// Cmd counts as Ctrl.
fn answer_for_key(
    key: &str,
    ctrl: bool,
    alt: bool,
    platform: bool,
    shift: bool,
    held: bool,
) -> Option<Answer> {
    if held || alt || shift {
        return None;
    }
    match (key.to_ascii_lowercase().as_str(), ctrl || platform) {
        ("escape" | "enter", false) => Some(Answer::Cancel),
        ("enter", true) => Some(Answer::Paste),
        _ => None,
    }
}

impl ArvineView {
    /// True when the text must not go out now: the question holds it, or the question before
    /// closing is open and it is dropped.
    pub(super) fn ask_before_paste(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if let Some(ask) = self.paste_ask.as_mut() {
            ask.replace(text);
            cx.notify();
            return true;
        }
        let Some((workspace, targets)) = self.input_targets() else {
            return false;
        };
        let asks = {
            let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
            let sessions = targets.iter().filter_map(|id| ptys.get(id));
            needs_asking(text, sessions.map(|s| s.bracketed_paste()))
        };
        if asks && self.wiring.close_ask.is_none() {
            self.paste_ask = Some(Ask::new(text, workspace, targets));
            cx.notify();
        }
        asks
    }

    fn answer_paste(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self.paste_ask.as_ref().and_then(|a| a.shown_at);
        if !seen.is_some_and(|at| accepts_input(at.elapsed())) {
            return;
        }
        let Some(ask) = self.paste_ask.take() else {
            return;
        };
        if answer == Answer::Paste && !self.wiring.tab.shown() {
            self.write_panes_each(ask.workspace, &ask.targets, |s| {
                paste_bytes(&ask.text, s.bracketed_paste())
            });
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// While the question is open every key is consumed; true when it was open.
    pub(super) fn paste_question_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.paste_ask.is_none() {
            return false;
        }
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        if let Some(answer) =
            answer_for_key(&ks.key, m.control, m.alt, m.platform, m.shift, ev.is_held)
        {
            self.answer_paste(answer, window, cx);
            // Held, the key that closed the question must not reach the pane behind.
            if self.paste_ask.is_none() {
                self.wiring.edits.closer = Some(ks.key.clone());
            }
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
        true
    }

    /// Not drawn under the question before closing or a pending agent launch.
    pub(super) fn render_paste_question(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let t = self.theme;
        let ask = self.paste_ask.as_mut()?;
        if self.wiring.close_ask.is_some() || !self.approvals.pending().is_empty() {
            ask.shown_at = None;
            return None;
        }
        ask.shown_at.get_or_insert_with(Instant::now);
        let title = ask.title.clone();
        let rows = ask
            .rows
            .clone()
            .into_iter()
            .map(|line| div().truncate().text_color(t.text_muted()).child(line));
        let button =
            |id: &'static str, label: &'static str, answer: Answer, cx: &mut Context<Self>| {
                pill_look(t, id, label, answer == Answer::Cancel).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| this.answer_paste(answer, window, cx)),
                )
            };
        let paste_label = if cfg!(target_os = "macos") {
            "Paste (Cmd+Enter)"
        } else {
            "Paste (Ctrl+Enter)"
        };
        let card = div()
            .w(px(520.))
            .max_w_full()
            .bg(t.bg_floating())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .rounded(Radius::lg())
            .p(Space::md())
            .flex()
            .flex_col()
            .gap(Space::sm())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(sheen(Radius::lg() - px(1.), t.light))
            .child(div().text_color(t.text_primary()).child(title))
            .child(
                div()
                    .text_sm()
                    .text_color(t.text_primary())
                    .child("This terminal runs each line at once."),
            )
            .child(div().text_sm().flex().flex_col().children(rows))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(Space::sm())
                    .child(button("paste-cancel", "Cancel", Answer::Cancel, cx))
                    .child(button("paste-anyway", paste_label, Answer::Paste, cx)),
            );
        let scrim = div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .bg(t.scrim(0xaa))
            .flex()
            .justify_center()
            .items_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.answer_paste(Answer::Cancel, window, cx)),
            )
            .child(card);
        // Above the deferred menus.
        Some(deferred(scrim).with_priority(1).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_for_a_line_break_that_would_run() {
        let modes: [(&[bool], bool); 6] = [
            (&[false], true),
            (&[true], false),
            (&[true, false], true),
            (&[false, true], true),
            (&[true, true], false),
            (&[], false),
        ];
        let texts = [
            ("a\nb", true),
            ("a\r\nb", true),
            ("a\rb", true),
            ("a\n", true),
            ("a\r\n", true),
            ("\n", true),
            ("a b\t\u{2028}c", false),
            ("", false),
        ];
        for (modes, plain_pane) in modes {
            for (text, broken) in texts {
                let got = needs_asking(text, modes.iter().copied());
                assert_eq!(got, plain_pane && broken, "{text:?} {modes:?}");
            }
        }
    }

    #[test]
    fn counts_the_lines_that_would_run() {
        for (text, want) in [
            ("a", 1),
            ("a\n", 1),
            ("a\r\n", 1),
            ("\n", 1),
            ("a\nb", 2),
            ("a\r\nb\r\n", 2),
            ("a\rb", 2),
            ("a\n\n", 2),
            ("a\n\rb", 3),
            ("a\r\r\nb", 3),
            ("", 0),
        ] {
            assert_eq!(lines(text).len(), want, "{text:?}");
            // The same count from the bytes a plain pane gets: its Enters and an open last line.
            let sent = paste_bytes(text, false);
            let enters = sent.iter().filter(|&&b| b == b'\r').count();
            let open = !sent.is_empty() && sent.last() != Some(&b'\r');
            assert_eq!(enters + usize::from(open), want, "{text:?}");
        }
    }

    #[test]
    fn the_title_counts_the_lines() {
        for (count, want) in [(1, "Paste 1 line?"), (2, "Paste 2 lines?")] {
            assert_eq!(title(count), want);
        }
        assert_eq!(title(400), "Paste 400 lines?");
    }

    #[test]
    fn at_most_five_lines_are_shown() {
        let text = |n: usize| (1..=n).map(|i| format!("cmd {i}")).collect::<Vec<_>>();
        for n in [1, 2, LISTED] {
            assert_eq!(preview(&text(n)), text(n));
        }
        for (n, more) in [(6, "and 1 more line"), (40, "and 35 more lines")] {
            let rows = preview(&text(n));
            assert_eq!(rows[..LISTED], text(LISTED));
            assert_eq!(rows[LISTED..], [more]);
        }
    }

    #[test]
    fn the_preview_hides_nothing_and_stays_short() {
        for hostile in [
            '\t', '\u{0}', '\u{1b}', '\u{8}', '\u{202e}', '\u{200b}', '\u{2028}',
        ] {
            let row = &preview(&[format!("a{hostile}b")])[0];
            assert!(!row.contains(hostile), "{hostile:?}: {row}");
        }
        assert_eq!(preview(&[String::new()]), [" "]);
        for c in ['x', '\u{e9}', '\u{1f980}'] {
            let row = &preview(&[c.to_string().repeat(1_000_000)])[0];
            assert_eq!(row.chars().count(), COLUMNS + 1, "{c}");
        }
    }

    #[test]
    fn keys_answer_only_as_shown() {
        use Answer::{Cancel, Paste};
        // key, ctrl, alt, platform, shift, held
        for (key, ctrl, alt, platform, shift, held, want) in [
            ("escape", false, false, false, false, false, Some(Cancel)),
            ("Enter", false, false, false, false, false, Some(Cancel)),
            ("enter", true, false, false, false, false, Some(Paste)),
            ("enter", false, false, true, false, false, Some(Paste)),
            ("escape", true, false, false, false, false, None),
            ("enter", true, true, false, false, false, None),
            ("enter", false, true, false, false, false, None),
            ("enter", true, false, false, true, false, None),
            ("enter", false, false, false, true, false, None),
            ("enter", true, false, false, false, true, None),
            ("enter", false, false, false, false, true, None),
            ("escape", false, false, false, false, true, None),
            ("space", false, false, false, false, false, None),
            ("v", true, false, false, false, false, None),
            ("y", false, false, false, false, false, None),
        ] {
            let got = answer_for_key(key, ctrl, alt, platform, shift, held);
            assert_eq!(got, want, "{key} {ctrl} {alt} {platform} {shift} {held}");
        }
    }

    /// Every text of up to five pieces, so all neighbour pairs of breaks occur.
    fn texts() -> Vec<String> {
        let pieces = ["a", " ", "\t", "\r", "\n", "\u{e9}", "\u{2028}", "\u{1b}"];
        let mut all = vec![String::new()];
        let mut from = 0;
        for _ in 0..5 {
            let to = all.len();
            for i in from..to {
                for piece in pieces {
                    all.push(format!("{}{piece}", all[i]));
                }
            }
            from = to;
        }
        all
    }

    /// The rule comes from the bytes a plain pane gets: each `\r` in them runs a line.
    #[test]
    fn every_text_is_judged_and_counted_as_a_plain_pane_gets_it() {
        let texts = texts();
        assert_eq!(texts.len(), 37449);
        for text in &texts {
            let sent = paste_bytes(text, false);
            let enters = sent.iter().filter(|&&b| b == b'\r').count();
            let open = !sent.is_empty() && sent.last() != Some(&b'\r');
            assert_eq!(
                needs_asking(text, [false].into_iter()),
                enters > 0,
                "{text:?}"
            );
            assert!(!needs_asking(text, [true].into_iter()), "{text:?}");
            let lines = lines(text);
            assert_eq!(lines.len(), enters + usize::from(open), "{text:?}");
            for row in preview(&lines) {
                let hidden = ['\t', '\r', '\n', '\u{1b}', '\u{2028}'];
                assert!(!row.contains(hidden), "{text:?}: {row:?}");
            }
        }
    }

    /// A narrow or unseen character must not push the rest of a line out of view unmarked.
    #[test]
    fn a_line_cut_short_says_so() {
        for filler in ['x', ' ', '\u{200a}', '\u{301}'] {
            let head = filler.to_string().repeat(COLUMNS);
            let whole = &preview(std::slice::from_ref(&head))[0];
            assert!(!whole.ends_with('\u{2026}'), "{filler:?}");
            let cut = &preview(&[format!("{head}; rm -rf .")])[0];
            assert!(cut.ends_with('\u{2026}'), "{filler:?}: {cut:?}");
        }
    }

    #[test]
    fn a_second_paste_replaces_the_text_and_waits_to_be_seen() {
        let mut ask = Ask::new("a\nb", 3, vec![1, 2]);
        ask.shown_at = Some(Instant::now());
        ask.replace("c\nd\ne");
        assert_eq!(ask.text, "c\nd\ne");
        assert_eq!(ask.title, "Paste 3 lines?");
        assert_eq!(ask.rows, ["c", "d", "e"]);
        assert_eq!(
            (ask.workspace, ask.targets, ask.shown_at),
            (3, vec![1, 2], None)
        );
    }
}
