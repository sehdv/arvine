//! Connects the Sessions, Context and Review pages to the app: state, background work, keys.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use arvine_mux::agent_adapter::discover_sessions;
use arvine_mux::agent_context::discover_context;
use arvine_mux::git::list_worktrees;
use arvine_mux::pane_io::PaneIo;
use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{div, prelude::*, px, AnyView, App, Context, KeyDownEvent, MouseButton, Window};

use super::code_peek::{self, run_job, Action, CodePeekState, Job, Rules};
use super::context_view::{self, ContextAction, ContextState};
use super::diff_view::{DiffLineKind, ParsedDiffLine};
use super::overview::{overview_visible, OverviewMode, OverviewPage};
use super::pane_io::GuiPaneIo;
use super::sessions_view::{self, user_home, SessionAction, SessionsState};
use super::ArvineView;
use crate::theme::{Radius, Space, Theme};

#[derive(Default)]
pub(super) struct Wiring {
    pub sessions: SessionsState,
    pub context: ContextState,
    pub code_peek: CodePeekState,
    /// Reviews already announced.
    seen_reviews: HashSet<u64>,
    /// Visible page and workspace the pages were last loaded for.
    loaded: (Option<OverviewPage>, Option<(WorkspaceId, PathBuf)>),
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

impl ArvineView {
    /// Loads the visible page when it or the workspace changes. Called from render.
    pub(super) fn sync_pages(&mut self, ws: Option<&Workspace>, cx: &mut Context<Self>) {
        let shown =
            overview_visible(self.overview_mode, self.overview_hover).then_some(self.overview_page);
        let key = (shown, ws.map(|w| (w.id, w.cwd.clone())));
        if key == self.wiring.loaded {
            return;
        }
        let previous = std::mem::replace(&mut self.wiring.loaded, key);
        if previous.1 != self.wiring.loaded.1 {
            self.wiring.sessions = SessionsState::default();
            self.wiring.context = ContextState::default();
        }
        // A prompt that is off screen must not swallow keys.
        if shown != Some(OverviewPage::Review) {
            self.wiring.code_peek.reason = None;
        }
        match shown {
            Some(OverviewPage::Sessions) => self.load_sessions(cx),
            Some(OverviewPage::Context) => self.load_context(cx),
            _ => {}
        }
    }

