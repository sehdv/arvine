//! Dragging a pane by its header to another place in its tab.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use arvine_mux::arrange::Side;
use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};
use gpui::{
    canvas, div, fill, outline, point, prelude::*, px, size, AnyElement, BorderStyle, Bounds,
    Context, DispatchPhase, Div, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Subscription, Window,
};

use super::ArvineView;

/// A pointer that moved further than this along one axis drags; up to it, it clicks.
const SLOP_PX: f32 = 4.0;

/// The part of a pane, from each edge, that belongs to that edge. The rest is the middle.
const EDGE: f32 = 0.25;

type Rects = BTreeMap<PaneId, Bounds<Pixels>>;

/// What a release does to the pane under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    Beside(Side),
    Swap,
}

/// The pane under the pointer and what a release there does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub pane: PaneId,
    pub spot: Spot,
}

/// A release on a mark: `pane` of `ws` lands there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Landed {
    pub ws: WorkspaceId,
    pub pane: PaneId,
    pub mark: Mark,
}

/// What the window shows while the pointer is held.
pub struct Scene<'a> {
    pub mgr: &'a WorkspaceManager,
    /// Where each pane was painted; may still list panes that are gone.
    pub panes: &'a BTreeMap<PaneId, Bounds<Pixels>>,
    /// The part of the window the panes are seen in.
    pub canvas: Bounds<Pixels>,
    pub window: Bounds<Pixels>,
    /// Zoom, zen mode, Code Peek or an open menu or question: no drag.
    pub blocked: bool,
}

#[derive(Debug, Clone, Copy)]
struct Held {
    ws: WorkspaceId,
    pane: PaneId,
    from: Point<Pixels>,
    /// Where the pointer was last.
    at: Point<Pixels>,
    moving: bool,
    mark: Option<Mark>,
}

/// The press on a pane header and the drag it may become.
#[derive(Debug, Default)]
pub struct PaneDrag {
    held: Option<Held>,
}

/// Right and bottom sides are outside, so touching boxes never both hold a point.
fn inside(b: Bounds<Pixels>, at: Point<Pixels>) -> bool {
    at.x >= b.origin.x
        && at.y >= b.origin.y
        && at.x < b.origin.x + b.size.width
        && at.y < b.origin.y + b.size.height
}

/// The nearest edge of `pane` at `at`, or a swap in its middle; none outside it.
pub fn spot(pane: Bounds<Pixels>, at: Point<Pixels>) -> Option<Spot> {
    if !inside(pane, at) {
        return None;
    }
    let (w, h) = (f32::from(pane.size.width), f32::from(pane.size.height));
    let (x, y) = (
        f32::from(at.x - pane.origin.x),
        f32::from(at.y - pane.origin.y),
    );
    // The first of two equally near edges wins.
    let (side, near) = [
        (Side::Left, x / w),
        (Side::Right, (w - x) / w),
        (Side::Above, y / h),
        (Side::Below, (h - y) / h),
    ]
    .into_iter()
    .min_by(|a, b| a.1.total_cmp(&b.1))?;
    Some(if near < EDGE {
        Spot::Beside(side)
    } else {
        Spot::Swap
    })
}

/// The half of `pane` the dragged one will take, or all of it for a swap.
pub fn mark_rect(pane: Bounds<Pixels>, spot: Spot) -> Bounds<Pixels> {
    let Bounds { origin, size: all } = pane;
    let wide = size(all.width / 2.0, all.height);
    let flat = size(all.width, all.height / 2.0);
    match spot {
        Spot::Swap => pane,
        Spot::Beside(Side::Left) => Bounds::new(origin, wide),
        Spot::Beside(Side::Right) => Bounds::new(point(origin.x + wide.width, origin.y), wide),
        Spot::Beside(Side::Above) => Bounds::new(origin, flat),
        Spot::Beside(Side::Below) => Bounds::new(point(origin.x, origin.y + flat.height), flat),
    }
}

/// Moves or swaps as released; true when the panes changed place.
pub fn apply(mgr: &mut WorkspaceManager, landed: Landed) -> bool {
    let Landed { ws, pane, mark } = landed;
    let done = match mark.spot {
        Spot::Beside(side) => mgr.place_pane(ws, pane, mark.pane, side),
        Spot::Swap => mgr.swap_panes(ws, pane, mark.pane),
    };
    done == Ok(true)
}

