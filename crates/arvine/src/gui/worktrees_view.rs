//! Worktree Manager drawer: list, create, switch, remove, and prune git worktrees.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use arvine_mux::git::{
    allocate_worktree, inspect_git, list_worktrees, primary_repo_root, prune_worktrees,
    remove_worktree, sanitize_slug, WorktreeInfo,
};
use arvine_mux::workspace::Workspace;
use gpui::{div, prelude::*, px, Context, KeyDownEvent, MouseButton, Window};

use super::overview::{overview_visible, OverviewMode, OverviewPage};
use super::tooltips::tip;
use super::ArvineView;
use crate::theme::{warm_orange, Radius, Space};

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
                if self.buf.chars().count() < 48 {
                    self.buf.push('-');
                    self.error = None;
                }
            }
            _ if !ctrl && !alt => {
                if let Some(ch) = key_char {
                    for c in ch.chars().filter(|c| !c.is_control()) {
                        if self.buf.chars().count() < 48 {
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
                self.worktree_status = Some(format!("Creating arvine/{}...", sanitize_slug(&slug)));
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
                    let alloc = allocate_worktree(&base_cwd, &slug_clone)?;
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

    fn remove_worktree_entry(&mut self, target: PathBuf, cx: &mut Context<Self>) {
        self.worktree_status = Some("Removing worktree...".to_string());
        self.run_worktree_action(move |cwd| remove_worktree(cwd, &target, false), cx);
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
        let open_cwds: Vec<PathBuf> = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.workspaces()
                .iter()
                .map(|w| std::fs::canonicalize(&w.cwd).unwrap_or_else(|_| w.cwd.clone()))
                .collect()
        };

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
                let preview = if input.buf.trim().is_empty() {
                    "arvine/<name>".to_string()
                } else {
                    format!("arvine/{}", sanitize_slug(&input.buf))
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
                let wt_canon = std::fs::canonicalize(&wt.path).unwrap_or_else(|_| wt.path.clone());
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
                                    }),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(10.))
                                    .text_color(t.text_muted())
                                    .child(path_str),
                            ),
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
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.remove_worktree_entry(wt_rm_path.clone(), cx);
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
