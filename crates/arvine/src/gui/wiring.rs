//! Connects the Code Peek workspace to the app: state, background work, keys.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use arvine_mux::edits::EditContext;
use arvine_mux::git::list_worktrees;
use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{div, prelude::*, px, AnyView, App, Context, KeyDownEvent, MouseButton, Window};

use super::closing;
use super::code_peek::{self, run_job, Action, CodePeekState, Done, Job, PeekTab};
use super::diff_view::{DiffLineKind, ParsedDiffLine};
use super::edits::{Edits, Opened, PeekView};
use super::edits_diff::DiffView;
use super::icons;
use super::pane_io::GuiPaneIo;
use super::pr_list::PrList;
use super::ArvineView;
use crate::edit_review::Message;
use crate::session::Saver;
use crate::theme::{Radius, Space, Theme, UiPrefs};

pub(super) struct Wiring {
    pub code_peek: CodePeekState,
    pub tab: PeekTab,
    pub edits: Edits,
    pub pr_list: PrList,
    /// The open question before closing.
    pub close_ask: Option<closing::Ask>,
    /// The latest reopening of a closed tab; it waits for the ones before it.
    pub reopening: Option<gpui::Task<()>>,
    /// Reviews already announced.
    seen_reviews: HashSet<u64>,
    pub saver: Saver,
}

impl Wiring {
    pub fn new(home: &Path, prefs: UiPrefs) -> Self {
        Self {
            code_peek: CodePeekState::default(),
            tab: PeekTab::default(),
            edits: Edits::new(home, prefs),
            pr_list: PrList::default(),
            close_ask: None,
            reopening: None,
            seen_reviews: HashSet::new(),
            saver: Saver::default(),
        }
    }

    pub fn diff_of(&mut self, view: PeekView) -> &mut DiffView {
        match view {
            PeekView::Edits => &mut self.edits.diff,
            PeekView::Pr => &mut self.pr_list.view,
        }
    }
}

pub(super) fn changed_lines(lines: &[ParsedDiffLine]) -> Rc<Vec<ParsedDiffLine>> {
    let changed = lines
        .iter()
        .filter(|l| matches!(l.kind, DiffLineKind::Added | DiffLineKind::Removed));
    Rc::new(changed.take(code_peek::PEEK_LINES).cloned().collect())
}

/// Hover card with a changed file's first changed lines.
struct PeekTip {
    theme: Theme,
    path: String,
    lines: Rc<Vec<ParsedDiffLine>>,
}

impl Render for PeekTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        code_peek::render_hover_peek(self.theme, &self.path, &self.lines)
    }
}

pub(super) fn peek_tip(
    theme: Theme,
    path: String,
    lines: Rc<Vec<ParsedDiffLine>>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |_, cx| {
        let (path, lines) = (path.clone(), Rc::clone(&lines));
        cx.new(|_| PeekTip { theme, path, lines }).into()
    }
}

/// Whether a key goes to Code Peek's deny reason or comment input. A reason takes it wherever it
/// is, a comment only while its held review is on screen and nothing else has the keyboard.
fn peek_takes(
    reason: bool,
    typing: bool,
    view: PeekView,
    held_shown: bool,
    elsewhere: bool,
) -> bool {
    reason || (typing && view == PeekView::Pr && held_shown && !elsewhere)
}

/// The action picks a held file, so a pull request's file gives way to it.
fn selects(action: &Action) -> bool {
    matches!(
        action,
        Action::Select(_) | Action::Approve(_) | Action::Deny(_)
    )
}

impl ArvineView {
    fn pane_io(&self) -> GuiPaneIo {
        GuiPaneIo {
            ptys: Arc::clone(&self.ptys),
            failures: Arc::clone(&self.spawn_failures),
        }
    }

    /// A prompt that is off screen must not swallow keys. Called from render.
    pub(super) fn sync_pages(&mut self) {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        self.wiring.tab.follow(mgr.active_workspace_id());
        drop(mgr);
        if !self.wiring.tab.shown() || self.wiring.edits.view != PeekView::Pr {
            self.wiring.code_peek.reason = None;
        }
    }

