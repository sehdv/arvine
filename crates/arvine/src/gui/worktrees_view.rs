//! Worktree Manager drawer: list, create, switch, and remove git worktrees.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arvine_mux::git::{
    allocate_worktree, allocate_worktree_from, check_removal, checkout_worktree, inspect_git,
    list_worktrees, primary_repo_root, remove_worktree, sanitize_slug, worktree_status,
    WorktreeInfo, WorktreeStatus,
};
use arvine_mux::workspace::{AgentKind, PaneId, Workspace, WorkspaceId, WorkspaceManager};
use gpui::{div, prelude::*, px, Context, KeyDownEvent, MouseButton, PromptLevel, Window};

use super::icons;
use super::tooltips::tip;
use super::ArvineView;
use crate::theme::{Radius, Space};

const NAME_LIMIT: usize = 100;
const STATUS_TTL: Duration = Duration::from_secs(5);
const CREATING: &str = "Creating worktree...";
const BUSY: &str = "Another worktree is still being created";

/// Last known status per worktree path; `None` while the first read is running.
#[derive(Default)]
struct StatusCache(HashMap<PathBuf, (Instant, Option<Result<WorktreeStatus, String>>)>);

impl gpui::Global for StatusCache {}

/// What the prompt text asks for. `:` cannot occur in a branch name, so it is a safe separator.
#[derive(Debug, PartialEq, Eq)]
enum NewWorktree<'a> {
    /// `slug`: a new branch from HEAD.
    Head(&'a str),
    /// `slug:base`: a new branch from `base`.
    From(&'a str, &'a str),
    /// `:branch`: check out an existing local branch.
    Existing(&'a str),
}

fn parse_new_worktree(input: &str) -> NewWorktree<'_> {
    match input.split_once(':') {
        None => NewWorktree::Head(input),
        Some(("", branch)) => NewWorktree::Existing(branch),
        Some((slug, "")) => NewWorktree::Head(slug),
        Some((slug, base)) => NewWorktree::From(slug, base),
    }
}

fn canon(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Every pane whose live directory is `target` or inside it.
fn panes_inside(mgr: &WorkspaceManager, target: &Path) -> Vec<(WorkspaceId, PaneId)> {
    let target = canon(target);
    mgr.workspaces()
        .iter()
        .flat_map(|ws| ws.panes.values().map(move |p| (ws.id, p)))
        .filter(|(_, p)| canon(&p.cwd).starts_with(&target))
        .map(|(ws, p)| (ws, p.id))
        .collect()
}

/// Agents whose pane sits in the worktree at `path`, one entry per pane.
fn agents_in(mgr: &WorkspaceManager, path: &Path) -> Vec<AgentKind> {
    mgr.workspaces()
        .iter()
        .flat_map(|ws| ws.panes.values().map(move |p| (ws.id, p)))
        .filter(|(ws, p)| mgr.pane_worktree(*ws, p.id).is_some_and(|w| w.path == path))
        .filter_map(|(_, p)| p.agent)
        .collect()
}

fn agent_name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "claude",
        AgentKind::Codex => "codex",
        AgentKind::Agy => "agy",
    }
}

