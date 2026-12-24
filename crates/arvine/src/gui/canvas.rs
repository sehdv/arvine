//! Canvas chrome: image paste, agent breakdown, column pagination, focus scrolling.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use arvine_mux::workspace::{AgentKind, PaneId, Workspace, WorkspaceId};
use gpui::{
    canvas, div, point, prelude::*, px, AnyElement, Context, Div, Image, MouseButton, Pixels,
    Point, ScrollHandle, Window,
};

use super::ArvineView;
use crate::paste_image::{quote_path, save_png};
use crate::theme::Radius;

/// Painted frames a focused pane is waited for before giving up.
const MAX_TRIES: u8 = 3;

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
    pending: Option<Pending>,
    /// The focused pane's `(id, left, width)` on the canvas, as the last frame painted it.
    painted: Rc<Cell<Option<(PaneId, f32, f32)>>>,
}

/// A focus move whose pane has not been scrolled to yet.
#[derive(Clone, Copy)]
struct Pending {
    /// Where on the canvas the pointer was, if it had just moved there.
    under: Option<f32>,
    tries: u8,
}

#[derive(Debug, PartialEq)]
enum Step {
    Wait,
    Scroll(f32),
    Done,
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

/// What to do about a focus move, given the pane's painted `(left, width)`.
fn step(painted: Option<(f32, f32)>, view: f32, scrolled: f32, pending: Pending) -> Step {
    let Some((left, width)) = painted.filter(|_| view > 0.0) else {
        return if pending.tries < MAX_TRIES {
            Step::Wait
        } else {
            Step::Done
        };
    };
    // The pointer moved onto this pane, so the focus followed the mouse: scrolling would
    // move the canvas under the pointer.
    if pending.under.is_some_and(|x| x >= left && x < left + width) {
        return Step::Done;
    }
    let x = reveal(left, width, view, scrolled);
    if x == scrolled {
        Step::Done
    } else {
        Step::Scroll(x)
    }
}

impl ArvineView {
    /// Records where a frame paints the focused pane, header and border included.
    pub(super) fn measured(&self, pid: PaneId, focused: bool, pane: Div) -> AnyElement {
        if !focused {
            return pane.into_any_element();
        }
        let handle = self.canvas_scroll.handle.clone();
        let painted = Rc::clone(&self.canvas_scroll.painted);
        let probe = canvas(
            move |b, _, _| {
                // The handle holds this frame's bounds and offset by now.
                let left = b.origin.x - handle.bounds().origin.x - handle.offset().x;
                painted.set(Some((pid, f32::from(left), f32::from(b.size.width))));
            },
            |_, _, _, _| {},
        );
        // One px out on every side: the pane's border is part of it.
        let probe = probe
            .absolute()
            .top(px(-1.))
            .left(px(-1.))
            .right(px(-1.))
            .bottom(px(-1.));
        pane.relative().child(probe).into_any_element()
    }

    /// Scrolls the focused pane into view, once each time the focus moves, as soon as a frame
    /// has painted it.
    pub(super) fn reveal_focus(&mut self, ws: Option<&Workspace>, window: &Window) {
        let pointer = window.mouse_position();
        let moved = std::mem::replace(&mut self.canvas_scroll.pointer, pointer) != pointer;
        // Taken on every render, so a position is never older than one frame.
        let painted = self.canvas_scroll.painted.take();
        // Code Peek replaces the canvas, which resets the offset: reveal again afterwards.
        let Some(ws) = ws.filter(|_| !self.wiring.tab.shown()) else {
            self.canvas_scroll.seen = None;
            self.canvas_scroll.pending = None;
            return;
        };
        let bounds = self.canvas_scroll.handle.bounds();
        let offset = self.canvas_scroll.handle.offset();
        let seen = Some((ws.id, ws.active_pane, self.zoomed_pane.is_some()));
        if self.canvas_scroll.seen != seen {
            self.canvas_scroll.seen = seen;
            let followed = moved && bounds.contains(&pointer);
            let under = followed.then(|| f32::from(pointer.x - bounds.origin.x - offset.x));
            self.canvas_scroll.pending = Some(Pending { under, tries: 0 });
            // What is painted now predates the move: read the frame this render draws.
            window.request_animation_frame();
            return;
        }
        let Some(pending) = self.canvas_scroll.pending.take() else {
            return;
        };
        let painted = painted
            .filter(|&(id, ..)| id == ws.active_pane)
            .map(|(_, left, width)| (left, width));
        let view = f32::from(bounds.size.width);
        match step(painted, view, -f32::from(offset.x), pending) {
            Step::Wait => {
                let tries = pending.tries + 1;
                self.canvas_scroll.pending = Some(Pending { tries, ..pending });
                window.request_animation_frame();
            }
            Step::Scroll(x) => {
                self.canvas_scroll
                    .handle
                    .set_offset(point(px(-x), offset.y));
                window.request_animation_frame();
            }
            Step::Done => {}
        }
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
    fn focus_move_waits_for_paint_then_scrolls_once() {
        use Step::{Done, Scroll, Wait};
        const LAST: u8 = MAX_TRIES;
        // (painted, view, scrolled, under, tries, expected)
        for (painted, view, scrolled, under, tries, want) in [
            // Not painted yet, or no view yet: ask again, but not for ever.
            (None, 1000.0, 0.0, None, 0, Wait),
            (None, 1000.0, 0.0, None, LAST - 1, Wait),
            (None, 1000.0, 0.0, None, LAST, Done),
            (Some((1149.0, 380.0)), 0.0, 0.0, None, 0, Wait),
            (Some((1149.0, 380.0)), 0.0, 0.0, None, LAST, Done),
            // Painted on the last try still scrolls.
            (
                Some((1200.0, 400.0)),
                1000.0,
                0.0,
                None,
                LAST,
                Scroll(600.0),
            ),
            // Three splits of the newest pane, then the first one again.
            (Some((0.0, 380.0)), 1180.0, 349.0, None, 0, Scroll(0.0)),
            (Some((1149.0, 380.0)), 1180.0, 0.0, None, 0, Scroll(349.0)),
            // An even split, a narrow first child, a narrow second child.
            (Some((503.0, 500.0)), 1003.0, 0.0, None, 0, Done),
            (Some((383.0, 620.0)), 1003.0, 0.0, None, 0, Done),
            (Some((803.0, 380.0)), 1003.0, 0.0, None, 0, Scroll(180.0)),
            // Stacked panes span the whole column.
            (Some((0.0, 1003.0)), 1003.0, 0.0, None, 0, Done),
            // A full-width line makes the canvas wider than the pane minimums add up to.
            (Some((1329.0, 380.0)), 1180.0, 0.0, None, 0, Scroll(529.0)),
            // The focus followed the pointer onto the pane, or the pointer is elsewhere.
            (Some((803.0, 380.0)), 1003.0, 0.0, Some(803.0), 0, Done),
            (Some((803.0, 380.0)), 1003.0, 0.0, Some(1002.0), 0, Done),
            (
                Some((803.0, 380.0)),
                1003.0,
                0.0,
                Some(802.0),
                0,
                Scroll(180.0),
            ),
            (
                Some((803.0, 380.0)),
                1003.0,
                0.0,
                Some(1183.0),
                0,
                Scroll(180.0),
            ),
        ] {
            let got = step(painted, view, scrolled, Pending { under, tries });
            assert_eq!(got, want, "{painted:?} {view} {scrolled} {under:?} {tries}");
        }
    }
}
