//! The row of tabs, one per workspace, for the top bar.

use std::cell::Cell;
use std::f32::consts::PI;

use arvine_mux::git::GitSummary;
use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, radians, size,
    AnyElement, Bounds, Context, Div, MouseButton, MouseDownEvent, Pixels, Rgba, ScrollHandle,
    Stateful, TransformationMatrix,
};

use super::ring::WsStatus;
use super::tooltips::tip;
use super::{icons, ArvineView};
use crate::terminal_input::AppShortcut;
use crate::theme::{Radius, Space, Theme};

/// Width of the fade over an edge of the row that hides tabs, and of the chevron on it.
const FADE: f32 = 12.;
/// How far a layout may be off by rounding.
const SLACK: f32 = 0.5;
/// Hover group of one tab: its close button shows with it.
const TAB_GROUP: &str = "tab";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lit {
    Workspace(WorkspaceId),
    Peek,
}

/// A press that closes a tab uses up its whole click: the row has moved under the pointer, so the
/// further presses of a double or triple click would hit something else. Every press of the row
/// asks this first.
#[derive(Default)]
struct ClosingClick {
    used_up: bool,
}

impl ClosingClick {
    /// Whether a press may act. `closes`: it closes a tab or asks to.
    fn press(&mut self, click_count: usize, closes: bool) -> bool {
        let may = click_count <= 1 || !self.used_up;
        if may {
            self.used_up = closes;
        }
        may
    }
}

/// What the tab row keeps between frames.
#[derive(Default)]
pub(super) struct TabRow {
    scroll: ScrollHandle,
    click: ClosingClick,
    /// The lit tab and its place, as last drawn.
    shown: Cell<Option<(Lit, usize)>>,
}

impl TabRow {
    /// The item to scroll into view: when the lit tab or its place changed, or when it was in
    /// view as last laid out, so that it stays there. A row scrolled away from it is left alone.
    fn scroll_target(&self, lit: Option<(Lit, usize)>, seen: bool) -> Option<usize> {
        let before = self.shown.replace(lit);
        lit.filter(|_| seen || before != lit).map(|(_, at)| at)
    }

    /// Whether the item at `at` was in view, as last laid out and scrolled since.
    fn seen(&self, at: usize) -> bool {
        let view = self.scroll.bounds();
        let offset = self.scroll.offset().x;
        self.scroll.bounds_for_item(at).is_some_and(|tab| {
            in_view(
                (f32::from(view.left()), f32::from(view.right())),
                (
                    f32::from(tab.left() + offset),
                    f32::from(tab.right() + offset),
                ),
            )
        })
    }
}

/// Whether nothing of a tab is cut off, both given as left and right edges. A tab wider than the
/// row is in view when both start together.
fn in_view(view: (f32, f32), tab: (f32, f32)) -> bool {
    let width = view.1 - view.0;
    let right = tab.1.min(tab.0 + width);
    width > 0. && tab.0 >= view.0 - SLACK && right <= view.1 + SLACK
}

/// Whether tabs are hidden to the left and to the right, from the row's offset (zero or less) and
/// the farthest it scrolls.
fn hidden(offset: f32, max: f32) -> (bool, bool) {
    (-offset > SLACK, max + offset > SLACK)
}

/// Where the chevron of an edge goes. Its lines stay in the middle third, within a tab's padding,
/// so a tab that ends at the edge keeps its close button and status dot clear.
fn edge_mark(row: Bounds<Pixels>, right: bool) -> Bounds<Pixels> {
    let x = if right {
        row.right() - px(FADE)
    } else {
        row.left()
    };
    let y = row.center().y - px(FADE / 2.);
    Bounds::new(point(x, y), size(px(FADE), px(FADE)))
}