    /// Opens or focuses Code Peek on the agents' edits.
    pub(super) fn open_peek(&mut self, cx: &mut Context<Self>) {
        let active = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
        };
        self.wiring.tab.open(active);
        self.overview_hover = false;
        self.rename_edit = None;
        self.open_edits(cx);
    }

    /// Switches to the PR view: on the pull request's file it showed, else on the review it showed
    /// last or the oldest.
    pub(super) fn open_held(&mut self, cx: &mut Context<Self>) {
        self.wiring.edits.opened(Opened::Review);
        if self.wiring.pr_list.selected.is_some() {
            cx.notify();
            return;
        }
        let id = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            let last = self.wiring.code_peek.review_id;
            let last = last.filter(|id| mgr.review(*id).is_some());
            last.or_else(|| mgr.reviews().next().map(|r| r.id))
        };
        if let Some(id) = id {
            self.open_review(id, cx);
        }
        cx.notify();
    }

    pub(super) fn close_peek_tab(&mut self, cx: &mut Context<Self>) {
        self.wiring.tab.close();
        self.sync_pages();
        cx.notify();
    }

    /// Shows review `id` in Code Peek.
    pub(super) fn open_review(&mut self, id: u64, cx: &mut Context<Self>) {
        let (active, review) = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            (mgr.active_workspace_id(), mgr.review(id).cloned())
        };
        let Some(review) = review else { return };
        self.wiring.edits.opened(Opened::Review);
        self.wiring.pr_list.deselect();
        self.wiring.tab.open(active);
        self.overview_hover = false;
        if self.wiring.code_peek.review_id != Some(id) {
            let job = self.wiring.code_peek.open(&review);
            self.run_peek_job(job, cx);
        }
        cx.notify();
    }

    pub(super) fn on_peek_action(
        &mut self,
        action: Action,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if selects(&action) {
            self.wiring.pr_list.deselect();
        }
        let job = {
            let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            self.wiring.code_peek.handle(&mut mgr, action, &self.home)
        };
        if let Some(job) = job {
            self.run_peek_job(job, cx);
        }
        cx.notify();
    }

    fn run_peek_job(&mut self, job: Job, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async move { run_job(job) });
        cx.spawn(async move |view, cx| {
            let done = task.await;
            let _ = view.update(cx, |this, cx| {
                if let Done::Tell {
                    pane,
                    warning: Some(warning),
                    ..
                } = &done
                {
                    let mut mgr = this.manager.lock().unwrap_or_else(|e| e.into_inner());
                    let held = |w: &&Workspace| w.panes.contains_key(pane);
                    if let Some(ws) = mgr.workspaces().into_iter().find(held).map(|w| w.id) {
                        let title = Some("commit changed".to_string());
                        let _ = mgr.notify_pane(ws, *pane, title, warning.clone());
                    }
                }
                if let Some((pane, text)) = this.wiring.code_peek.finish(done) {
                    if let Err(e) = this.pane_io().paste(pane, &text) {
                        this.wiring.code_peek.status = Some(format!("{e}: {text}"));
                        // Only the pane of the target is read.
                        let context = EditContext {
                            agent: String::new(),
                            workspace: 0,
                            pane,
                        };
                        let lost = Message {
                            name: "the held review".to_string(),
                            text,
                            to: Ok(context),
                        };
                        // The paste has failed already: this keeps the text as unsent.
                        let messages = &mut this.wiring.edits.messages;
                        messages.deliver(vec![lost], |_, _| Err(e.clone()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// True if the key was for Code Peek: an open deny reason or comment input owns the keyboard,
    /// and the Edits view has keys of its own.
    pub(super) fn peek_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_pages();
        self.wiring.code_peek.close_hidden_input();
        let state = &self.wiring.code_peek;
        let held_shown = self.wiring.tab.shown()
            && self.wiring.pr_list.selected.is_none()
            && state.review_id.is_some_and(|id| {
                let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                mgr.review(id).is_some()
            });
        let (reason, typing) = (state.reason.is_some(), state.typing());
        // First: the commit field has the keys only after a later click than the inputs below.
        if self.message_key(event, cx) {
            return true;
        }
        let (view, elsewhere) = (self.wiring.edits.view, self.typing_elsewhere(event));
        if !peek_takes(reason, typing, view, held_shown, elsewhere) {
            return self.edits_key(event, cx);
        }
        let ks = &event.keystroke;
        // Cmd counts as Ctrl, so a macOS shortcut types nothing.
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let action =
            self.wiring
                .code_peek
                .key(&ks.key, ks.key_char.as_deref(), ctrl, ks.modifiers.alt);
        if let Some(action) = action {
            self.on_peek_action(action, window, cx);
        }
        // Held, the key that closed the input must not reach the pane behind.
        if !self.wiring.code_peek.typing() {
            self.wiring.edits.closer = Some(ks.key.clone());
        }
        cx.notify();
        true
    }

    /// Announces new reviews and re-lists worktrees marked stale; true if anything changed.
    pub(super) fn poll_wiring(&mut self) -> bool {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let pending: Vec<_> = mgr
            .reviews()
            .map(|r| (r.id, r.ws_id, r.pane_id, r.files.len()))
            .collect();
        let mut changed = false;
        for &(id, ws, pane, files) in &pending {
            if self.wiring.seen_reviews.insert(id) {
                let body = format!("Review #{id}: {files} file(s) await approval");
                // The pane may be gone already; the review stays listed in the Overview.
                let _ = mgr.notify_pane(ws, pane, Some("review".to_string()), body);
                self.wiring.edits.opened(Opened::NewReview);
                self.wiring.pr_list.deselect();
                changed = true;
            }
        }
        let stale: Vec<(WorkspaceId, PathBuf)> = mgr
            .workspaces()
            .iter()
            .map(|w| (w.id, w.cwd.clone()))
            .collect::<Vec<_>>()
            .into_iter()
            .filter(|(id, _)| mgr.take_worktrees_stale(*id))
            .collect();
        let code_peek = &mut self.wiring.code_peek;
        let vanished = code_peek.take_vanished(|id| mgr.review(id).is_some());
        drop(mgr);
        // Comments of a review that ended elsewhere.
        if !vanished.is_empty() {
            let io = self.pane_io();
            let messages = &mut self.wiring.edits.messages;
            messages.deliver(vanished, |pane, text| io.paste(pane, text));
            changed = true;
        }
        for (id, cwd) in stale {
            let manager = Arc::clone(&self.manager);
            self._runtime.spawn_blocking(move || {
                if let Ok(worktrees) = list_worktrees(&cwd) {
                    let mut mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.set_workspace_worktrees(id, &cwd, worktrees);
                }
            });
        }
        changed
    }

    /// Overview home rows leading to pending reviews.
    pub(super) fn render_overview_nav(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let row = |id: (&'static str, u64), label: String| {
            div()
                .id(id)
                .px(Space::xs())
                .py(px(3.))
                .rounded(Radius::sm())
                .cursor_pointer()
                .text_color(t.text_primary())
                .hover(|s| s.bg(t.bg_card_active()))
                .child(label)
        };
        let reviews: Vec<(u64, usize)> = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.reviews().map(|r| (r.id, r.files.len())).collect()
        };
        if reviews.is_empty() {
            return div().into_any_element();
        }
        div()
            .p(Space::md())
            .border_t_1()
            .border_color(t.border())
            .flex()
            .flex_col()
            .gap(Space::xs())
            .children(reviews.into_iter().map(|(id, files)| {
                row(("ov-review", id), format!("Review #{id} · {files} file(s)"))
                    .flex()
                    .items_center()
                    .gap(Space::xs())
                    .child(icons::icon(icons::CHEVRON_RIGHT, 12., t.icon()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.open_review(id, cx)),
                    )
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_input_gets_the_keys_only_where_it_is_shown() {
        use PeekView::{Edits, Pr};
        // A deny reason, any open input, the view, the held review on screen, another input or
        // overlay with the keyboard.
        for (reason, typing, view, shown, elsewhere, takes) in [
            (false, false, Pr, true, false, false),
            (false, false, Edits, false, false, false),
            (true, true, Pr, true, false, true),
            (true, true, Pr, false, false, true),
            (true, true, Edits, false, false, true),
            (true, true, Pr, true, true, true),
            (false, true, Pr, true, false, true),
            (false, true, Pr, true, true, false),
            (false, true, Pr, false, false, false),
            (false, true, Edits, true, false, false),
            (false, true, Edits, false, false, false),
        ] {
            let got = peek_takes(reason, typing, view, shown, elsewhere);
            assert_eq!(got, takes, "{reason} {typing} {view:?} {shown} {elsewhere}");
        }
    }

    #[test]
    fn only_actions_on_one_held_file_select_it() {
        let path = || "a".to_string();
        for action in [
            Action::Select(path()),
            Action::Approve(path()),
            Action::Deny(path()),
        ] {
            assert!(selects(&action), "{action:?}");
        }
        for action in [
            Action::SubmitReason,
            Action::CancelReason,
            Action::AcceptAll,
            Action::Retry,
        ] {
            assert!(!selects(&action), "{action:?}");
        }
    }
}
