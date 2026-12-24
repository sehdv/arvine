//! Canvas chrome: image paste, agent breakdown, column pagination, focus scrolling.

use std::time::Duration;

use arvine_mux::workspace::{AgentKind, PaneId, SplitAxis, SplitNode, Workspace, WorkspaceId};
use gpui::{
    div, point, prelude::*, px, AnyElement, Context, Image, MouseButton, Pixels, Point,
    ScrollHandle, Window,
};

use super::ArvineView;
use crate::paste_image::{quote_path, save_png};
use crate::resize::{min_extent, GAP_PX};
use crate::theme::Radius;

/// A pane counts as streaming for this long after its last output.
pub(super) const STREAMING: Duration = Duration::from_millis(1500);

/// "3 claude · 1 codex"; None when no live pane runs an agent.
pub(super) fn agent_breakdown(ws: &Workspace) -> Option<String> {
    let live = ws.panes.values().filter(|p| p.alive);
    breakdown(&live.filter_map(|p| p.agent).collect::<Vec<_>>())
}

fn breakdown(agents: &[AgentKind]) -> Option<String> {
    let parts: Vec<String> = [
        (AgentKind::Claude, "claude"),
        (AgentKind::Codex, "codex"),
        (AgentKind::Agy, "agy"),
    ]
    .into_iter()
    .filter_map(|(kind, name)| {
        let n = agents.iter().filter(|&&a| a == kind).count();
        (n > 0).then(|| format!("{n} {name}"))
    })
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// `(pages, current page)` for a viewport `view` px wide scrolled `scrolled` of `max` px;
/// None when everything fits.
fn pages(view: f32, max: f32, scrolled: f32) -> Option<(usize, usize)> {
    if view <= 0.0 || max < 1.0 {
        return None;
    }
    // Sub-pixel layout noise must not add a page.
    let count = ((view + max - 1.0) / view).ceil() as usize;
    let current = if scrolled >= max - 1.0 {
        count - 1
    } else {
        ((scrolled / view).round().max(0.0) as usize).min(count - 1)
    };
    Some((count, current))
}

/// The canvas scroll position, and what its last render saw.
#[derive(Default)]
pub(super) struct CanvasScroll {
    pub(super) handle: ScrollHandle,
    /// The focused pane already brought into view, and whether it was zoomed.
    seen: Option<(WorkspaceId, PaneId, bool)>,
    pointer: Point<Pixels>,
}

/// `(left, width)` of `pane`'s column on a canvas `width` px wide, laid out as
/// `render_divided` does; `width` is at least the layout's minimum.
fn column(node: &SplitNode, pane: PaneId, width: f32) -> Option<(f32, f32)> {
    match node {
        SplitNode::Leaf(id) => (*id == pane).then_some((0.0, width)),
        SplitNode::Split {
            axis: SplitAxis::Vertical,
            first,
            second,
            ..
        } => column(first, pane, width).or_else(|| column(second, pane, width)),
        SplitNode::Split {
            ratio,
            first,
            second,
            ..
        } => {
            let r = if ratio.is_finite() {
                ratio.clamp(0.1, 0.9)
            } else {
                0.5
            };
            let avail = width - GAP_PX;
            let min_first = min_extent(first, SplitAxis::Horizontal);
            let min_second = min_extent(second, SplitAxis::Horizontal);
            let a = (avail * r).max(min_first).min(avail - min_second);
            column(first, pane, a).or_else(|| {
                let (left, w) = column(second, pane, avail - a)?;
                Some((a + GAP_PX + left, w))
            })
        }
    }
}

/// The scroll distance that brings a column fully into a view `view` px wide with the least
/// movement; a column wider than the view shows its left edge.
fn reveal(left: f32, width: f32, view: f32, scrolled: f32) -> f32 {
    if view <= 0.0 {
        scrolled
    } else if width >= view {
        left
    } else {
        // Not `clamp`: rounding could put the lower bound a hair past the upper one.
        scrolled.max(left + width - view).min(left)
    }
}

impl ArvineView {
    /// Scrolls the focused pane's column into view, once each time the focus moves.
    pub(super) fn reveal_focus(&mut self, ws: Option<&Workspace>, window: &Window) {
        let pointer = window.mouse_position();
        let moved = std::mem::replace(&mut self.canvas_scroll.pointer, pointer) != pointer;
        // Code Peek replaces the canvas, which resets the offset: reveal again afterwards.
        let Some(ws) = ws.filter(|_| !self.wiring.tab.shown()) else {
            self.canvas_scroll.seen = None;
            return;
        };
        let bounds = self.canvas_scroll.handle.bounds();
        let view = f32::from(bounds.size.width);
        let seen = Some((ws.id, ws.active_pane, self.zoomed_pane.is_some()));
        // No width before the first paint: try again on the next render.
        if view <= 0.0 || self.canvas_scroll.seen == seen {
            return;
        }
        self.canvas_scroll.seen = seen;
        let zoomed = self.zoomed_pane.map(SplitNode::Leaf);
        let layout = zoomed.as_ref().unwrap_or(&ws.layout);
        let width = view.max(min_extent(layout, SplitAxis::Horizontal));
        let Some((left, width)) = column(layout, ws.active_pane, width) else {
            return;
        };
        let offset = self.canvas_scroll.handle.offset();
        let scrolled = -f32::from(offset.x);
        // The pointer moved onto this column, so the focus followed the mouse: scrolling
        // would move the canvas under the pointer.
        let under = f32::from(pointer.x - bounds.left()) + scrolled;
        if moved && bounds.contains(&pointer) && under >= left && under < left + width {
            return;
        }
        let x = reveal(left, width, view, scrolled);
        self.canvas_scroll
            .handle
            .set_offset(point(px(-x), offset.y));
    }

    pub(super) fn workspaces_in_review(&self) -> Vec<WorkspaceId> {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        mgr.reviews().map(|r| r.ws_id).collect()
    }

    pub(super) fn is_streaming(&self, ws: &Workspace) -> bool {
        ws.panes.keys().any(|pid| {
            let at = self.last_activity.get(pid);
            at.is_some_and(|at| at.elapsed() < STREAMING)
        })
    }

    /// Dots over the bottom of the canvas when pane columns overflow it.
    pub(super) fn render_pagination(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let view = f32::from(self.canvas_scroll.handle.bounds().size.width);
        let max = f32::from(self.canvas_scroll.handle.max_offset().x);
        let scrolled = -f32::from(self.canvas_scroll.handle.offset().x);
        let (count, current) = pages(view, max, scrolled)?;
        let dot = |i: usize| {
            let scroll: ScrollHandle = self.canvas_scroll.handle.clone();
            div()
                .id(("canvas-page", i))
                .w(px(if i == current { 18. } else { 8. }))
                .h(px(8.))
                .rounded(Radius::pill())
                .bg(if i == current {
                    t.text_primary()
                } else {
                    t.text_muted()
                })
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        let x = (i as f32 * view).min(max);
                        scroll.set_offset(point(px(-x), scroll.offset().y));
                        cx.notify();
                    }),
                )
        };
        Some(
            div()
                .absolute()
                .bottom(px(4.))
                .left(px(0.))
                .w_full()
                .flex()
                .justify_center()
                .gap(px(6.))
                .children((0..count).map(dot))
                .into_any_element(),
        )
    }

    /// Saves a clipboard image off the UI thread, then types its path into the active pane.
    pub(super) fn paste_image(&mut self, image: Image, cx: &mut Context<Self>) {
        let save = cx
            .background_executor()
            .spawn(async move { save_png(&image, &std::env::temp_dir()) });
        cx.spawn(async move |view, cx| {
            let saved = save.await;
            // Fails only when the window is already gone.
            let _ = view.update(cx, |this, cx| {
                match saved {
                    Ok(path) => {
                        let text = quote_path(&path);
                        this.write_active_pty_each(|s| {
                            crate::paste::paste_bytes(&text, s.bracketed_paste())
                        });
                    }
                    Err(err) => {
                        let mut mgr = this.manager.lock().unwrap_or_else(|e| e.into_inner());
                        let active = mgr.active_workspace_id();
                        let target =
                            active.and_then(|ws| Some((ws, mgr.workspace(ws)?.active_pane)));
                        if let Some((ws, pane)) = target {
                            let title = Some("image paste failed".into());
                            let _ = mgr.notify_pane(ws, pane, title, err.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakdown_counts_each_agent_in_fixed_order() {
        use AgentKind::{Agy, Claude, Codex};
        assert_eq!(breakdown(&[]), None);
        assert_eq!(
            breakdown(&[Codex, Claude, Claude, Claude]).as_deref(),
            Some("3 claude · 1 codex")
        );
        assert_eq!(breakdown(&[Agy]).as_deref(), Some("1 agy"));
    }

    #[test]
    fn pagination_appears_only_on_overflow_and_tracks_scroll() {
        assert_eq!(pages(800.0, 0.0, 0.0), None);
        assert_eq!(pages(0.0, 500.0, 0.0), None);
        assert_eq!(pages(800.0, 400.0, 0.0), Some((2, 0)));
        assert_eq!(pages(800.0, 400.0, 400.0), Some((2, 1)));
        assert_eq!(pages(800.0, 800.4, 0.0), Some((2, 0)));
        assert_eq!(pages(800.0, 1700.0, 800.0), Some((4, 1)));
        assert_eq!(pages(800.0, 1700.0, 1700.0), Some((4, 3)));
    }

    #[test]
    fn reveal_moves_only_as_far_as_the_column_needs() {
        // (left, width, view, scrolled, expected)
        for (left, width, view, scrolled, want) in [
            (0.0, 400.0, 1000.0, 500.0, 0.0),
            (1200.0, 400.0, 1000.0, 0.0, 600.0),
            (600.0, 400.0, 1000.0, 300.0, 300.0),
            (600.0, 400.0, 1000.0, 0.0, 0.0),
            (600.0, 400.0, 1000.0, 600.0, 600.0),
            (800.0, 1200.0, 1000.0, 0.0, 800.0),
            (800.0, 1200.0, 1000.0, 900.0, 800.0),
            (800.0, 0.0, 1000.0, 0.0, 0.0),
            (800.0, 400.0, 0.0, 70.0, 70.0),
        ] {
            let got = reveal(left, width, view, scrolled);
            assert_eq!(got, want, "{left} {width} {view} {scrolled}");
        }
    }

    #[test]
    fn revealed_column_is_in_view_with_the_least_movement() {
        let steps = |n: u16| (0..n).map(|i| f32::from(i) * 190.0);
        for left in steps(9) {
            for width in steps(9) {
                for view in steps(9).skip(1) {
                    for scrolled in steps(12) {
                        let x = reveal(left, width, view, scrolled);
                        let case = format!("{left} {width} {view} {scrolled} -> {x}");
                        if width > view {
                            assert_eq!(x, left, "{case}");
                            continue;
                        }
                        let seen = |x: f32| x <= left && left + width <= x + view;
                        assert!(seen(x), "{case}");
                        let toward = x + (scrolled - x).clamp(-1.0, 1.0);
                        assert!(x == scrolled || !seen(toward), "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn columns_follow_the_split_tree() {
        use SplitNode::Leaf;
        let split = |axis, ratio, a, b| SplitNode::Split {
            axis,
            ratio,
            first: Box::new(a),
            second: Box::new(b),
        };
        let h = |ratio, a, b| split(SplitAxis::Horizontal, ratio, a, b);
        // Three splits of the newest pane at 1180 px: the last column starts past the window.
        let deep = h(0.5, Leaf(1), h(0.5, Leaf(2), h(0.5, Leaf(3), Leaf(4))));
        let width = min_extent(&deep, SplitAxis::Horizontal);
        assert_eq!(column(&deep, 1, width), Some((0.0, 380.0)));
        assert_eq!(column(&deep, 4, width), Some((1149.0, 380.0)));
        let even = h(0.5, Leaf(1), Leaf(2));
        assert_eq!(column(&even, 2, 1003.0), Some((503.0, 500.0)));
        let narrow_first = h(0.1, Leaf(1), Leaf(2));
        assert_eq!(column(&narrow_first, 2, 1003.0), Some((383.0, 620.0)));
        let narrow_second = h(f32::NAN, Leaf(1), h(0.9, Leaf(2), Leaf(3)));
        assert_eq!(column(&narrow_second, 3, 1183.0), Some((803.0, 380.0)));
        let stacked = split(SplitAxis::Vertical, 0.5, Leaf(1), h(0.5, Leaf(2), Leaf(3)));
        assert_eq!(column(&stacked, 1, 1003.0), Some((0.0, 1003.0)));
        assert_eq!(column(&stacked, 3, 1003.0), Some((503.0, 500.0)));
        assert_eq!(column(&stacked, 9, 1003.0), None);
    }
}
