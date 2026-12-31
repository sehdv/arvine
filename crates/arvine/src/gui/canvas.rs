//! Canvas chrome: image paste, agent breakdown, column pagination, focus scrolling.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use arvine_mux::workspace::{AgentKind, PaneId, Workspace, WorkspaceId};
use gpui::{
    canvas, div, point, prelude::*, px, AnyElement, Context, DispatchPhase, Div, Hitbox,
    HitboxBehavior, Image, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, ScrollHandle,
    Window,
};

use super::ArvineView;
use crate::paste_image::{quote_path, save_png};
use crate::theme::Radius;

/// Painted frames a focused pane is waited for before giving up.
const MAX_TRIES: u8 = 3;

/// A pointer that moved further than this between press and release dragged.
const CLICK_SLOP: f32 = 4.0;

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
    /// The pane the mouse moved the focus to since the last render.
    pub(super) hovered: Option<PaneId>,
    /// A pane was asked to be brought into view since the last render.
    asked: bool,
    /// Frames waited for the pane of a focus move that has not been scrolled to yet.
    pending: Option<u8>,
    /// The focused pane as the last frame painted it.
    painted: Rc<Cell<Option<(PaneId, Frame)>>>,
    /// The painted frame that later sizes are compared with, with the scroll asked for since.
    last: Rc<Cell<Option<Frame>>>,
    clicks: Rc<Clicks>,
}

impl CanvasScroll {
    /// Asks for the focused pane to be brought into view at the next render.
    pub(super) fn ask(&mut self) {
        self.asked = true;
    }

    /// Starts an asked for reveal, also when a hover or a held press belongs to the pane.
    // shortcut: a hover that moves the focus on before the next render is scrolled to as well;
    // keep the asked pane in `asked` if that is ever seen.
    fn take_ask(&mut self) {
        if std::mem::take(&mut self.asked) {
            self.pending = Some(0);
        }
    }
}

/// The left button on the panes.
#[derive(Default)]
struct Clicks {
    /// The pane holding the press, and where it started.
    press: Cell<Option<(PaneId, Point<Pixels>)>>,
    /// The pane last clicked, until a render has read it.
    clicked: Cell<Option<PaneId>>,
}

/// The focused pane's place on the canvas, and what of the canvas was in view.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    left: f32,
    width: f32,
    view: f32,
    scrolled: f32,
}

impl Frame {
    /// Whether anything but the scroll position differs. Less than a pixel is layout rounding:
    /// `left` is worked out from the offset, so a scroll alone can move it by a hair.
    fn resized(self, from: Frame) -> bool {
        let apart = |a: f32, b: f32| (a - b).abs() >= 1.0;
        apart(self.left, from.left) || apart(self.width, from.width) || apart(self.view, from.view)
    }

    /// Completely in view; a pane wider than the view only has to show its left edge.
    fn in_view(self) -> bool {
        if self.width > self.view {
            self.left >= self.scrolled - 1.0 && self.left < self.scrolled + self.view
        } else {
            let x = reveal(self.left, self.width, self.view, self.scrolled);
            (x - self.scrolled).abs() <= 1.0
        }
    }
}

/// The frame to compare the next one with. Its scroll position differs from `now`'s when sizes
/// changed under a pane that was in view in `last`, and that is where to scroll.
fn follow(last: Option<Frame>, now: Frame) -> Frame {
    let Some(last) = last else {
        return now;
    };
    if !now.resized(last) {
        // The old sizes stay, so that steps under a pixel add up.
        return Frame {
            scrolled: now.scrolled,
            ..last
        };
    }
    if !last.in_view() {
        return now;
    }
    let scrolled = reveal(now.left, now.width, now.view, now.scrolled);
    Frame { scrolled, ..now }
}

/// A press and release this close together is a click, not a drag.
fn is_click(down: Point<Pixels>, up: Point<Pixels>) -> bool {
    f32::from(up.x - down.x).abs() <= CLICK_SLOP && f32::from(up.y - down.y).abs() <= CLICK_SLOP
}

