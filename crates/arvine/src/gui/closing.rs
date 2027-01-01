//! Closing the window, a tab or a pane, or quitting, asks first when a pane still runs a command.

use std::time::Instant;

use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};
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
use crate::rename::NameEdit;
use crate::theme::{Radius, Space};

/// Running panes named in the dialog; the rest are only counted.
const LISTED: usize = 5;

/// What was asked to close.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Close {
    Window,
    Quit,
    Tab(WorkspaceId),
    /// The pane and the tab it was in when asked.
    Pane(WorkspaceId, PaneId),
}

impl Close {
    fn ends_app(self) -> bool {
        matches!(self, Close::Window | Close::Quit)
    }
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
/// except that quitting also covers a pending window close, and that closing the window or
/// quitting replaces a question about a tab or a pane.
fn asked(open: Option<Ask>, how: Close, running: impl FnOnce() -> Vec<String>) -> Option<Ask> {
    let open = open.filter(|ask| ask.how.ends_app() || !how.ends_app());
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

fn title(how: Close) -> &'static str {
    match how {
        Close::Window | Close::Quit => "Close Arvine?",
        Close::Tab(_) => "Close this tab?",
        Close::Pane(..) => "Close this pane?",
    }
}

/// One line for each running pane that `how` would close.
fn running_lines(
    mgr: &WorkspaceManager,
    how: Close,
    runs: impl Fn(&PaneId) -> bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    for ws in mgr.workspaces() {
        let closes = |id: &PaneId| match how {
            Close::Window | Close::Quit => true,
            Close::Tab(tab) => tab == ws.id,
            Close::Pane(_, pane) => pane == *id,
        };
        let busy = ws.panes.iter().filter(|(id, _)| closes(id) && runs(id));
        lines.extend(busy.map(|(_, pane)| pane_line(&ws.name, &pane.title)));
    }
    lines
}

/// What an answer still closes: a moved pane where it now is, nothing for a tab or pane that is
/// gone.
fn still_there(mgr: &WorkspaceManager, how: Close) -> Option<Close> {
    match how {
        Close::Window | Close::Quit => Some(how),
        Close::Tab(tab) => mgr.workspace(tab).map(|_| how),
        Close::Pane(_, pane) => mgr
            .workspaces()
            .into_iter()
            .find(|ws| ws.panes.contains_key(&pane))
            .map(|ws| Close::Pane(ws.id, pane)),
    }
}

/// A name being typed for a tab that is gone is dropped.
fn end_gone_edit(edit: &mut Option<NameEdit>, mgr: &WorkspaceManager) {
    edit.take_if(|e| mgr.workspace(e.ws).is_none());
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

/// Closes the window for good: neither call asks the hook again.
fn close_now(how: Close, window: &mut Window, cx: &mut Context<ArvineView>) {
    match how {
        Close::Window => window.remove_window(),
        Close::Quit => cx.quit(),
        // `close_asked` closes these.
        Close::Tab(_) | Close::Pane(..) => {}
    }
}

impl ArvineView {
    /// The one gate for every way of closing. False: the window stays and the dialog shows.
    fn may_close(&mut self, how: Close, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.wiring.close_ask.take();
        self.wiring.close_ask = asked(open, how, || self.running_panes(how));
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

    pub(super) fn ask_or_close_workspace_by_id(
        &mut self,
        ws_id: WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_or_close(Close::Tab(ws_id), window, cx);
    }

    pub(super) fn ask_or_close_pane(
        &mut self,
        ws_id: WorkspaceId,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_or_close(Close::Pane(ws_id, pane_id), window, cx);
    }

    fn ask_or_close(&mut self, how: Close, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_close(how, window, cx) {
            self.close_asked(how, window, cx);
        }
    }

    fn close_asked(&mut self, how: Close, window: &mut Window, cx: &mut Context<Self>) {
        let there = still_there(&self.manager.lock().unwrap_or_else(|e| e.into_inner()), how);
        match there {
            Some(Close::Tab(ws)) => self.close_workspace_by_id(ws, window, cx),
            Some(Close::Pane(ws, pane)) => self.close_pane_or_workspace(ws, pane, window, cx),
            Some(app) => close_now(app, window, cx),
            None => {}
        }
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        end_gone_edit(&mut self.rename_edit, &mgr);
    }

    fn running_panes(&self, how: Close) -> Vec<String> {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        let running = Running::now();
        running_lines(&mgr, how, |id| {
            ptys.get(id).is_some_and(|s| s.runs_command(&running))
        })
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
            self.close_asked(ask.how, window, cx);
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
        // `arvine close` can end the tab being renamed; typed keys must not stay with it.
        if self.rename_edit.is_some() {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            end_gone_edit(&mut self.rename_edit, &mgr);
        }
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
        let heading = title(ask.how);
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
            .child(div().text_color(t.text_primary()).child(heading))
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

    /// Brings back the tab closed last. Each press takes its tab at once, and the tabs are put
    /// back one after the other, so a slow folder cannot change their order.
    pub(super) fn reopen_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_view_settings {
            return;
        }
        // Held, the key reopens one tab only.
        self.wiring.edits.closer = Some("o".into());
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let closed = mgr.take_closed();
        drop(mgr);
        let Some(closed) = closed else {
            return;
        };
        let lookup = cx.background_executor().spawn(async move {
            let folders = closed.find_folders();
            (closed, folders)
        });
        let previous = self.wiring.reopening.take();
        self.wiring.reopening = Some(cx.spawn_in(window, async move |view, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let (closed, folders) = lookup.await;
            // Fails only when the window is gone.
            let _ = view.update_in(cx, |this, window, cx| {
                let mut mgr = this.manager.lock().unwrap_or_else(|e| e.into_inner());
                let reopened = mgr.reopen(closed, &folders);
                drop(mgr);
                if reopened.is_some() {
                    this.wiring.tab.leave();
                    this.poll_dirty_events();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }
            });
        }));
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
    use arvine_mux::workspace::{MoveTarget, SplitAxis};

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
    /// Tab "a" with three panes, tab "b" with one, and the pane ids in that order.
    fn two_tabs() -> (WorkspaceManager, [WorkspaceId; 2], [PaneId; 4]) {
        let mut mgr = WorkspaceManager::new();
        let (a, p) = mgr.create_workspace("a".to_string(), ".".into());
        let q = mgr.split_pane(a, p, SplitAxis::Horizontal).expect("split");
        let r = mgr.split_pane(a, q, SplitAxis::Horizontal).expect("split");
        let (b, s) = mgr.create_workspace("b".to_string(), ".".into());
        (mgr, [a, b], [p, q, r, s])
    }

    /// The tab names of the lines a question about \`how\` would name.
    fn named(mgr: &WorkspaceManager, how: Close, busy: &[PaneId]) -> String {
        let lines = running_lines(mgr, how, |id| busy.contains(id));
        lines.iter().filter_map(|l| l.split(' ').next()).collect()
    }

    #[test]
    fn a_question_names_only_the_running_panes_it_would_close() {
        use Close::{Pane, Quit, Tab, Window};
        let (mgr, [a, b], [p, q, r, s]) = two_tabs();
        for (how, busy, want) in [
            (Window, &[p, r, s][..], "aab"),
            (Quit, &[p, r, s], "aab"),
            (Window, &[], ""),
            (Tab(a), &[p, r, s], "aa"),
            (Tab(a), &[q], "a"),
            (Tab(a), &[s], ""),
            (Tab(b), &[p, q, r], ""),
            (Tab(b), &[s], "b"),
            (Pane(a, q), &[p, r, s], ""),
            (Pane(a, q), &[p, q, r, s], "a"),
            (Pane(b, s), &[p, s], "b"),
            (Tab(b + 100), &[p, q, r, s], ""),
        ] {
            assert_eq!(named(&mgr, how, busy), want, "{how:?} {busy:?}");
        }
    }

    #[test]
    fn a_tab_or_pane_asks_like_the_window_and_never_replaces_a_question() {
        use Close::{Pane, Quit, Tab, Window};
        for how in [Tab(1), Pane(1, 2)] {
            assert!(asked(None, how, Vec::new).is_none(), "{how:?}");
            let ask = asked(None, how, || panes(1)).expect("question");
            assert_eq!((ask.how, ask.panes, ask.shown_at), (how, panes(1), None));
            for first in [Window, Quit, Tab(7), Pane(7, 8)] {
                let at = Some(Instant::now());
                let open = Ask {
                    how: first,
                    panes: panes(2),
                    shown_at: at,
                };
                let ask = asked(Some(open), how, || panes(3)).expect("stays open");
                assert_eq!((ask.how, ask.panes, ask.shown_at), (first, panes(2), at));
            }
        }
    }

    #[test]
    fn the_window_question_goes_before_a_tab_or_pane_question() {
        use Close::{Pane, Quit, Tab, Window};
        for first in [Tab(1), Pane(1, 2)] {
            for how in [Window, Quit] {
                let open = || Ask {
                    how: first,
                    panes: panes(1),
                    shown_at: Some(Instant::now()),
                };
                let ask = asked(Some(open()), how, || panes(3)).expect("question");
                // The grace time starts again: a key meant for the tab must not end everything.
                assert_eq!((ask.how, ask.panes, ask.shown_at), (how, panes(3), None));
                assert!(asked(Some(open()), how, Vec::new).is_none(), "{how:?}");
            }
        }
    }

    #[test]
    fn the_title_says_what_closes() {
        use Close::{Pane, Quit, Tab, Window};
        for (how, want) in [
            (Window, "Close Arvine?"),
            (Quit, "Close Arvine?"),
            (Tab(1), "Close this tab?"),
            (Pane(1, 2), "Close this pane?"),
        ] {
            assert_eq!(title(how), want);
        }
    }

    #[test]
    fn an_answer_closes_exactly_what_was_asked_for() {
        use Close::{Pane, Quit, Tab, Window};
        let (mut mgr, [a, b], [p, q, r, s]) = two_tabs();
        // Another tab is active by now.
        mgr.select_workspace(b).expect("select");
        for how in [Window, Quit, Tab(a), Tab(b), Pane(a, p), Pane(b, s)] {
            assert_eq!(still_there(&mgr, how), Some(how), "{how:?}");
        }
        let target = MoveTarget::Workspace(b);
        mgr.move_pane(a, q, target).expect("move");
        assert_eq!(still_there(&mgr, Pane(a, q)), Some(Pane(b, q)));
        // The pane is gone and its old tab has one pane left, which must stay.
        mgr.close_pane(a, r).expect("close");
        assert_eq!(still_there(&mgr, Pane(a, r)), None);
        mgr.close_workspace(a).expect("close");
        for gone in [Tab(a), Pane(a, p), Pane(a, r)] {
            assert_eq!(still_there(&mgr, gone), None, "{gone:?}");
        }
    }

    #[test]
    fn a_name_edit_ends_only_with_its_tab() {
        let (mut mgr, [a, b], _) = two_tabs();
        let typing = |ws| Some(NameEdit::new(ws, "new name"));
        let mut edit = typing(a);
        end_gone_edit(&mut edit, &mgr);
        assert_eq!(edit, typing(a));
        mgr.close_workspace(a).expect("close");
        let mut other = typing(b);
        end_gone_edit(&mut other, &mgr);
        assert_eq!(other, typing(b));
        end_gone_edit(&mut edit, &mgr);
        assert_eq!(edit, None);
    }

    /// Tab, pane and tab name of every pane there is.
    fn all_panes(mgr: &WorkspaceManager) -> Vec<(WorkspaceId, PaneId, String)> {
        let tabs = mgr.workspaces().into_iter();
        tabs.flat_map(|ws| ws.panes.keys().map(|p| (ws.id, *p, ws.name.clone())))
            .collect()
    }

    /// One change to the layout, picked by `n`: a new tab, a split, a move or a close.
    fn change(mgr: &mut WorkspaceManager, n: u64) {
        let panes = all_panes(mgr);
        let name = format!("t{n}");
        if panes.is_empty() {
            mgr.create_workspace(name, ".".into());
            return;
        }
        let mut panes = panes;
        panes.sort();
        let (ws, pane, _) = panes[(n / 8) as usize % panes.len()];
        let other = panes[(n / 64) as usize % panes.len()].0;
        // Refused changes (the last pane of a tab, a move to its own tab) change nothing.
        match n % 8 {
            0 => drop(mgr.create_workspace(name, ".".into())),
            1..=3 => drop(mgr.split_pane(ws, pane, SplitAxis::Horizontal)),
            4 => drop(mgr.move_pane(ws, pane, MoveTarget::Workspace(other))),
            5 => drop(mgr.move_pane(ws, pane, MoveTarget::New { name: None })),
            6 => drop(mgr.close_pane(ws, pane)),
            _ => drop(mgr.close_workspace(ws)),
        }
    }

    fn in_scope(how: Close, ws: WorkspaceId, pane: PaneId) -> bool {
        match how {
            Close::Window | Close::Quit => true,
            Close::Tab(tab) => tab == ws,
            Close::Pane(_, asked) => asked == pane,
        }
    }

    #[test]
    fn any_layout_is_asked_about_and_closed_exactly() {
        let (mut cases, mut gone, mut moved) = (0, 0, 0);
        for seed in 1..=60u64 {
            let mut n = seed;
            let mut next = move || {
                n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                n >> 16
            };
            let mut mgr = WorkspaceManager::new();
            for _ in 0..12 {
                change(&mut mgr, next());
            }
            let before = all_panes(&mgr);
            let busy_bits = next();
            let busy = |p: &PaneId| busy_bits >> (p % 40) & 1 == 1;
            // Every tab and pane there is, and ids that are not there.
            let mut hows = vec![Close::Window, Close::Quit, Close::Tab(999)];
            hows.push(Close::Pane(999, 999));
            for (ws, pane, _) in &before {
                hows.extend([Close::Tab(*ws), Close::Pane(*ws, *pane)]);
            }
            let meanwhile = [next(), next(), next()];
            for how in hows {
                let mut lines = running_lines(&mgr, how, busy);
                lines.sort();
                let mut want: Vec<String> = before
                    .iter()
                    .filter(|(ws, p, _)| in_scope(how, *ws, *p) && busy(p))
                    .map(|(ws, p, name)| {
                        pane_line(name, &mgr.workspace(*ws).unwrap().panes[p].title)
                    })
                    .collect();
                want.sort();
                assert_eq!(lines, want, "seed {seed} {how:?}");

                // The layout changes while the question is open, then it is answered.
                let mut later = WorkspaceManager::new();
                let mut replay = seed;
                for _ in 0..12 {
                    replay = replay
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    change(&mut later, replay >> 16);
                }
                let sorted = |mut v: Vec<_>| {
                    v.sort();
                    v
                };
                assert_eq!(
                    sorted(all_panes(&later)),
                    sorted(before.clone()),
                    "seed {seed}"
                );
                for step in meanwhile {
                    change(&mut later, step);
                }
                let now = all_panes(&later);
                let mut left: Vec<PaneId> = now
                    .iter()
                    .filter(|(ws, p, _)| !in_scope(how, *ws, *p))
                    .map(|(_, p, _)| *p)
                    .collect();
                let there = still_there(&later, how);
                gone += usize::from(there.is_none());
                moved += usize::from(there.is_some_and(|t| t != how));
                // As `close_asked` and the unchanged closing functions do it.
                match there {
                    Some(Close::Tab(ws)) => later.close_workspace(ws).expect("close"),
                    Some(Close::Pane(ws, pane)) => {
                        if later.workspace(ws).expect("tab").panes.len() <= 1 {
                            later.close_workspace(ws).expect("close");
                        } else {
                            later.close_pane(ws, pane).expect("close");
                        }
                    }
                    _ => {}
                }
                if how.ends_app() {
                    assert_eq!(there, Some(how), "seed {seed}");
                } else {
                    let mut kept: Vec<PaneId> = all_panes(&later).iter().map(|x| x.1).collect();
                    kept.sort_unstable();
                    left.sort_unstable();
                    assert_eq!(kept, left, "seed {seed} {how:?} {meanwhile:?}");
                }
                cases += 1;
            }
        }
        assert!(
            cases > 600 && gone > 100 && moved > 3,
            "{cases} {gone} {moved}"
        );
    }
}