impl Held {
    /// Whether the drag can go on: its tab is shown, and its pane and marked pane are there.
    fn alive(&self, scene: &Scene) -> bool {
        !scene.blocked
            && scene.mgr.active_workspace_id() == Some(self.ws)
            && scene.mgr.workspace(self.ws).is_some_and(|ws| {
                ws.panes.len() > 1
                    && ws.panes.contains_key(&self.pane)
                    && self.mark.is_none_or(|m| ws.panes.contains_key(&m.pane))
            })
    }

    fn mark_at(&self, scene: &Scene, at: Point<Pixels>) -> Option<Mark> {
        if !inside(scene.canvas, at) {
            return None;
        }
        let ws = scene.mgr.workspace(self.ws)?;
        let (&pane, &rect) = scene
            .panes
            .iter()
            .find(|(id, rect)| ws.panes.contains_key(id) && inside(**rect, at))?;
        if pane == self.pane {
            return None;
        }
        let spot = spot(rect, at)?;
        if let Spot::Beside(side) = spot {
            // Neither a refused place nor one that moves nothing is marked.
            if scene.mgr.can_place(self.ws, self.pane, pane, side) != Ok(true) {
                return None;
            }
        }
        Some(Mark { pane, spot })
    }
}

impl PaneDrag {
    pub fn press(&mut self, scene: &Scene, ws: WorkspaceId, pane: PaneId, from: Point<Pixels>) {
        let held = Held {
            ws,
            pane,
            from,
            at: from,
            moving: false,
            mark: None,
        };
        self.held = Some(held).filter(|h| h.alive(scene));
    }

    /// `down`: the left button is still held.
    pub fn moved(&mut self, scene: &Scene, at: Point<Pixels>, down: bool) {
        let Some(mut held) = self.held.take() else {
            return;
        };
        if !down || !inside(scene.window, at) || !held.alive(scene) {
            return;
        }
        let far = |a: Pixels, b: Pixels| f32::from(a - b).abs() > SLOP_PX;
        held.moving |= far(at.x, held.from.x) || far(at.y, held.from.y);
        held.at = at;
        held.mark = held.moving.then(|| held.mark_at(scene, at)).flatten();
        self.held = Some(held);
    }

    /// Ends the drag; what to do, when it was released on a mark.
    pub fn release(&mut self, scene: &Scene, at: Point<Pixels>) -> Option<Landed> {
        let held = self.held.take()?;
        if !held.moving || !held.alive(scene) {
            return None;
        }
        let mark = held.mark_at(scene, at)?;
        Some(Landed {
            ws: held.ws,
            pane: held.pane,
            mark,
        })
    }

    /// Ends a drag that the window no longer allows, else marks what is under the pointer
    /// now: panes may have scrolled or changed under it.
    pub fn refresh(&mut self, scene: &Scene) {
        self.held = self.held.filter(|h| h.alive(scene));
        if let Some(held) = self.held.as_mut() {
            held.mark = held.moving.then(|| held.mark_at(scene, held.at)).flatten();
        }
    }

    pub fn cancel(&mut self) {
        self.held = None;
    }

    /// Esc: ends a running drag; true when it did.
    pub fn escape(&mut self) -> bool {
        let moving = self.is_moving();
        if moving {
            self.cancel();
        }
        moving
    }

    pub fn is_pressed(&self) -> bool {
        self.held.is_some()
    }

    pub fn is_moving(&self) -> bool {
        self.held.is_some_and(|h| h.moving)
    }

    pub fn mark(&self) -> Option<Mark> {
        self.held.and_then(|h| h.mark)
    }
}

/// The view's side of the drag.
#[derive(Default)]
pub(super) struct DragState {
    drag: PaneDrag,
    /// Pane bounds, written during prepaint.
    panes: Rc<RefCell<Rects>>,
    /// Esc and the window losing focus, watched only while the button is held.
    watch: Vec<Subscription>,
}

impl DragState {
    pub(super) fn is_moving(&self) -> bool {
        self.drag.is_moving()
    }
}

impl ArvineView {
    /// Runs `f` on the drag with what the window shows now.
    fn with_scene<T>(&mut self, window: &Window, f: impl FnOnce(&mut PaneDrag, &Scene) -> T) -> T {
        let blocked = self.zoomed_pane.is_some()
            || self.zen_mode
            || self.wiring.tab.shown()
            || self.show_palette
            || self.show_menu
            || self.show_view_settings
            || self.wiring.close_ask.is_some()
            || !self.approvals.pending().is_empty();
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let panes = self.pane_drag.panes.borrow();
        let scene = Scene {
            mgr: &mgr,
            panes: &panes,
            canvas: self.canvas_scroll.handle.bounds(),
            window: Bounds::new(Point::default(), window.viewport_size()),
            blocked,
        };
        f(&mut self.pane_drag.drag, &scene)
    }