/// Notes left clicks on a pane, header included, and asks for a render when a divider drag
/// is released.
fn watch_clicks(
    pid: PaneId,
    hitbox: Hitbox,
    clicks: Rc<Clicks>,
    dragging: bool,
    window: &mut Window,
) {
    let (over, press) = (hitbox.clone(), Rc::clone(&clicks));
    // Bubble: an overlay above the pane that stops the press keeps it from counting.
    window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, _| {
        if phase == DispatchPhase::Bubble
            && ev.button == MouseButton::Left
            && over.is_hovered(window)
        {
            press.press.set(Some((pid, ev.position)));
        }
    });
    window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, _| {
        if phase != DispatchPhase::Capture || ev.button != MouseButton::Left {
            return;
        }
        // The render after the drag follows the sizes it held back.
        if dragging {
            window.refresh();
        }
        let Some((_, down)) = clicks.press.get().filter(|&(id, _)| id == pid) else {
            return;
        };
        clicks.press.set(None);
        if hitbox.is_hovered(window) && is_click(down, ev.position) {
            clicks.clicked.set(Some(pid));
            // Nothing else may ask for the render that reads it.
            window.refresh();
        }
    });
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

/// What a focus move to `active` waits for: nothing when the focus followed the mouse there,
/// as scrolling would move the canvas under the pointer.
fn awaited(hovered: Option<PaneId>, active: PaneId) -> Option<u8> {
    (hovered != Some(active)).then_some(0)
}

/// What to do about a focus move, given the pane's painted `(left, width)`.
fn step(painted: Option<(f32, f32)>, view: f32, scrolled: f32, tries: u8) -> Step {
    let Some((left, width)) = painted.filter(|_| view > 0.0) else {
        return if tries < MAX_TRIES {
            Step::Wait
        } else {
            Step::Done
        };
    };
    let x = reveal(left, width, view, scrolled);
    if x == scrolled {
        Step::Done
    } else {
        Step::Scroll(x)
    }
}