/// The non-zero counts; empty for a worktree with nothing to report.
fn status_text(s: WorktreeStatus) -> String {
    let group = |counts: [(&str, usize); 2]| {
        let shown = counts.iter().filter(|(_, n)| *n > 0);
        let parts: Vec<String> = shown.map(|(sign, n)| format!("{sign}{n}")).collect();
        parts.join(" ")
    };
    let commits = group([("↑", s.ahead), ("↓", s.behind)]);
    let lines = group([("+", s.insertions), ("-", s.deletions)]);
    [commits, lines]
        .into_iter()
        .filter(|g| !g.is_empty())
        .collect::<Vec<_>>()
        .join("  ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeInputOutcome {
    Continue,
    Submit(String),
    Cancel,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeInput {
    pub buf: String,
    pub error: Option<String>,
    /// The name this prompt is having created.
    submitted: Option<String>,
}

impl WorktreeInput {
    /// The status for Enter on `name`; a creation starts only when none is in flight (`busy`).
    fn submit(&mut self, name: &str, busy: bool) -> &'static str {
        if !busy {
            self.submitted = Some(name.to_string());
        } else if self.submitted.as_deref() != Some(name) {
            return BUSY;
        }
        CREATING
    }

    /// Whether the creation of `name` finishes what this prompt still shows.
    fn finished_by(&self, name: &str) -> bool {
        self.submitted.as_deref() == Some(name) && self.buf.trim() == name
    }

    pub fn key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
    ) -> WorktreeInputOutcome {
        match key.to_ascii_lowercase().as_str() {
            "escape" => return WorktreeInputOutcome::Cancel,
            "enter" => {
                let trimmed = self.buf.trim();
                if trimmed.is_empty() {
                    self.error = Some("Enter a worktree name".to_string());
                    return WorktreeInputOutcome::Continue;
                }
                return WorktreeInputOutcome::Submit(trimmed.to_string());
            }
            "backspace" => {
                self.buf.pop();
                self.error = None;
            }
            "space" if !ctrl && !alt => {
                if self.buf.chars().count() < NAME_LIMIT {
                    self.buf.push('-');
                    self.error = None;
                }
            }
            _ if !ctrl && !alt => {
                if let Some(ch) = key_char {
                    for c in ch.chars().filter(|c| !c.is_control()) {
                        if self.buf.chars().count() < NAME_LIMIT {
                            self.buf.push(c);
                        }
                    }
                    self.error = None;
                }
            }
            _ => {}
        }
        WorktreeInputOutcome::Continue
    }
}

impl ArvineView {
    /// Opens the menu with the name prompt beside it.
    pub(super) fn begin_new_worktree(&mut self, cx: &mut Context<Self>) {
        self.show_menu = true;
        self.show_review_flyout = false;
        self.worktree_input = Some(WorktreeInput::default());
        self.worktree_status = None;
        cx.notify();
    }