    /// Around a pane header: a press on a free part of it may become a drag. The header's
    /// buttons stop their press before it gets here.
    pub(super) fn drag_handle(&self, ws: WorkspaceId, pid: PaneId, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                this.with_scene(window, |drag, scene| {
                    drag.press(scene, ws, pid, ev.position)
                });
                this.watch_pane_drag(window, cx);
                cx.notify();
            }),
        )
    }

    fn watch_pane_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |ev, _, cx| {
            if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                let taken = view.update(cx, |this, cx| {
                    cx.notify();
                    this.pane_drag.drag.escape()
                });
                if taken.unwrap_or(false) {
                    cx.stop_propagation();
                }
            }
        });
        let focus = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.pane_drag.drag.cancel();
                cx.notify();
            }
        });
        self.pane_drag.watch = vec![keys, focus];
    }

    /// Records where the pane is painted.
    pub(super) fn drag_probe(&self, pid: PaneId, pane: Div) -> Div {
        let panes = Rc::clone(&self.pane_drag.panes);
        let probe = canvas(
            move |b, _, _| {
                panes.borrow_mut().insert(pid, b);
            },
            |_, _, _, _| {},
        );
        pane.relative()
            .child(probe.absolute().top_0().left_0().size_full())
    }

    fn pane_drag_moved(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.pane_drag.drag.mark();
        let down = ev.pressed_button == Some(MouseButton::Left);
        self.with_scene(window, |drag, scene| drag.moved(scene, ev.position, down));
        if self.pane_drag.drag.mark() != before || !self.pane_drag.drag.is_pressed() {
            cx.notify();
        }
    }

    fn pane_drag_released(
        &mut self,
        ev: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let landed = self.with_scene(window, |drag, scene| drag.release(scene, ev.position));
        let moved = landed.is_some_and(|landed| {
            let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            apply(&mut mgr, landed)
        });
        if moved {
            self.reveal_again();
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// While a header is held: the marker over the panes, and the pointer wherever it goes.
    pub(super) fn render_pane_drag(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.with_scene(window, |drag, scene| drag.refresh(scene));
        if !self.pane_drag.drag.is_pressed() {
            self.pane_drag.watch.clear();
            return None;
        }
        let panes = Rc::clone(&self.pane_drag.panes);
        let seen = self.canvas_scroll.handle.clone();
        let (edge, wash) = (self.theme.warm_orange(0xff), self.theme.warm_orange(0x40));
        let view = cx.weak_entity();
        let paint = move |_, _, window: &mut Window, cx: &mut gpui::App| {
            // Read at paint time: every pane has written this frame's bounds by now.
            let mark = view.update(cx, |this, _| {
                this.with_scene(window, |drag, scene| drag.refresh(scene));
                this.pane_drag.drag.mark()
            });
            let rect = mark.ok().flatten().and_then(|m| {
                let pane = panes.borrow().get(&m.pane).copied()?;
                Some(mark_rect(pane, m.spot).intersect(&seen.bounds()))
            });
            if let Some(rect) = rect {
                window.paint_quad(fill(rect, wash));
                window.paint_quad(outline(rect, edge, BorderStyle::Solid).border_widths(px(2.)));
            }
            let to = view.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = to.update(cx, |this, cx| this.pane_drag_moved(ev, window, cx));
                }
            });
            // Any new press ends it: another button may open a menu or paste, and a left one
            // means the release was missed. A press on a header then starts afresh.
            let to = view.clone();
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = to.update(cx, |this, cx| {
                        this.pane_drag.drag.cancel();
                        cx.notify();
                    });
                }
            });
            let to = view.clone();
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                    let _ = to.update(cx, |this, cx| this.pane_drag_released(ev, window, cx));
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = view.update(cx, |this, cx| {
                        this.pane_drag.drag.cancel();
                        cx.notify();
                    });
                }
            });
        };
        let overlay = canvas(|_, _, _| {}, paint);
        Some(
            overlay
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_drag_probe_is_on_the_card_before_it_is_measured() {
        let src = include_str!("mod.rs");
        let probe = src.find(".map(|pane| self.drag_probe(pid, pane))");
        let measured = src.find(".map(|pane| self.measured(pid, is_focused, pane))");
        assert!(probe.is_some(), "no drag probe on the card");
        assert!(measured.is_some(), "no measuring probe on the card");
        assert!(probe < measured);
    }
}