/// Fades the edges of the row that hide tabs and marks them with a chevron, as the fade alone does
/// not show over empty space. It is painted after the row's layout, so it is never a frame behind,
/// and it takes no clicks.
fn edge_fades(t: Theme, scroll: ScrollHandle) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let (left, right) = hidden(
                f32::from(scroll.offset().x),
                f32::from(scroll.max_offset().x),
            );
            // Opaque also over frosted glass, or the tabs would show through.
            let solid = Rgba {
                a: 1.,
                ..t.bg_menubar()
            };
            let clear = Rgba { a: 0., ..solid };
            let strip = size(px(FADE), bounds.size.height);
            let far = point(bounds.right() - px(FADE), bounds.top());
            // 90 degrees runs left to right, 270 right to left.
            for (shown, origin, angle) in [(left, bounds.origin, 90.), (right, far, 270.)] {
                if shown {
                    let fade = linear_gradient(
                        angle,
                        linear_color_stop(solid, 0.),
                        linear_color_stop(clear, 1.),
                    );
                    window.paint_quad(fill(Bounds::new(origin, strip), fade));
                    let at_right = origin == far;
                    let mark = edge_mark(bounds, at_right);
                    // There is no left chevron: the right one, turned half round its centre.
                    let turn = if at_right {
                        TransformationMatrix::unit()
                    } else {
                        let centre = mark.center().scale(window.scale_factor());
                        TransformationMatrix::unit()
                            .translate(centre + centre)
                            .rotate(radians(PI))
                    };
                    let path = icons::CHEVRON_RIGHT.into();
                    let color = t.list_icon().into();
                    // A missing icon leaves the fade; there is nothing to undo.
                    let _ = window.paint_svg(mark, path, None, turn, color, cx);
                }
            }
        },
    )
    .absolute()
    .size_full()
}

