//! The row of tabs, one per workspace, for the top bar.

use std::cell::Cell;

use arvine_mux::git::GitSummary;
use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, MouseButton, MouseDownEvent, ScrollHandle,
    Stateful,
};

use super::ring::WsStatus;
use super::tooltips::tip;
use super::{icons, ArvineView};
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space, Theme};

/// Pane icons a tab shows before it counts the rest.
const MAX_ICONS: usize = 4;
/// Hover group of one tab: its close button shows with it.
const TAB_GROUP: &str = "tab";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lit {
    Workspace(WorkspaceId),
    Peek,
}

/// What the tab row keeps between frames.
#[derive(Default)]
pub(super) struct TabRow {
    scroll: ScrollHandle,
    /// The lit tab and its place, as last drawn.
    shown: Cell<Option<(Lit, usize)>>,
}

impl TabRow {
    /// The item to scroll into view: only when the lit tab or its place changed.
    fn scroll_target(&self, lit: Option<(Lit, usize)>) -> Option<usize> {
        let before = self.shown.replace(lit);
        lit.filter(|_| before != lit).map(|(_, at)| at)
    }
}

/// The icons of a tab, from whether each pane runs an agent, and how many panes have none.
fn pane_icons(agents: impl Iterator<Item = bool>) -> (Vec<&'static str>, usize) {
    let mut shown: Vec<_> = agents
        .map(|agent| if agent { icons::AGENT } else { icons::TERMINAL })
        .collect();
    let more = shown.len().saturating_sub(MAX_ICONS);
    shown.truncate(MAX_ICONS);
    (shown, more)
}

/// The branch git last reported, else the one the workspace's worktree was made for.
fn tab_branch<'a>(git: Option<&'a GitSummary>, worktree: Option<&'a str>) -> Option<&'a str> {
    git.and_then(|g| g.branch.as_deref()).or(worktree)
}

fn tab_tip(name: &str, branch: Option<&str>, status: WsStatus) -> String {
    let mut tip = name.to_string();
    for part in [branch, status.label()].into_iter().flatten() {
        tip.push_str(" · ");
        tip.push_str(part);
    }
    tip
}

/// A tab's least width: 84 px, or more where its icons and counts would be cut off or leave no
/// start of the name. `extra` is the width of what follows the icons before the name.
fn min_width(icons: usize, extra: f32) -> f32 {
    // Padding, close button and gap, 24 px of name; each icon with its gap.
    (60. + 16. * icons as f32 + extra).max(84.)
}

/// The frame of a tab.
fn tab(t: Theme, lit: bool, min: f32) -> Div {
    div()
        .group(TAB_GROUP)
        .h(px(26.))
        .min_w(px(min))
        .max_w(px(220.))
        .px(Space::sm())
        .flex()
        .items_center()
        .gap(Space::xs())
        .rounded(Radius::md())
        .text_xs()
        .cursor_pointer()
        .map(|el| {
            if lit {
                el.bg(t.bg_card_active()).text_color(t.text_primary())
            } else {
                el.text_color(t.text_secondary())
                    .hover(|s| s.bg(t.bg_card()))
            }
        })
}

/// The left part of a tab, which gives way when the tab shrinks.
fn tab_body() -> Div {
    div()
        .flex_auto()
        .min_w(px(0.))
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(Space::xs())
}

