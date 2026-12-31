//! Closing the window or quitting asks first when a pane still runs a command.

use std::time::Instant;

use arvine_mux::workspace::{PaneId, WorkspaceId};
use arvine_pty::busy::Running;
use gpui::{
    canvas, deferred, div, point, prelude::*, px, App, Context, KeyDownEvent, MouseButton,
    MouseMoveEvent, PlatformInput, Window,
};

use super::approval::accepts_input;
use super::code_peek_diff::visible;
use super::edits_rail::pill_look;
use super::sheen::sheen;
use super::ArvineView;
use crate::theme::{Radius, Space};

/// Running panes named in the dialog; the rest are only counted.
const LISTED: usize = 5;

/// What was asked to close.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Close {
    Window,
    Quit,
}

/// The open question.
#[derive(Debug)]
pub(super) struct Ask {
    how: Close,
    /// One line per pane that ran a command when closing was asked.
    panes: Vec<String>,
    /// When the dialog was first drawn; None while it is not on screen.
    shown_at: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer {
    Keep,
    Close,
}

/// The question to show for a request to close; None: close now. An open question stays as it is,
/// except that quitting also covers a pending window close.
fn asked(open: Option<Ask>, how: Close, running: impl FnOnce() -> Vec<String>) -> Option<Ask> {
    if let Some(mut ask) = open {
        if how == Close::Quit {
            ask.how = how;
        }
        return Some(ask);
    }
    let panes = running();
    (!panes.is_empty()).then_some(Ask {
        how,
        panes,
        shown_at: None,
    })
}

/// Enter keeps everything, because a stray Enter must not end work. A held key never answers.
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
        ("escape" | "enter", false) => Some(Answer::Keep),
        ("enter", true) => Some(Answer::Close),
        _ => None,
    }
}

fn body_text(running: usize) -> String {
    if running == 1 {
        "1 pane is still running a command. Closing ends it.".to_string()
    } else {
        format!("{running} panes are still running commands. Closing ends them.")
    }
}

/// Workspace name and pane title are untrusted text.
fn pane_line(workspace: &str, title: &str) -> String {
    visible(&format!("{workspace} · {title}"))
}

fn listed(panes: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = panes.iter().take(LISTED).cloned().collect();
    if panes.len() > LISTED {
        lines.push(format!("and {} more", panes.len() - LISTED));
    }
    lines
}

/// True on the frame that first puts a question on screen, and notes when that was. A question
/// taken off screen (`shown_at` back to None) is first again when it returns.
pub(super) fn first_frame(shown_at: &mut Option<Instant>) -> bool {
    let first = shown_at.is_none();
    shown_at.get_or_insert_with(Instant::now);
    first
}

/// For the first frame of an overlay: takes every tooltip off the screen. GPUI keeps a shown one
/// while the pointer is inside its element, also under a scrim, so GPUI is told once that the
/// pointer is outside the window. The next real mouse move puts it right.
/// shortcut: a real mouse move before the redraw keeps the tooltip; clear it in GPUI if that shows.
pub(super) fn drop_tooltips() -> impl IntoElement {
    let leave = |window: &mut Window, cx: &mut App| {
        let outside = MouseMoveEvent {
            position: point(px(-1.), px(-1.)),
            pressed_button: None,
            modifiers: window.modifiers(),
        };
        window.dispatch_event(PlatformInput::MouseMove(outside), cx);
        window.refresh();
    };
    // Deferred: the event needs the finished frame.
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| window.defer(cx, leave),
    )
    .absolute()
}

/// The platform's close button, Alt+F4 and the taskbar ask through this hook.
pub(super) fn ask_before_close(window: &mut Window, cx: &mut Context<ArvineView>) {
    let view = cx.weak_entity();
    window.on_window_should_close(cx, move |window, cx| {
        view.update(cx, |this, cx| this.may_close(Close::Window, window, cx))
            .unwrap_or(true)
    });
}

/// Closes for good: neither call asks the hook again.
fn close_now(how: Close, window: &mut Window, cx: &mut Context<ArvineView>) {
    match how {
        Close::Window => window.remove_window(),
        Close::Quit => cx.quit(),
    }
}

impl ArvineView {
    /// The one gate for every way of closing. False: the window stays and the dialog shows.
    fn may_close(&mut self, how: Close, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.wiring.close_ask.take();
        self.wiring.close_ask = asked(open, how, || self.running_panes());
        if self.wiring.close_ask.is_none() {
            return true;
        }
        // Asked from the taskbar, the window may be minimized.
        window.activate_window();
        window.focus(&self.focus_handle, cx);
        cx.notify();
        false
    }