impl ArvineView {
    /// Watches a pane for clicks, and records where a frame paints the focused one, header and
    /// border included.
    pub(super) fn measured(&self, pid: PaneId, focused: bool, pane: Div) -> AnyElement {
        let handle = self.canvas_scroll.handle.clone();
        let painted = Rc::clone(&self.canvas_scroll.painted);
        let last = Rc::clone(&self.canvas_scroll.last);
        let clicks = Rc::clone(&self.canvas_scroll.clicks);
        let dragging = self.is_dragging();
        let probe = canvas(
            move |b, window, _| {
                if focused {
                    // The handle holds this frame's bounds and offset by now.
                    let left = b.origin.x - handle.bounds().origin.x - handle.offset().x;
                    let now = Frame {
                        left: f32::from(left),
                        width: f32::from(b.size.width),
                        view: f32::from(handle.bounds().size.width),
                        scrolled: -f32::from(handle.offset().x),
                    };
                    painted.set(Some((pid, now)));
                    // Only a render can follow new sizes. A view of no width is never read,
                    // so asking then would not stop.
                    let changed = !dragging && last.get().is_some_and(|f| now.resized(f));
                    if changed && now.view > 0.0 {
                        window.request_animation_frame();
                    }
                }
                window.insert_hitbox(b, HitboxBehavior::Normal)
            },
            move |_, hitbox, window, _| watch_clicks(pid, hitbox, clicks, dragging, window),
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

    /// Brings the focused pane into view again at the next render.
    pub(super) fn reveal_again(&mut self) {
        self.canvas_scroll.ask();
    }

    /// Scrolls the focused pane into view when the focus moves or the pane is clicked, as soon
    /// as a frame has painted it, and keeps it there while sizes change.
    pub(super) fn reveal_focus(&mut self, ws: Option<&Workspace>, window: &Window) {
        // Both taken on every render, so neither is ever older than one frame.
        let hovered = self.canvas_scroll.hovered.take();
        let painted = self.canvas_scroll.painted.take();
        // A press that moved the focus does not scroll, like a hover: its release does.
        let pressed = self.canvas_scroll.clicks.press.get();
        let hovered = hovered.or(pressed.map(|(id, _)| id));
        // Code Peek replaces the canvas, which resets the offset: reveal again afterwards.
        let Some(ws) = ws.filter(|_| !self.wiring.tab.shown()) else {
            self.canvas_scroll.seen = None;
            self.canvas_scroll.pending = None;
            self.canvas_scroll.asked = false;
            self.canvas_scroll.last.set(None);
            self.canvas_scroll.clicks.clicked.set(None);
            return;
        };
        let bounds = self.canvas_scroll.handle.bounds();
        let offset = self.canvas_scroll.handle.offset();
        let seen = Some((ws.id, ws.active_pane, self.zoomed_pane.is_some()));
        if self.canvas_scroll.seen != seen {
            self.canvas_scroll.seen = seen;
            self.canvas_scroll.pending = awaited(hovered, ws.active_pane);
            self.canvas_scroll.take_ask();
            self.canvas_scroll.last.set(None);
            // What is painted now predates the move: read the frame this render draws.
            window.request_animation_frame();
            return;
        }
        if self.canvas_scroll.clicks.clicked.take() == Some(ws.active_pane) {
            self.reveal_again();
        }
        self.canvas_scroll.take_ask();
        let painted = painted
            .filter(|&(id, f)| id == ws.active_pane && f.view > 0.0)
            .map(|(_, f)| f);
        let Some(tries) = self.canvas_scroll.pending.take() else {
            // A divider drag holds `last`: a scroll would move the divider from under the pointer.
            if let Some(now) = painted.filter(|_| !self.is_dragging()) {
                let next = follow(self.canvas_scroll.last.get(), now);
                self.canvas_scroll.last.set(Some(next));
                if next.scrolled != now.scrolled {
                    self.canvas_scroll
                        .handle
                        .set_offset(point(px(-next.scrolled), offset.y));
                    window.request_animation_frame();
                }
            }
            return;
        };
        let view = f32::from(bounds.size.width);
        let scrolled = -f32::from(offset.x);
        match step(painted.map(|f| (f.left, f.width)), view, scrolled, tries) {
            Step::Wait => {
                self.canvas_scroll.pending = Some(tries + 1);
                window.request_animation_frame();
            }
            Step::Scroll(x) => {
                // Sizes that change during the scroll are followed from where it goes.
                let asked = painted.map(|f| Frame { scrolled: x, ..f });
                self.canvas_scroll.last.set(asked);
                self.canvas_scroll
                    .handle
                    .set_offset(point(px(-x), offset.y));
                window.request_animation_frame();
            }
            Step::Done => {
                let seen = painted.map(|f| Frame { scrolled, ..f });
                self.canvas_scroll.last.set(seen);
            }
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
        // (painted, view, scrolled, tries, expected)
        for (painted, view, scrolled, tries, want) in [
            // Not painted yet, or no view yet: ask again, but not for ever.
            (None, 1000.0, 0.0, 0, Wait),
            (None, 1000.0, 0.0, LAST - 1, Wait),
            (None, 1000.0, 0.0, LAST, Done),
            (Some((1149.0, 380.0)), 0.0, 0.0, 0, Wait),
            (Some((1149.0, 380.0)), 0.0, 0.0, LAST, Done),
            // Painted on the last try still scrolls.
            (Some((1200.0, 400.0)), 1000.0, 0.0, LAST, Scroll(600.0)),
            // Three splits of the newest pane, then the first one again.
            (Some((0.0, 380.0)), 1180.0, 349.0, 0, Scroll(0.0)),
            (Some((1149.0, 380.0)), 1180.0, 0.0, 0, Scroll(349.0)),
            // An even split, a narrow first child, a narrow second child.
            (Some((503.0, 500.0)), 1003.0, 0.0, 0, Done),
            (Some((383.0, 620.0)), 1003.0, 0.0, 0, Done),
            (Some((803.0, 380.0)), 1003.0, 0.0, 0, Scroll(180.0)),
            // Stacked panes span the whole column.
            (Some((0.0, 1003.0)), 1003.0, 0.0, 0, Done),
            // A full-width line makes the canvas wider than the pane minimums add up to.
            (Some((1329.0, 380.0)), 1180.0, 0.0, 0, Scroll(529.0)),
        ] {
            let got = step(painted, view, scrolled, tries);
            assert_eq!(got, want, "{painted:?} {view} {scrolled} {tries}");
        }
    }

    #[test]
    fn a_pane_that_was_in_view_is_followed_through_size_changes() {
        // Frames in paint order: (view, left, width, scrolled by the canvas or by hand,
        // scroll position afterwards).
        type Painted = (f32, f32, f32, f32, f32);
        let table: [(&str, &[Painted]); 13] = [
            (
                "window narrowed, then widened",
                &[
                    (1200.0, 800.0, 400.0, 0.0, 0.0),
                    (1000.0, 800.0, 400.0, 0.0, 200.0),
                    (1000.0, 800.0, 400.0, 200.0, 200.0),
                    (1400.0, 800.0, 400.0, 0.0, 0.0),
                ],
            ),
            (
                "widths changing over several frames",
                &[
                    (1000.0, 600.0, 400.0, 0.0, 0.0),
                    (1000.0, 650.0, 400.0, 0.0, 50.0),
                    (1000.0, 700.0, 420.0, 50.0, 120.0),
                    (1000.0, 500.0, 400.0, 120.0, 120.0),
                    (1000.0, 100.0, 400.0, 120.0, 100.0),
                ],
            ),
            (
                "the canvas clamped the offset while the columns moved",
                &[
                    (1000.0, 1200.0, 400.0, 600.0, 600.0),
                    (1000.0, 1000.0, 400.0, 300.0, 400.0),
                ],
            ),
            (
                "a hand scroll that moves the painted left by a hair",
                &[
                    (1000.0, 600.0, 400.0, 0.0, 0.0),
                    (1000.0, 599.9999, 400.0, 300.0, 300.0),
                    (1000.0, 600.0001, 400.0, 300.0, 300.0),
                ],
            ),
            (
                "scrolled away by hand",
                &[
                    (1000.0, 800.0, 400.0, 200.0, 200.0),
                    (1000.0, 800.0, 400.0, 0.0, 0.0),
                    (900.0, 800.0, 400.0, 0.0, 0.0),
                    (700.0, 850.0, 400.0, 0.0, 0.0),
                ],
            ),
            (
                "half in view after a hover",
                &[
                    (1000.0, 800.0, 400.0, 0.0, 0.0),
                    (900.0, 800.0, 400.0, 0.0, 0.0),
                ],
            ),
            (
                "a hand scroll alone, sizes unchanged",
                &[
                    (1000.0, 0.0, 400.0, 0.0, 0.0),
                    (1000.0, 0.0, 400.0, 300.0, 300.0),
                    (1000.0, 0.0, 400.0, 300.0, 300.0),
                ],
            ),
            (
                "rounding under a pixel",
                &[
                    (1000.0, 600.0, 400.0, 0.0, 0.0),
                    (1000.0, 600.4, 400.0, 0.0, 0.0),
                    (999.7, 600.4, 400.2, 0.0, 0.0),
                ],
            ),
            (
                "a slow resize in steps under a pixel",
                &[
                    (1000.0, 600.0, 400.0, 0.0, 0.0),
                    (999.2, 600.0, 400.0, 0.0, 0.0),
                    (998.4, 600.0, 400.0, 0.0, 1.6),
                ],
            ),
            (
                "wider than the view, at its left edge",
                &[
                    (1000.0, 500.0, 1200.0, 500.0, 500.0),
                    (900.0, 560.0, 1200.0, 500.0, 560.0),
                    (900.0, 400.0, 1200.0, 560.0, 400.0),
                ],
            ),
            (
                "wider than the view, left edge further in",
                &[
                    (1000.0, 500.0, 1200.0, 0.0, 0.0),
                    (900.0, 500.0, 1200.0, 0.0, 500.0),
                ],
            ),
            (
                "wider than the view, scrolled past its left edge",
                &[
                    (1000.0, 500.0, 1200.0, 700.0, 700.0),
                    (900.0, 500.0, 1200.0, 700.0, 700.0),
                ],
            ),
            (
                "the view shrinks below the pane",
                &[
                    (1000.0, 600.0, 400.0, 0.0, 0.0),
                    (300.0, 600.0, 400.0, 0.0, 600.0),
                ],
            ),
        ];
        for (name, frames) in table {
            let mut last = None;
            for (i, &(view, left, width, scrolled, want)) in frames.iter().enumerate() {
                let now = Frame {
                    left,
                    width,
                    view,
                    scrolled,
                };
                let next = follow(last, now);
                assert!((next.scrolled - want).abs() < 0.01, "{name} {i}: {next:?}");
                last = Some(next);
            }
        }
    }

    #[test]
    fn a_click_is_a_press_and_release_in_one_place() {
        let at = |x: f32, y: f32| point(px(x), px(y));
        for (up, want) in [
            (at(10.0, 10.0), true),
            (at(14.0, 6.0), true),
            (at(15.0, 10.0), false),
            (at(10.0, 5.0), false),
            (at(200.0, 10.0), false),
        ] {
            assert_eq!(is_click(at(10.0, 10.0), up), want, "{up:?}");
        }
    }

    #[test]
    fn an_asked_for_reveal_beats_the_wait_and_lasts_one_render() {
        // (asked, hovered or pressed, what a focus move to pane 1 waits for)
        for (asked, hovered, want) in [
            (false, None, Some(0)),
            (false, Some(1), None),
            (false, Some(2), Some(0)),
            // Restore: the press is still held on the pane.
            (true, Some(1), Some(0)),
            (true, None, Some(0)),
            (true, Some(2), Some(0)),
        ] {
            let mut scroll = CanvasScroll::default();
            if asked {
                scroll.ask();
                scroll.ask();
            }
            scroll.pending = awaited(hovered, 1);
            scroll.take_ask();
            assert_eq!(scroll.pending, want, "{asked} {hovered:?}");
            // The next render: a hover onto the pane does not scroll.
            scroll.pending = awaited(Some(1), 1);
            scroll.take_ask();
            assert_eq!(scroll.pending, None, "{asked} {hovered:?}");
        }
        // Asked again for the pane that has the focus: nothing else set `pending`.
        for asked in [false, true] {
            let mut scroll = CanvasScroll::default();
            if asked {
                scroll.ask();
            }
            scroll.take_ask();
            assert_eq!(scroll.pending, asked.then_some(0), "{asked}");
        }
    }

    #[test]
    fn only_a_hover_onto_the_new_active_pane_waits_for_nothing() {
        // (hovered, active, waited for)
        for (hovered, active, want) in [
            // Click, keyboard, `arvine focus`, menu and list never hover.
            (None, 1, Some(0)),
            (None, 7, Some(0)),
            // The focus followed the mouse.
            (Some(1), 1, None),
            (Some(7), 7, None),
            // A hover onto one pane, then a split or a key before the next render.
            (Some(1), 2, Some(0)),
            (Some(7), 1, Some(0)),
        ] {
            assert_eq!(awaited(hovered, active), want, "{hovered:?} {active}");
        }
    }
}