/// A tab's close button. Its space is always taken; unless the tab is lit it shows on hover.
fn close_button(t: Theme, lit: bool) -> Div {
    div()
        .size(px(16.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(Radius::sm())
        .cursor_pointer()
        .when(!lit, |el| {
            el.invisible().group_hover(TAB_GROUP, |s| s.visible())
        })
        .child(icons::icon(icons::CLOSE, 12., t.icon()))
}

impl ArvineView {
    /// One tab per workspace and Code Peek's while it is listed, then the new tab button.
    pub(super) fn render_tabs(
        &self,
        workspaces: &[Workspace],
        lit: Option<WorkspaceId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let in_review = self.workspaces_in_review();
        let at = if self.wiring.tab.shown() {
            Some((Lit::Peek, workspaces.len()))
        } else {
            lit.and_then(|id| {
                let at = workspaces.iter().position(|ws| ws.id == id)?;
                Some((Lit::Workspace(id), at))
            })
        };
        if let Some(item) = self.tab_row.scroll_target(at) {
            self.tab_row.scroll.scroll_to_item(item);
        }
        div()
            .min_w(px(0.))
            .flex()
            .items_center()
            .gap(Space::xs())
            .child(
                div()
                    .id("tab-scroll")
                    .min_w(px(0.))
                    .overflow_x_scroll()
                    .track_scroll(&self.tab_row.scroll)
                    .flex()
                    .items_center()
                    .gap(Space::xs())
                    .children(workspaces.iter().map(|ws| {
                        let is_lit = lit == Some(ws.id);
                        self.render_tab(ws, is_lit, self.status_of(ws, &in_review), cx)
                    }))
                    .children(self.render_peek_tab(cx)),
            )
            .child(
                div()
                    .id("tab-new")
                    .size(px(26.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(Radius::md())
                    .cursor_pointer()
                    .hover(|s| s.bg(t.bg_card_active()))
                    .tooltip(tip(
                        t,
                        crate::shortcuts::tip("New tab", Some(AppShortcut::NewWorkspace)),
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.spawn_new_workspace(window, cx)),
                    )
                    .child(icons::icon(icons::PLUS, 12., t.icon())),
            )
            .into_any_element()
    }

    fn render_tab(
        &self,
        ws: &Workspace,
        lit: bool,
        status: WsStatus,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let ws_id = ws.id;
        let ws_name = ws.name.clone();
        let (pane_icons, more) = pane_icons(ws.panes.values().map(|p| p.agent.is_some()));
        let icon_color = if lit { t.icon() } else { t.text_muted() };
        let editing = matches!(&self.rename_edit, Some(e) if e.ws == ws_id);
        let label = self.sidebar_label(ws_id, &ws.name);
        let branch = tab_branch(ws.git.as_ref(), ws.worktree_branch.as_deref());
        let count = if more > 0 { 24. } else { 0. };
        let dot = if status.color(t).is_some() { 10. } else { 0. };
        tab(t, lit, min_width(pane_icons.len(), count + dot))
            .id(("tab", ws_id))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    let mut mgr = this.manager.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = mgr.select_workspace(ws_id);
                    drop(mgr);
                    this.wiring.tab.leave();
                    this.rename_edit = None;
                    if ev.click_count >= 2 {
                        this.begin_rename(ws_id, &ws_name);
                    }
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    this.ask_or_close_workspace_by_id(ws_id, window, cx);
                }),
            )
            .child(
                tab_body()
                    .id(("tab-body", ws_id))
                    .tooltip(tip(t, tab_tip(&ws.name, branch, status)))
                    .children(
                        pane_icons
                            .into_iter()
                            .map(|path| icons::icon(path, 12., icon_color).flex_shrink_0()),
                    )
                    .children((more > 0).then(|| div().flex_shrink_0().child(format!("+{more}"))))
                    .children(
                        status.color(t).map(|color| {
                            div().size(px(6.)).flex_shrink_0().rounded_full().bg(color)
                        }),
                    )
                    .child(div().min_w(px(0.)).map(|el| {
                        if editing {
                            // Right-aligned overflow keeps the caret in view.
                            el.flex()
                                .justify_end()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(div().flex_shrink_0().mr_auto().child(label))
                        } else {
                            el.truncate().child(label)
                        }
                    })),
            )
            .child(
                close_button(t, lit)
                    .id(("tab-close", ws_id))
                    .tooltip(tip(t, "Close tab".to_string()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.ask_or_close_workspace_by_id(ws_id, window, cx);
                        }),
                    ),
            )
    }

    /// Code Peek's tab, while it is listed. It never carries a status dot.
    fn render_peek_tab(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let t = self.theme;
        if !self.wiring.tab.listed {
            return None;
        }
        let lit = self.wiring.tab.shown();
        let pending = Some(self.pending_number()).filter(|n| *n > 0);
        // "12 pending" and its gap.
        let count = if pending.is_some() { 64. } else { 0. };
        let entry = tab(t, lit, min_width(1, count))
            .id("tab-peek")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.open_peek(cx)),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    this.close_peek_tab(cx);
                }),
            )
            .child(
                tab_body()
                    .child(icons::code_peek(12., t).flex_shrink_0())
                    .child(div().min_w(px(0.)).truncate().child("Code Peek"))
                    .children(pending.map(|n| {
                        div()
                            .flex_shrink_0()
                            .text_color(t.text_muted())
                            .child(format!("{n} pending"))
                    })),
            )
            .child(
                close_button(t, lit)
                    .id("tab-peek-close")
                    .tooltip(tip(t, "Close Code Peek".to_string()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_peek_tab(cx);
                        }),
                    ),
            );
        Some(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_icon_per_pane_up_to_four_then_a_count() {
        const A: bool = true;
        const S: bool = false;
        let (a, s) = (icons::AGENT, icons::TERMINAL);
        let cases: [(&[bool], &[&str], usize); 8] = [
            (&[], &[], 0),
            (&[S], &[s], 0),
            (&[A], &[a], 0),
            (&[A, S, S, A], &[a, s, s, a], 0),
            (&[S, A, A, S], &[s, a, a, s], 0),
            (&[A, A, A, A, A], &[a, a, a, a], 1),
            (&[S, S, S, S, A], &[s, s, s, s], 1),
            (&[A, S, A, S, A, S, A, S, A], &[a, s, a, s], 5),
        ];
        for (panes, shown, more) in cases {
            let got = pane_icons(panes.iter().copied());
            assert_eq!(got, (shown.to_vec(), more), "{panes:?}");
        }
    }

    #[test]
    fn every_pane_is_an_icon_or_counted() {
        for n in 0..=40usize {
            for every in 1..=4 {
                let panes: Vec<bool> = (0..n).map(|i| i % every == 0).collect();
                let (shown, more) = pane_icons(panes.iter().copied());
                assert_eq!(
                    (shown.len(), shown.len() + more),
                    (n.min(4), n),
                    "{panes:?}"
                );
                for (path, agent) in shown.iter().zip(&panes) {
                    assert_eq!(*path == icons::AGENT, *agent, "{panes:?}");
                }
            }
        }
    }

    #[test]
    fn a_tab_is_never_too_narrow_for_its_marks() {
        for n in 0..=4usize {
            for extra in [0., 10., 24., 34., 64.] {
                let width = min_width(n, extra);
                // Padding 16, close button 16 and its gap 4, then the marks.
                let marks = 36. + 16. * n as f32 + extra;
                assert!((84. ..=220.).contains(&width), "{n} {extra}: {width}");
                assert!(width >= marks + 24., "{n} {extra}: {width}");
            }
        }
        assert_eq!(min_width(1, 0.), 84.);
    }

    #[test]
    fn tooltip_is_the_name_the_branch_and_the_status() {
        use WsStatus::{Finished, Idle, NeedsInput, Review, Working};
        let long = "a workspace name far wider than any tab — żółć".repeat(3);
        for name in ["api", "", long.as_str()] {
            assert_eq!(tab_tip(name, None, Idle), name);
            for status in [NeedsInput, Review, Finished, Working] {
                let state = status.label().expect("label");
                assert_eq!(tab_tip(name, None, status), format!("{name} · {state}"));
            }
            for branch in ["main", "feat/tab-tooltip", long.as_str()] {
                let tip = tab_tip(name, Some(branch), Idle);
                assert_eq!(tip, format!("{name} · {branch}"));
                for status in [NeedsInput, Review, Finished, Working] {
                    let state = status.label().expect("label");
                    let tip = tab_tip(name, Some(branch), status);
                    assert_eq!(tip, format!("{name} · {branch} · {state}"));
                }
            }
        }
    }

    #[test]
    fn the_branch_is_gits_else_the_worktrees() {
        let git = |branch: Option<&str>| GitSummary {
            branch: branch.map(str::to_string),
            insertions: 0,
            deletions: 0,
            files: Vec::new(),
            unified_diff: String::new(),
        };
        let (on_main, detached) = (git(Some("main")), git(None));
        let cases = [
            (None, None, None),
            (None, Some("made"), Some("made")),
            (Some(&on_main), None, Some("main")),
            (Some(&on_main), Some("made"), Some("main")),
            (Some(&detached), None, None),
            (Some(&detached), Some("made"), Some("made")),
        ];
        for (git, worktree, want) in cases {
            assert_eq!(tab_branch(git, worktree), want, "{git:?} {worktree:?}");
        }
    }

    #[test]
    fn any_change_of_the_lit_tab_scrolls_to_it() {
        let states = [
            None,
            Some((Lit::Workspace(1), 0)),
            Some((Lit::Workspace(1), 1)),
            Some((Lit::Workspace(2), 0)),
            Some((Lit::Workspace(2), 1)),
            Some((Lit::Peek, 0)),
            Some((Lit::Peek, 1)),
        ];
        for before in states {
            for after in states {
                let row = TabRow::default();
                row.scroll_target(before);
                let want = after.filter(|_| after != before).map(|(_, at)| at);
                assert_eq!(row.scroll_target(after), want, "{before:?} -> {after:?}");
                assert_eq!(row.scroll_target(after), None, "{after:?} again");
            }
        }
    }

    /// What is lit, and the item to scroll to.
    type Step = (Option<(Lit, usize)>, Option<usize>);

    #[test]
    fn scrolls_only_when_the_lit_tab_or_its_place_changes() {
        let tab = |id, at| Some((Lit::Workspace(id), at));
        let peek = |at| Some((Lit::Peek, at));
        let runs: [&[Step]; 7] = [
            // First show, then drawn again (a hand scroll in between is left alone).
            &[(tab(1, 3), Some(3)), (tab(1, 3), None), (tab(1, 3), None)],
            // Another tab, and back.
            &[
                (tab(1, 0), Some(0)),
                (tab(2, 1), Some(1)),
                (tab(1, 0), Some(0)),
            ],
            // The lit tab moved.
            &[(tab(1, 0), Some(0)), (tab(1, 2), Some(2))],
            // A tab before it closed; one after it closing changes nothing.
            &[
                (tab(2, 1), Some(1)),
                (tab(2, 0), Some(0)),
                (tab(2, 0), None),
            ],
            // The lit tab closed and its neighbour took its place.
            &[(tab(1, 1), Some(1)), (tab(2, 1), Some(1))],
            // Nothing lit, then lit again.
            &[
                (None, None),
                (tab(1, 0), Some(0)),
                (None, None),
                (tab(1, 0), Some(0)),
            ],
            // Code Peek sits after the workspaces and follows their count.
            &[
                (peek(2), Some(2)),
                (peek(2), None),
                (peek(3), Some(3)),
                (tab(1, 0), Some(0)),
            ],
        ];
        for (run, steps) in runs.iter().enumerate() {
            let row = TabRow::default();
            for (step, (lit, want)) in steps.iter().enumerate() {
                assert_eq!(row.scroll_target(*lit), *want, "run {run} step {step}");
            }
        }
    }
}