    pub(super) fn close_or_ask(&mut self, how: Close, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_close(how, window, cx) {
            close_now(how, window, cx);
        }
    }

    fn running_panes(&self) -> Vec<String> {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        let running = Running::now();
        let runs = |id: &PaneId| ptys.get(id).is_some_and(|s| s.runs_command(&running));
        let mut lines = Vec::new();
        for ws in mgr.workspaces() {
            let busy = ws.panes.iter().filter(|(id, _)| runs(id));
            lines.extend(busy.map(|(_, pane)| pane_line(&ws.name, &pane.title)));
        }
        lines
    }

    fn answer_close(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self.wiring.close_ask.as_ref().and_then(|a| a.shown_at);
        if !seen.is_some_and(|at| accepts_input(at.elapsed())) {
            return;
        }
        let Some(ask) = self.wiring.close_ask.take() else {
            return;
        };
        if answer == Answer::Close {
            close_now(ask.how, window, cx);
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// While the question is open every key is consumed; true when it was open.
    pub(super) fn closing_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.wiring.close_ask.is_none() {
            // Held, the key that closed the question reaches nothing behind it.
            let closer = self.wiring.edits.closer.as_deref();
            return ev.is_held && closer == Some(ev.keystroke.key.as_str());
        }
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        if let Some(answer) =
            answer_for_key(&ks.key, m.control, m.alt, m.platform, m.shift, ev.is_held)
        {
            self.answer_close(answer, window, cx);
            // Held, the key that closed the dialog must not reach the pane behind.
            if self.wiring.close_ask.is_none() {
                self.wiring.edits.closer = Some(ks.key.clone());
            }
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
        true
    }

    /// Not drawn while an agent launch is pending: its scrim lets clicks through.
    pub(super) fn render_closing_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let t = self.theme;
        let ask = self.wiring.close_ask.as_mut()?;
        if !self.approvals.pending().is_empty() {
            ask.shown_at = None;
            return None;
        }
        let first = first_frame(&mut ask.shown_at);
        let text = body_text(ask.panes.len());
        let rows = listed(&ask.panes)
            .into_iter()
            .map(|line| div().truncate().text_color(t.text_muted()).child(line));
        let button =
            |id: &'static str, label: &'static str, answer: Answer, cx: &mut Context<Self>| {
                pill_look(t, id, label, answer == Answer::Keep).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| this.answer_close(answer, window, cx)),
                )
            };
        let close_label = if cfg!(target_os = "macos") {
            "Close anyway (Cmd+Enter)"
        } else {
            "Close anyway (Ctrl+Enter)"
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
            .child(div().text_color(t.text_primary()).child("Close Arvine?"))
            .child(div().text_sm().text_color(t.text_primary()).child(text))
            .child(div().text_sm().flex().flex_col().children(rows))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(Space::sm())
                    .child(button("close-keep", "Keep open", Answer::Keep, cx))
                    .child(button("close-anyway", close_label, Answer::Close, cx)),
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
                cx.listener(|this, _, window, cx| this.answer_close(Answer::Keep, window, cx)),
            )
            .child(card)
            .children(first.then(drop_tooltips));
        // Above the deferred menus.
        Some(deferred(scrim).with_priority(1).into_any_element())
    }

    pub(super) fn close_workspace_by_id(
        &mut self,
        ws_id: WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let _ = mgr.close_workspace(ws_id);
        drop(mgr);
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn close_pane_or_workspace(
        &mut self,
        ws_id: WorkspaceId,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let is_last = mgr
            .workspace(ws_id)
            .map(|w| w.panes.len() <= 1)
            .unwrap_or(false);
        if is_last {
            let _ = mgr.close_workspace(ws_id);
        } else {
            let _ = mgr.close_pane(ws_id, pane_id);
        }
        drop(mgr);
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panes(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("ws · pane {i}")).collect()
    }

    #[test]
    fn closing_asks_only_when_something_runs() {
        use Close::{Quit, Window};
        for how in [Window, Quit] {
            assert!(asked(None, how, Vec::new).is_none(), "{how:?}");
            for n in [1, 3] {
                let ask = asked(None, how, || panes(n)).expect("question");
                assert_eq!((ask.how, ask.panes, ask.shown_at), (how, panes(n), None));
            }
        }
    }

    #[test]
    fn asking_again_keeps_the_open_question() {
        use Close::{Quit, Window};
        let at = Some(Instant::now());
        for (first, again, want) in [
            (Window, Window, Window),
            (Window, Quit, Quit),
            (Quit, Window, Quit),
            (Quit, Quit, Quit),
        ] {
            let open = Ask {
                how: first,
                panes: panes(2),
                shown_at: at,
            };
            // No second look at the processes: the commands may have ended meanwhile.
            let mut looked = false;
            let ask = asked(Some(open), again, || {
                looked = true;
                Vec::new()
            })
            .expect("stays open");
            assert!(!looked);
            assert_eq!((ask.how, ask.panes, ask.shown_at), (want, panes(2), at));
        }
    }

    #[test]
    fn only_the_first_frame_of_a_question_is_the_first() {
        let ask = || asked(None, Close::Window, || panes(1)).expect("question");
        let (mut one, mut next) = (ask(), ask());
        // Which question is drawn, whether it left the screen before, whether this is its first.
        for (second, hidden, want) in [
            (false, false, true),
            (false, false, false),
            (false, false, false),
            // It left the screen for an agent launch and comes back.
            (false, true, true),
            (false, false, false),
            (true, false, true),
            (true, false, false),
        ] {
            let q = if second { &mut next } else { &mut one };
            if hidden {
                q.shown_at = None;
            }
            let before = q.shown_at;
            assert_eq!(first_frame(&mut q.shown_at), want, "{second} {hidden}");
            assert!(q.shown_at.is_some());
            // The time of the first frame stays: the answer delay counts from it.
            assert_eq!(before.or(q.shown_at), q.shown_at);
        }
        let set = Some(Instant::now() + std::time::Duration::from_secs(60));
        let mut shown_at = set;
        assert!(!first_frame(&mut shown_at));
        assert_eq!(shown_at, set);
    }

    #[test]
    fn keys_answer_only_as_shown() {
        use Answer::{Close, Keep};
        // key, ctrl, alt, platform, shift, held
        for (key, ctrl, alt, platform, shift, held, want) in [
            ("escape", false, false, false, false, false, Some(Keep)),
            ("Escape", false, false, false, false, false, Some(Keep)),
            ("enter", false, false, false, false, false, Some(Keep)),
            ("enter", true, false, false, false, false, Some(Close)),
            ("enter", false, false, true, false, false, Some(Close)),
            ("escape", true, false, false, false, false, None),
            ("enter", true, true, false, false, false, None),
            ("enter", false, true, false, false, false, None),
            ("enter", true, false, false, true, false, None),
            ("enter", false, false, false, true, false, None),
            ("enter", true, false, false, false, true, None),
            ("enter", false, false, false, false, true, None),
            ("escape", false, false, false, false, true, None),
            ("tab", false, false, false, false, false, None),
            ("space", false, false, false, false, false, None),
            ("y", false, false, false, false, false, None),
            ("v", true, false, false, false, false, None),
            ("f4", false, true, false, false, false, None),
        ] {
            let got = answer_for_key(key, ctrl, alt, platform, shift, held);
            assert_eq!(got, want, "{key} {ctrl} {alt} {platform} {shift} {held}");
        }
    }

    #[test]
    fn text_counts_the_panes() {
        assert_eq!(
            body_text(1),
            "1 pane is still running a command. Closing ends it."
        );
        for n in [2, 3, 40] {
            let want = format!("{n} panes are still running commands. Closing ends them.");
            assert_eq!(body_text(n), want);
        }
    }

    #[test]
    fn at_most_five_panes_are_named() {
        for n in [1, 2, LISTED] {
            assert_eq!(listed(&panes(n)), panes(n));
        }
        for n in [6, 40] {
            let lines = listed(&panes(n));
            assert_eq!(lines[..LISTED], panes(LISTED));
            assert_eq!(lines[LISTED..], [format!("and {} more", n - LISTED)]);
        }
    }

    #[test]
    fn untrusted_names_are_made_visible() {
        assert_eq!(pane_line("api", "cargo"), "api · cargo");
        for hostile in ['\n', '\r', '\u{1b}', '\u{202e}', '\u{200b}'] {
            let text = format!("a{hostile}b");
            for line in [pane_line(&text, "t"), pane_line("w", &text)] {
                assert!(!line.contains(hostile), "{hostile:?}: {line}");
            }
        }
    }
}