/// The icon of a tab, from whether its active pane runs an agent, and how many other panes it has.
fn tab_icon(agent: bool, panes: usize) -> (&'static str, usize) {
    let icon = if agent { icons::AGENT } else { icons::TERMINAL };
    (icon, panes.saturating_sub(1))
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

/// A tab's least width: 84 px, or more where its count would be cut off or leave no start of the
/// name. `extra` is the width of what follows the icon before the name.
fn min_width(extra: f32) -> f32 {
    // Padding, close button and gap, the icon and its gap, 24 px of name.
    (76. + extra).max(84.)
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
        let seen = at.is_some_and(|(_, at)| self.tab_row.seen(at));
        if let Some(item) = self.tab_row.scroll_target(at, seen) {
            self.tab_row.scroll.scroll_to_item(item);
        }
        div()
            .min_w(px(0.))
            .flex()
            .items_center()
            .gap(Space::xs())
            .child(
                div()
                    .relative()
                    .min_w(px(0.))
                    .flex()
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
                    .child(edge_fades(t, self.tab_row.scroll.clone())),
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
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            if this.tab_row.click.press(ev.click_count, false) {
                                this.spawn_new_workspace(window, cx);
                            }
                        }),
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
        let active = ws.panes.get(&ws.active_pane);
        let agent = active.is_some_and(|p| p.agent.is_some());
        let (icon, more) = tab_icon(agent, ws.panes.len());
        let icon_color = if lit { t.icon() } else { t.text_muted() };
        let editing = matches!(&self.rename_edit, Some(e) if e.ws == ws_id);
        let label = self.sidebar_label(ws_id, &ws.name);
        let branch = tab_branch(ws.git.as_ref(), ws.worktree_branch.as_deref());
        let count = if more > 0 { 24. } else { 0. };
        // The dot sits on the icon's corner, so a tab is as wide with it as without.
        let dot = status.color(t).map(|color| {
            div()
                .absolute()
                .top(px(-2.))
                .right(px(-2.))
                .size(px(6.))
                .rounded_full()
                .bg(color)
        });
        tab(t, lit, min_width(count))
            .id(("tab", ws_id))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    if !this.tab_row.click.press(ev.click_count, false) {
                        return;
                    }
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
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    if this.tab_row.click.press(ev.click_count, true) {
                        this.ask_or_close_workspace_by_id(ws_id, window, cx);
                    }
                }),
            )
            .child(
                tab_body()
                    .id(("tab-body", ws_id))
                    .tooltip(tip(t, tab_tip(&ws.name, branch, status)))
                    .child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .child(icons::icon(icon, 12., icon_color))
                            .children(dot),
                    )
                    .children((more > 0).then(|| div().flex_shrink_0().child(format!("+{more}"))))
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
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if this.tab_row.click.press(ev.click_count, true) {
                                this.ask_or_close_workspace_by_id(ws_id, window, cx);
                            }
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
        let entry = tab(t, lit, min_width(count))
            .id("tab-peek")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if this.tab_row.click.press(ev.click_count, false) {
                        this.open_peek(cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if this.tab_row.click.press(ev.click_count, true) {
                        this.close_peek_tab(cx);
                    }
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
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if this.tab_row.click.press(ev.click_count, true) {
                                this.close_peek_tab(cx);
                            }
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
    fn a_tab_shows_its_active_panes_icon_and_counts_the_others() {
        for agent in [true, false] {
            let icon = if agent { icons::AGENT } else { icons::TERMINAL };
            assert_eq!(tab_icon(agent, 0), (icon, 0), "no panes");
            for panes in 1..=40 {
                assert_eq!(tab_icon(agent, panes), (icon, panes - 1), "{agent} {panes}");
            }
        }
    }

    #[test]
    fn a_tab_is_never_too_narrow_for_its_marks() {
        for extra in [0., 24., 34., 64.] {
            let width = min_width(extra);
            // Padding 16, close button 16 and its gap 4, the icon and its gap 16.
            let marks = 52. + extra;
            assert!((84. ..=220.).contains(&width), "{extra}: {width}");
            assert!(width >= marks + 24., "{extra}: {width}");
        }
        assert_eq!(min_width(0.), 84.);
    }

    #[test]
    fn a_tab_is_in_view_only_when_none_of_it_is_cut_off() {
        let view = (100., 300.);
        let cases = [
            ((100., 200.), true),
            ((150., 250.), true),
            ((200., 300.), true),
            // Rounding in the layout does not count as cut off.
            ((99.7, 180.), true),
            ((220., 300.3), true),
            // Cut at an edge, or wholly outside.
            ((90., 190.), false),
            ((250., 350.), false),
            ((0., 90.), false),
            ((310., 400.), false),
            // Wider than the row: in view when they start together.
            ((100., 400.), true),
            ((60., 360.), false),
            ((130., 430.), false),
        ];
        for (tab, want) in cases {
            assert_eq!(in_view(view, tab), want, "{tab:?}");
        }
        // A row that was never drawn shows nothing.
        assert!(!in_view((0., 0.), (0., 0.)));
        assert!(!in_view((0., 0.), (0., 84.)));
    }

    #[test]
    fn a_chevron_sits_on_its_edge_clear_of_what_a_tab_shows_there() {
        for (left, width, height) in [(0., 12., 26.), (8., 84., 26.), (140.5, 900., 30.)] {
            let row = Bounds::new(point(px(left), px(5.)), size(px(width), px(height)));
            for right in [false, true] {
                let mark = edge_mark(row, right);
                assert_eq!(mark.size, size(px(12.), px(12.)));
                assert_eq!(mark.center().y, row.center().y);
                // The chevron's lines: the middle third, measured from the row's edge.
                let (near, far) = if right {
                    let ink = mark.right() - px(4.);
                    (row.right() - ink, row.right() - (mark.left() + px(4.)))
                } else {
                    let ink = mark.left() + px(4.);
                    (ink - row.left(), mark.right() - px(4.) - row.left())
                };
                // Close button and icon start one padding inside a tab that ends at the edge.
                assert!(near >= px(0.) && far <= Space::sm(), "{width} {right}");
            }
        }
    }

    #[test]
    fn an_edge_is_marked_only_when_tabs_are_hidden_past_it() {
        // Offset (zero or less) and the largest scroll, then what is hidden left and right.
        let cases = [
            (0., 0., (false, false)),
            (0., 0.3, (false, false)),
            (0., 200., (false, true)),
            (-0.3, 200., (false, true)),
            (-80., 200., (true, true)),
            (-199.7, 200., (true, false)),
            (-200., 200., (true, false)),
        ];
        for (offset, max, want) in cases {
            assert_eq!(hidden(offset, max), want, "{offset} of {max}");
        }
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
                for seen in [true, false] {
                    let row = TabRow::default();
                    row.scroll_target(before, false);
                    let place = after.map(|(_, at)| at);
                    let want = place.filter(|_| seen || after != before);
                    let got = row.scroll_target(after, seen);
                    assert_eq!(got, want, "{before:?} -> {after:?}, {seen}");
                    // Drawn again: followed while in view, else left alone.
                    assert_eq!(row.scroll_target(after, seen), place.filter(|_| seen));
                }
            }
        }
    }

    /// What is lit, and the item to scroll to.
    type Step = (Option<(Lit, usize)>, Option<usize>);

    #[test]
    fn a_tab_out_of_view_is_scrolled_to_only_when_it_or_its_place_changes() {
        let tab = |id, at| Some((Lit::Workspace(id), at));
        let peek = |at| Some((Lit::Peek, at));
        let runs: [&[Step]; 7] = [
            // First show, then drawn again with the lit tab scrolled away by hand.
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
                let got = row.scroll_target(*lit, false);
                assert_eq!(got, *want, "run {run} step {step}");
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_tab_closing_click.rs"]
mod selfcheck_tab_closing_click;
