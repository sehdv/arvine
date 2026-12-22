//! Worktree Manager drawer: list, create, switch, remove, and prune git worktrees.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arvine_mux::git::{
    allocate_worktree, allocate_worktree_from, check_removable, checkout_worktree, inspect_git,
    list_worktrees, primary_repo_root, prune_worktrees, remove_worktree, sanitize_slug,
    worktree_status, WorktreeInfo, WorktreeStatus,
};
use arvine_mux::workspace::{AgentKind, PaneId, Workspace, WorkspaceId, WorkspaceManager};
use gpui::{div, prelude::*, px, Context, KeyDownEvent, MouseButton, PromptLevel, Window};

use super::overview::{overview_visible, OverviewMode, OverviewPage};
use super::tooltips::tip;
use super::ArvineView;
use crate::opener::open_in_ide;
use crate::theme::{warm_orange, Radius, Space};

const NAME_LIMIT: usize = 100;
const STATUS_TTL: Duration = Duration::from_secs(5);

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

fn status_text(s: WorktreeStatus) -> String {
    format!(
        "↑{} ↓{}  +{} -{}",
        s.ahead, s.behind, s.insertions, s.deletions
    )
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
}

impl WorktreeInput {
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
    pub(super) fn begin_new_worktree(&mut self, cx: &mut Context<Self>) {
        self.overview_mode = OverviewMode::Hidden;
        self.overview_hover = true;
        self.overview_pinned = true;
        self.overview_page = OverviewPage::Worktrees;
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
        if !overview_visible(self.overview_mode, self.overview_hover)
            || self.overview_page != OverviewPage::Worktrees
        {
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
                self.worktree_input = None;
                self.worktree_status = Some("Creating worktree...".to_string());
                cx.notify();
                self.create_worktree_async(slug, window, cx);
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
                            mgr.set_workspace_git(ws_id, g);
                        }
                        if let Some(w) = wts {
                            mgr.set_workspace_worktrees(ws_id, w);
                        }
                        drop(mgr);
                        this.worktree_status = None;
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
                mgr.set_workspace_git(ws_id, git);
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
            let path = target.clone();
            let check = cx
                .background_executor()
                .spawn(async move { check_removable(&path) })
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
                mgr.create_workspace("main".to_string(), main);
            }
            panes
        };
        let closed = !panes.is_empty();
        for (ws, pane) in panes {
            self.close_pane_or_workspace(ws, pane, window, cx);
        }
        self.run_worktree_action(
            move |_| {
                let first = remove_worktree(&target, &target, false);
                if first.is_ok() || !closed {
                    return first;
                }
                // Windows releases a killed process's handles a moment later.
                std::thread::sleep(Duration::from_millis(500));
                remove_worktree(&target, &target, false)
            },
            cx,
        );
    }

    fn open_worktree_in_ide(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let res = open_in_ide(self.theme.preferred_editor, &path, ".", 1, 1);
        self.worktree_status = res.err();
        cx.notify();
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

    fn prune_worktrees_action(&mut self, cx: &mut Context<Self>) {
        self.worktree_status = Some("Pruning worktrees...".to_string());
        self.run_worktree_action(|cwd| prune_worktrees(cwd).map(drop), cx);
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
                        mgr.set_workspace_worktrees(ws_id, wts);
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
            .id("worktrees-scroll")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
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
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .text_color(t.text_primary())
                            .child("⎇ Git Worktrees"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .child(
                                div()
                                    .id("wt-prune-btn")
                                    .px(px(7.))
                                    .py(px(2.))
                                    .rounded(Radius::sm())
                                    .bg(t.bg_card())
                                    .border_1()
                                    .border_color(t.border())
                                    .text_color(t.text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.bg_card_active()))
                                    .tooltip(tip(t, "Prune stale worktrees".to_string()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.prune_worktrees_action(cx);
                                        }),
                                    )
                                    .child("Prune"),
                            )
                            .child(
                                div()
                                    .id("wt-new-btn")
                                    .px(px(7.))
                                    .py(px(2.))
                                    .rounded(Radius::sm())
                                    .bg(t.bg_card_active())
                                    .border_1()
                                    .border_color(t.border_focus())
                                    .text_color(t.text_primary())
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.begin_new_worktree(cx);
                                        }),
                                    )
                                    .child("+ New"),
                            ),
                    ),
            )
            .when_some(self.worktree_input.as_ref(), |el, input| {
                let preview = match parse_new_worktree(input.buf.trim()) {
                    NewWorktree::Head("") => "name, name:base or :branch".to_string(),
                    NewWorktree::Head(slug) => format!("arvine/{}", sanitize_slug(slug)),
                    NewWorktree::From(slug, base) => {
                        format!("arvine/{} from {base}", sanitize_slug(slug))
                    }
                    NewWorktree::Existing(branch) => format!("existing {branch}"),
                };
                el.child(
                    div()
                        .p(Space::sm())
                        .rounded(Radius::md())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.border_focus())
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(t.text_muted())
                                .child(format!(
                                    "NEW WORKTREE ({preview}) · Enter to create, Esc to cancel"
                                )),
                        )
                        .child(
                            div()
                                .px(Space::xs())
                                .py(px(4.))
                                .rounded(Radius::sm())
                                .bg(t.bg_base())
                                .font_family("Consolas")
                                .text_color(t.text_primary())
                                .child(format!("{}█", input.buf)),
                        )
                        .when_some(input.error.as_ref(), |box_el, err| {
                            box_el.child(div().text_color(t.diff_del()).child(err.clone()))
                        }),
                )
            })
            .when_some(self.worktree_status.as_ref(), |el, status| {
                el.child(
                    div()
                        .px(Space::sm())
                        .py(px(4.))
                        .rounded(Radius::sm())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(warm_orange(0x88))
                        .text_color(warm_orange(0xff))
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
                let ide_path = wt.path.clone();
                let reveal = wt.path.clone();
                let status = statuses.remove(&wt.path).map(|s| match s {
                    Ok(s) => status_text(s),
                    Err(err) => format!("status unavailable: {err}"),
                });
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
                                    .child(
                                        div()
                                            .font_family("Consolas")
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(t.text_primary())
                                            .child(label),
                                    )
                                    .when(is_main, |el| {
                                        el.child(
                                            div()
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
                                                .px(px(5.))
                                                .rounded(Radius::pill())
                                                .bg(t.bg_base())
                                                .text_size(px(10.))
                                                .text_color(warm_orange(0xff))
                                                .child("prunable"),
                                        )
                                    })
                                    .children(badges.into_iter().map(|a| {
                                        div()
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
                                        .font_family("Consolas")
                                        .text_size(px(10.))
                                        .text_color(t.text_secondary())
                                        .child(status),
                                )
                            })
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(10.))
                                    .text_color(t.text_muted())
                                    .child(path_str),
                            ),
                    )
                    .child(
                        div()
                            .id(("wt-ide", idx))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(Radius::sm())
                            .text_color(t.text_muted())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_base()).text_color(t.text_primary()))
                            .tooltip(tip(t, "Open in editor".to_string()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.open_worktree_in_ide(ide_path.clone(), cx);
                                }),
                            )
                            .child("↗"),
                    )
                    .child(
                        div()
                            .id(("wt-reveal", idx))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(Radius::sm())
                            .text_color(t.text_muted())
                            .cursor_pointer()
                            .hover(|s| s.bg(t.bg_base()).text_color(t.text_primary()))
                            .tooltip(tip(t, "Reveal folder".to_string()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.reveal_path(&reveal);
                                }),
                            )
                            .child("⧉"),
                    )
                    .when(!is_main, |el| {
                        el.child(
                            div()
                                .id(("wt-rm", idx))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(Radius::sm())
                                .text_color(t.text_muted())
                                .cursor_pointer()
                                .hover(|s| s.bg(t.bg_base()).text_color(t.diff_del()))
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
                                .child("✕"),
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