    pub(super) fn worktree_input_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A prompt that is off screen must not swallow keys.
        if !self.show_menu {
            self.worktree_input = None;
        }
        let Some(input) = self.worktree_input.as_mut() else {
            return false;
        };
        let ks = &ev.keystroke;
        match input.key(
            &ks.key,
            ks.key_char.as_deref(),
            ks.modifiers.control,
            ks.modifiers.alt,
        ) {
            WorktreeInputOutcome::Continue => {
                cx.notify();
            }
            WorktreeInputOutcome::Cancel => {
                self.worktree_input = None;
                cx.notify();
            }
            WorktreeInputOutcome::Submit(slug) => {
                // A second Enter must not create it twice, even from a reopened prompt.
                let busy = std::mem::replace(&mut self.worktree_creating, true);
                self.worktree_status = Some(input.submit(&slug, busy).to_string());
                cx.notify();
                if !busy {
                    self.create_worktree_async(slug, window, cx);
                }
            }
        }
        true
    }

    fn create_worktree_async(&mut self, slug: String, window: &mut Window, cx: &mut Context<Self>) {
        let base_cwd = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            super::cwd::active_pane_cwd(&mgr)
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."))
        };
        let bg_mgr = Arc::clone(&self.manager);
        let bg_wake = self.wake.clone();
        let slug_clone = slug.clone();
        cx.spawn_in(window, async move |view, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let alloc = match parse_new_worktree(&slug_clone) {
                        NewWorktree::Head(slug) => allocate_worktree(&base_cwd, slug),
                        NewWorktree::From(slug, base) => {
                            allocate_worktree_from(&base_cwd, slug, base)
                        }
                        NewWorktree::Existing(branch) => checkout_worktree(&base_cwd, branch),
                    }?;
                    let git = inspect_git(&alloc.path).ok();
                    let wts = list_worktrees(&alloc.path).ok();
                    Ok::<_, String>((alloc, git, wts))
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.worktree_creating = false;
                match res {
                    Ok((alloc, git, wts)) => {
                        let name = alloc
                            .branch
                            .as_deref()
                            .map(|b| b.strip_prefix("arvine/").unwrap_or(b).to_string())
                            .unwrap_or_else(|| sanitize_slug(&slug));
                        let mut mgr = bg_mgr.lock().unwrap_or_else(|e| e.into_inner());
                        let (ws_id, _) = mgr.create_workspace(name, alloc.path.clone());
                        if let Some(ws) = mgr.workspace_mut(ws_id) {
                            ws.worktree_branch = alloc.branch;
                        }
                        if let Some(g) = git {
                            mgr.set_workspace_git(ws_id, &alloc.path, g);
                        }
                        if let Some(w) = wts {
                            mgr.set_workspace_worktrees(ws_id, &alloc.path, w);
                        }
                        drop(mgr);
                        this.worktree_status = None;
                        // Only the prompt that asked for this one closes.
                        if this
                            .worktree_input
                            .as_ref()
                            .is_some_and(|i| i.finished_by(&slug))
                        {
                            this.worktree_input = None;
                            this.show_menu = false;
                        }
                        this.poll_dirty_events();
                        bg_wake.notify();
                    }
                    Err(err) => {
                        this.worktree_status = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_or_switch_worktree(
        &mut self,
        wt: WorktreeInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target_canon = std::fs::canonicalize(&wt.path).unwrap_or_else(|_| wt.path.clone());
        let existing_id = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.workspaces()
                .iter()
                .find(|w| {
                    std::fs::canonicalize(&w.cwd).unwrap_or_else(|_| w.cwd.clone()) == target_canon
                })
                .map(|w| w.id)
        };
        self.wiring.tab.leave();
        if let Some(ws_id) = existing_id {
            let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            let _ = mgr.select_workspace(ws_id);
            drop(mgr);
        } else {
            let name = wt
                .branch
                .as_deref()
                .map(|b| b.strip_prefix("arvine/").unwrap_or(b).to_string())
                .or_else(|| {
                    wt.path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "worktree".to_string());
            let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            let (ws_id, _) = mgr.create_workspace(name, wt.path.clone());
            if let Some(ws) = mgr.workspace_mut(ws_id) {
                ws.worktree_branch = wt.branch.clone();
            }
            if let Ok(git) = inspect_git(&wt.path) {
                mgr.set_workspace_git(ws_id, &wt.path, git);
            }
            drop(mgr);
            self.poll_dirty_events();
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Panes inside `target` hold directory handles that block removal on Windows, so they are
    /// closed first; the user confirms when any of them still has a live process.
    fn remove_worktree_entry(
        &mut self,
        target: PathBuf,
        main: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panes = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            panes_inside(&mgr, &target)
        };
        let running = {
            let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
            panes
                .iter()
                .filter(|(_, p)| ptys.get(p).is_some_and(|s| s.exit_code().is_none()))
                .count()
        };
        if running == 0 {
            self.close_panes_and_remove(target, main, window, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Close {running} running pane(s) and remove this worktree?"),
            Some(&target.to_string_lossy()),
            &["Close and remove", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            if answer.await == Ok(0) {
                let _ = view.update_in(cx, |this, window, cx| {
                    this.close_panes_and_remove(target, main, window, cx);
                });
            }
        })
        .detach();
    }

    /// Asks git's refusal conditions first: a refused removal must not cost any pane.
    fn close_panes_and_remove(
        &mut self,
        target: PathBuf,
        main: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.worktree_status = Some("Removing worktree...".to_string());
        cx.notify();
        cx.spawn_in(window, async move |view, cx| {
            let (root, path) = (main.clone(), target.clone());
            let check = cx
                .background_executor()
                .spawn(async move { check_removal(&root, &path) })
                .await;
            let _ = view.update_in(cx, |this, window, cx| match check {
                Ok(()) => this.close_checked_panes_and_remove(target, main, window, cx),
                Err(err) => {
                    this.worktree_status = Some(err);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn close_checked_panes_and_remove(
        &mut self,
        target: PathBuf,
        main: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Looked up again: panes may have changed while the prompt was open.
        let panes = {
            let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            let panes = panes_inside(&mgr, &target);
            let total: usize = mgr.workspaces().iter().map(|w| w.panes.len()).sum();
            // Closing every pane would leave the window with no workspace.
            if total > 0 && panes.len() == total {
                mgr.create_workspace("main".to_string(), main.clone());
            }
            panes
        };
        // git cannot run inside a folder that is gone.
        let cwd = if target.is_dir() {
            target.clone()
        } else {
            main
        };
        let closed = !panes.is_empty();
        for (ws, pane) in panes {
            self.close_pane_or_workspace(ws, pane, window, cx);
        }
        self.run_worktree_action(
            move |_| {
                let first = remove_worktree(&cwd, &target, false);
                if first.is_ok() || !closed {
                    return first;
                }
                // Windows releases a killed process's handles a moment later.
                std::thread::sleep(Duration::from_millis(500));
                remove_worktree(&cwd, &target, false)
            },
            cx,
        );
    }

    /// Cached statuses for `worktrees`, starting a background read for stale ones.
    fn worktree_statuses(
        &self,
        worktrees: &[WorktreeInfo],
        cx: &mut Context<Self>,
    ) -> HashMap<PathBuf, Result<WorktreeStatus, String>> {
        let cache = &mut cx.default_global::<StatusCache>().0;
        let mut stale = Vec::new();
        let mut known = HashMap::new();
        for wt in worktrees.iter().filter(|w| !w.bare && !w.prunable) {
            let entry = cache.get_mut(&wt.path);
            if let Some(Some(status)) = entry.as_ref().map(|e| &e.1) {
                known.insert(wt.path.clone(), status.clone());
            }
            match entry {
                Some(e) if e.0.elapsed() < STATUS_TTL => continue,
                Some(e) => e.0 = Instant::now(),
                None => {
                    cache.insert(wt.path.clone(), (Instant::now(), None));
                }
            }
            stale.push(wt.path.clone());
        }
        if !stale.is_empty() {
            cx.spawn(async move |view, cx| {
                let read = cx
                    .background_executor()
                    .spawn(async move {
                        stale
                            .into_iter()
                            .map(|p| (worktree_status(&p), p))
                            .collect::<Vec<_>>()
                    })
                    .await;
                let _ = view.update(cx, |_, cx| {
                    let cache = &mut cx.default_global::<StatusCache>().0;
                    for (status, path) in read {
                        cache.insert(path, (Instant::now(), Some(status)));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        known
    }

    /// Run a git worktree command in the background, then show the new list or git's error.
    fn run_worktree_action(
        &mut self,
        action: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let target = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
                .and_then(|id| mgr.workspace(id).map(|ws| (id, ws.cwd.clone())))
        };
        let Some((ws_id, cwd)) = target else {
            self.worktree_status = None;
            return;
        };
        let from = cwd.clone();
        cx.spawn(async move |view, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    // The action may remove `cwd`, so find where to list from first.
                    let root = primary_repo_root(&cwd).unwrap_or_else(|| cwd.clone());
                    action(&cwd)?;
                    list_worktrees(&root)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                match res {
                    Ok(wts) => {
                        let mut mgr = this.manager.lock().unwrap_or_else(|e| e.into_inner());
                        this.git_gen.fetch_add(1, Ordering::SeqCst);
                        mgr.set_workspace_worktrees(ws_id, &from, wts);
                        drop(mgr);
                        this.worktree_status = None;
                        this.wake.notify();
                    }
                    Err(err) => this.worktree_status = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Name prompt and result line, beside the menu's worktree row.
    pub(super) fn render_worktree_flyout(&self) -> gpui::Div {
        let t = self.theme;
        let input = self.worktree_input.clone().unwrap_or_default();
        let preview = match parse_new_worktree(input.buf.trim()) {
            NewWorktree::Head("") => "name, name:base or :branch".to_string(),
            NewWorktree::Head(slug) => format!("arvine/{}", sanitize_slug(slug)),
            NewWorktree::From(slug, base) => format!("arvine/{} from {base}", sanitize_slug(slug)),
            NewWorktree::Existing(branch) => format!("existing {branch}"),
        };
        let flyout = div()
            .id("menu-worktree-flyout")
            .occlude()
            // A click in here must not reach the row, which would reset the prompt.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .ml(Space::md())
            .w(px(260.))
            .p(Space::sm())
            .rounded(Radius::lg())
            .bg(t.bg_dropdown())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .px(Space::xs())
                    .py(px(4.))
                    .rounded(Radius::sm())
                    .bg(t.bg_base())
                    .text_color(t.text_primary())
                    .child(format!("{}█", input.buf)),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(t.text_muted())
                    .child(format!("{preview} · Enter to create, Esc to cancel")),
            )
            .when_some(input.error, |el, err| {
                el.child(div().text_color(t.diff_del()).child(err))
            })
            .when_some(self.worktree_status.clone(), |el, status| {
                el.child(div().text_color(t.warm_orange(0xff)).child(status))
            });
        super::menu::beside_row(flyout)
    }

    pub(super) fn render_worktrees_drawer(
        &self,
        active_ws: Option<&Workspace>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let worktrees = active_ws.map(|w| w.worktrees.clone()).unwrap_or_default();
        let mut statuses = self.worktree_statuses(&worktrees, cx);
        let (open_cwds, mut agents): (Vec<PathBuf>, Vec<Vec<AgentKind>>) = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            (
                mgr.workspaces().iter().map(|w| canon(&w.cwd)).collect(),
                worktrees.iter().map(|w| agents_in(&mgr, &w.path)).collect(),
            )
        };
        let main_path = worktrees
            .iter()
            .find(|w| w.is_main)
            .map(|w| w.path.clone())
            .unwrap_or_default();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(Space::sm())
            .text_xs()
            .when_some(self.worktree_status.as_ref(), |el, status| {
                el.child(
                    div()
                        .px(Space::sm())
                        .py(px(4.))
                        .rounded(Radius::sm())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.warm_orange(0x88))
                        .text_color(t.warm_orange(0xff))
                        .child(status.clone()),
                )
            })
            .when(worktrees.is_empty(), |el| {
                el.child(
                    div()
                        .p(Space::md())
                        .rounded(Radius::md())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.border())
                        .text_color(t.text_muted())
                        .child("No git worktrees found in this directory."),
                )
            })
            .children(worktrees.into_iter().enumerate().map(|(idx, wt)| {
                let wt_canon = canon(&wt.path);
                let is_open = open_cwds.contains(&wt_canon);
                let label = wt.branch.clone().unwrap_or_else(|| {
                    wt.head
                        .as_deref()
                        .map(|h| h.chars().take(7).collect())
                        .unwrap_or_else(|| "detached".to_string())
                });
                let path_str = wt.path.to_string_lossy().to_string();
                let is_main = wt.is_main;
                let wt_click = wt.clone();
                let wt_rm_path = wt.path.clone();
                let wt_main = main_path.clone();
                let reveal = wt.path.clone();
                let status = statuses.remove(&wt.path).map(|s| match s {
                    Ok(s) => status_text(s),
                    Err(err) => format!("status unavailable: {err}"),
                });
                let status = status.filter(|s| !s.is_empty());
                let badges = agents.get_mut(idx).map(std::mem::take).unwrap_or_default();
                div()
                    .id(("wt-row", idx))
                    .p(Space::sm())
                    .rounded(Radius::md())
                    .bg(if is_open {
                        t.bg_card_active()
                    } else {
                        t.bg_card()
                    })
                    .border_1()
                    .border_color(if is_open {
                        t.border_focus()
                    } else {
                        t.border()
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(t.bg_card_active()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.open_or_switch_worktree(wt_click.clone(), window, cx);
                        }),
                    )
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
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(Space::xs())
                                    .overflow_hidden()
                                    .child(icons::icon(icons::BRANCH, 12., t.icon()))
                                    .child(
                                        div()
                                            .min_w(px(0.))
                                            .truncate()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(t.text_primary())
                                            .child(label),
                                    )
                                    .when(is_main, |el| {
                                        el.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.))
                                                .rounded(Radius::pill())
                                                .bg(t.bg_base())
                                                .text_size(px(10.))
                                                .text_color(t.text_muted())
                                                .child("main"),
                                        )
                                    })
                                    .when(is_open, |el| {
                                        el.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.))
                                                .rounded(Radius::pill())
                                                .bg(t.bg_base())
                                                .text_size(px(10.))
                                                .text_color(t.diff_add())
                                                .child("open"),
                                        )
                                    })
                                    .when(wt.prunable, |el| {
                                        el.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(5.))
                                                .rounded(Radius::pill())
                                                .bg(t.bg_base())
                                                .text_size(px(10.))
                                                .text_color(t.warm_orange(0xff))
                                                .child("prunable"),
                                        )
                                    })
                                    .children(badges.into_iter().map(|a| {
                                        div()
                                            .flex_shrink_0()
                                            .px(px(5.))
                                            .rounded(Radius::pill())
                                            .bg(t.bg_base())
                                            .text_size(px(10.))
                                            .text_color(t.text_secondary())
                                            .child(agent_name(a))
                                    })),
                            )
                            .when_some(status, |el, status| {
                                el.child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.))
                                        .text_color(t.text_secondary())
                                        .child(status),
                                )
                            })
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis_start()
                                    .text_size(px(10.))
                                    .text_color(t.text_muted())
                                    .child(path_str),
                            ),
                    )
                    .child(
                        div()
                            .id(("wt-reveal", idx))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(Radius::sm())
                            .group("wt-reveal")
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_base()))
                            .tooltip(tip(t, "Open in file explorer".to_string()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    crate::opener::show_folder(cx, &reveal);
                                }),
                            )
                            .child(
                                icons::icon(icons::FOLDER_OPEN, 12., t.icon())
                                    .group_hover("wt-reveal", |s| s.text_color(t.text_primary())),
                            ),
                    )
                    .when(!is_main, |el| {
                        el.child(
                            div()
                                .id(("wt-rm", idx))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(Radius::sm())
                                .group("wt-rm")
                                .cursor_pointer()
                                .hover(|s| s.bg(t.bg_base()))
                                .tooltip(tip(t, "Remove worktree".to_string()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.remove_worktree_entry(
                                            wt_rm_path.clone(),
                                            wt_main.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                                )
                                .child(
                                    icons::icon(icons::CLOSE, 12., t.icon())
                                        .group_hover("wt-rm", |s| s.text_color(t.diff_del())),
                                ),
                        )
                    })
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arvine_mux::git::parse_worktree_porcelain;

    #[test]
    fn prompt_text_selects_how_the_worktree_is_created() {
        assert_eq!(parse_new_worktree("fix"), NewWorktree::Head("fix"));
        assert_eq!(parse_new_worktree("fix:"), NewWorktree::Head("fix"));
        assert_eq!(
            parse_new_worktree("fix:origin/dev"),
            NewWorktree::From("fix", "origin/dev")
        );
        assert_eq!(
            parse_new_worktree(":feat/x"),
            NewWorktree::Existing("feat/x")
        );
    }

    #[test]
    fn panes_inside_matches_whole_path_components_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (wt, sibling) = (dir.path().join("wt"), dir.path().join("wt-2"));
        let sub = wt.join("src");
        std::fs::create_dir_all(&sub).expect("mkdir");
        std::fs::create_dir_all(&sibling).expect("mkdir");
        let mut mgr = WorkspaceManager::new();
        let (a, pa) = mgr.create_workspace("a".to_string(), wt.clone());
        let (b, pb) = mgr.create_workspace("b".to_string(), sub);
        mgr.create_workspace("c".to_string(), sibling);
        mgr.create_workspace("d".to_string(), dir.path().to_path_buf());
        let mut found = panes_inside(&mgr, &wt);
        found.sort_unstable();
        assert_eq!(found, vec![(a, pa), (b, pb)]);
    }

    #[test]
    fn agent_badges_go_to_the_deepest_worktree_only() {
        let mut mgr = WorkspaceManager::new();
        let (ws, pane) = mgr.create_workspace("a".to_string(), PathBuf::from("/r/wt"));
        mgr.set_workspace_worktrees(
            ws,
            Path::new("/r/wt"),
            parse_worktree_porcelain("worktree /r\n\nworktree /r/wt\n"),
        );
        if let Some(p) = mgr.workspace_mut(ws).and_then(|w| w.panes.get_mut(&pane)) {
            p.agent = Some(AgentKind::Codex);
        }
        assert_eq!(agents_in(&mgr, Path::new("/r/wt")), vec![AgentKind::Codex]);
        assert!(agents_in(&mgr, Path::new("/r")).is_empty());
    }

    #[test]
    fn status_line_shows_all_four_counts() {
        let status = WorktreeStatus {
            ahead: 2,
            behind: 1,
            insertions: 10,
            deletions: 3,
        };
        assert_eq!(status_text(status), "↑2 ↓1  +10 -3");
    }

    #[test]
    fn status_line_omits_zero_counts() {
        for (ahead, behind, insertions, deletions, want) in [
            (0, 0, 0, 0, ""),
            (2, 0, 0, 0, "↑2"),
            (0, 1, 0, 3, "↓1  -3"),
            (0, 0, 10, 0, "+10"),
        ] {
            let status = WorktreeStatus {
                ahead,
                behind,
                insertions,
                deletions,
            };
            assert_eq!(status_text(status), want);
        }
    }

    #[test]
    fn a_refused_name_is_kept_and_not_closed_by_the_first_creation() {
        let mut first = WorktreeInput {
            buf: "a".to_string(),
            ..Default::default()
        };
        assert_eq!(first.submit("a", false), CREATING);
        assert_eq!(first.submit("a", true), CREATING);
        assert!(first.finished_by("a"));

        let mut reopened = WorktreeInput {
            buf: "b".to_string(),
            ..Default::default()
        };
        assert_eq!(reopened.submit("b", true), BUSY);
        assert_eq!(reopened.buf, "b");
        assert!(!reopened.finished_by("a"));

        // Retyping the first name in a new prompt does not make it that prompt's creation.
        reopened.buf = "a".to_string();
        assert_eq!(reopened.submit("a", true), BUSY);
        assert!(!reopened.finished_by("a"));
    }

    #[test]
    fn a_prompt_that_never_submitted_is_not_closed_by_a_creation() {
        let untouched = WorktreeInput::default();
        let typed = WorktreeInput {
            buf: "a".to_string(),
            ..Default::default()
        };
        assert!(!untouched.finished_by(""));
        assert!(!typed.finished_by("a"));
    }

    #[test]
    fn worktree_input_handles_typing_submit_and_cancel() {
        let mut inp = WorktreeInput::default();
        assert_eq!(
            inp.key("enter", None, false, false),
            WorktreeInputOutcome::Continue
        );
        assert!(inp.error.is_some());

        inp.key("f", Some("f"), false, false);
        inp.key("o", Some("o"), false, false);
        inp.key("o", Some("o"), false, false);
        inp.key("space", None, false, false);
        inp.key("1", Some("1"), false, false);
        assert_eq!(inp.buf, "foo-1");

        assert_eq!(
            inp.key("enter", None, false, false),
            WorktreeInputOutcome::Submit("foo-1".to_string())
        );
        assert_eq!(
            inp.key("escape", None, false, false),
            WorktreeInputOutcome::Cancel
        );
    }
}