    fn load_sessions(&mut self, cx: &mut Context<Self>) {
        let Some(home) = user_home() else {
            self.wiring.sessions.status = Some("No home directory".to_string());
            return;
        };
        self.wiring.sessions.loading = true;
        self.wiring.sessions.status = None;
        let task = cx
            .background_executor()
            .spawn(async move { discover_sessions(&home) });
        cx.spawn(async move |view, cx| {
            let sessions = task.await;
            let _ = view.update(cx, |this, cx| {
                this.wiring.sessions.sessions = sessions;
                this.wiring.sessions.loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn on_session_action(
        &mut self,
        action: SessionAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            SessionAction::Refresh => self.load_sessions(cx),
            SessionAction::Totals(i) => {
                let session = self.wiring.sessions.sessions.get(i).cloned();
                let (Some(session), Some(home)) = (session, user_home()) else {
                    return;
                };
                let task = cx.background_executor().spawn(async move {
                    let totals = sessions_view::session_totals(&home, &session);
                    (session.path, totals)
                });
                cx.spawn(async move |view, cx| {
                    let (path, totals) = task.await;
                    let _ = view.update(cx, |this, cx| {
                        this.wiring.sessions.totals.insert(path, totals);
                        cx.notify();
                    });
                })
                .detach();
            }
            SessionAction::Resume(i) => {
                if let Some(session) = self.wiring.sessions.sessions.get(i).cloned() {
                    self.wiring.sessions.status = self.resume_session(&session, window, cx).err();
                }
            }
        }
        cx.notify();
    }

    fn load_context(&mut self, cx: &mut Context<Self>) {
        let Some((_, root)) = self.wiring.loaded.1.clone() else {
            return;
        };
        let Some(home) = user_home() else {
            self.wiring.context.error = Some("No home directory".to_string());
            return;
        };
        self.wiring.context.begin(root.clone());
        let task = cx.background_executor().spawn(async move {
            let entries = discover_context(&root, &home);
            (root, entries)
        });
        cx.spawn(async move |view, cx| {
            let (root, entries) = task.await;
            let _ = view.update(cx, |this, cx| {
                this.wiring.context.finish(&root, entries);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn on_context_action(&mut self, action: &ContextAction, cx: &mut Context<Self>) {
        match action {
            ContextAction::Refresh => self.load_context(cx),
            ContextAction::Open(path) => {
                let (Some(root), Some(home)) = (self.wiring.context.root.clone(), user_home())
                else {
                    return;
                };
                let (editor, path) = (self.theme.preferred_editor, path.clone());
                let task = cx
                    .background_executor()
                    .spawn(async move { context_view::open_entry(editor, &root, &home, &path) });
                cx.spawn(async move |view, cx| {
                    let result = task.await;
                    let _ = view.update(cx, |this, cx| {
                        this.wiring.context.error = result.err();
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn open_review(&mut self, id: u64, cx: &mut Context<Self>) {
        let review = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.review(id).cloned()
        };
        let Some(review) = review else { return };
        if self.wiring.code_peek.review_id != Some(id) {
            if let Some(job) = self.wiring.code_peek.open(&review) {
                self.run_peek_job(job, cx);
            }
        }
        self.overview_mode = OverviewMode::Hidden;
        self.overview_hover = true;
        self.overview_pinned = true;
        self.overview_page = OverviewPage::Review;
        cx.notify();
    }

    pub(super) fn on_peek_action(
        &mut self,
        action: Action,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let job = {
            let rules = Rules {
                require_deny_reason: self.theme.require_deny_reason,
                auto_execute_approved: self.theme.auto_execute_approved,
                editor: self.theme.preferred_editor,
                home: &self.home,
            };
            let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            self.wiring.code_peek.handle(&mut mgr, action, rules)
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
                if let Some((pane, text)) = this.wiring.code_peek.finish(done) {
                    let io = GuiPaneIo {
                        ptys: Arc::clone(&this.ptys),
                        failures: Arc::clone(&this.spawn_failures),
                    };
                    if let Err(e) = io.send(pane, &text, false) {
                        this.wiring.code_peek.status = Some(format!("{e}: {text}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// True while the deny reason input owns the keyboard.
    pub(super) fn peek_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !overview_visible(self.overview_mode, self.overview_hover)
            || self.overview_page != OverviewPage::Review
        {
            self.wiring.code_peek.reason = None;
        }
        if self.wiring.code_peek.reason.is_none() {
            return false;
        }
        let ks = &event.keystroke;
        let (ctrl, alt) = (ks.modifiers.control, ks.modifiers.alt);
        let action = self
            .wiring
            .code_peek
            .key(&ks.key, ks.key_char.as_deref(), ctrl, alt);
        if let Some(action) = action {
            self.on_peek_action(action, window, cx);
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
        drop(mgr);
        for (id, cwd) in stale {
            let manager = Arc::clone(&self.manager);
            self._runtime.spawn_blocking(move || {
                if let Ok(worktrees) = list_worktrees(&cwd) {
                    let mut mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.set_workspace_worktrees(id, worktrees);
                }
            });
        }
        changed
    }

    pub(super) fn render_wiring_page(
        &self,
        page: OverviewPage,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        match page {
            OverviewPage::Sessions => sessions_view::render_sessions_page(
                &self.wiring.sessions,
                t,
                cx,
                Self::on_session_action,
            ),
            OverviewPage::Context => {
                let view = cx.entity().downgrade();
                context_view::render_context_drawer(
                    t,
                    &self.wiring.context,
                    move |action, _, cx| {
                        let _ = view.update(cx, |this, cx| this.on_context_action(action, cx));
                    },
                )
            }
            _ => {
                let review = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    let id = self.wiring.code_peek.review_id;
                    id.and_then(|id| mgr.review(id).cloned())
                };
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .child(code_peek::render_code_peek(
                        &self.wiring.code_peek,
                        review.as_ref(),
                        t,
                        Self::on_peek_action,
                        cx,
                    ))
                    .into_any_element()
            }
        }
    }

    /// Overview home rows leading to the pages above.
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
        let pages = [OverviewPage::Sessions, OverviewPage::Context];
        div()
            .p(Space::md())
            .border_t_1()
            .border_color(t.border())
            .flex()
            .flex_col()
            .gap(Space::xs())
            .children(reviews.into_iter().map(|(id, files)| {
                row(
                    ("ov-review", id),
                    format!("Review #{id} · {files} file(s) ›"),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.open_review(id, cx)),
                )
            }))
            .children(pages.into_iter().enumerate().map(|(i, page)| {
                row(("ov-page", i as u64), format!("{} ›", page.title())).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.overview_page = page;
                        cx.notify();
                    }),
                )
            }))
            .into_any_element()
    }
}
