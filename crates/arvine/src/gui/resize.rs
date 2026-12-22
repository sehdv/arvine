//! Divider drag handles between split children.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use arvine_mux::workspace::{SplitAxis, SplitNode, WorkspaceId};
use gpui::{
    canvas, div, prelude::*, px, AnyElement, Bounds, Context, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels,
};

use super::ArvineView;
use crate::resize::{min_extent, ratio_from_pointer, GAP_PX};

type SplitPath = Vec<bool>;

/// Divider drag in progress.
#[derive(Clone)]
struct Drag {
    ws: WorkspaceId,
    path: SplitPath,
    axis: SplitAxis,
    min_first: f32,
    min_second: f32,
}

#[derive(Default)]
pub(super) struct ResizeState {
    drag: Option<Drag>,
    /// Split container bounds by path, written during prepaint.
    bounds: Rc<RefCell<BTreeMap<SplitPath, Bounds<Pixels>>>>,
}

impl ArvineView {
    /// Two children with a draggable divider between them.
    pub(super) fn render_divided(
        &self,
        ws: WorkspaceId,
        path: SplitPath,
        (axis, ratio): (SplitAxis, f32),
        (first, second): (&SplitNode, &SplitNode),
        children: (AnyElement, AnyElement),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let r = if ratio.is_finite() {
            ratio.clamp(0.1, 0.9)
        } else {
            0.5
        };
        let drag = Drag {
            ws,
            path: path.clone(),
            axis,
            min_first: min_extent(first, axis),
            min_second: min_extent(second, axis),
        };
        let store = Rc::clone(&self.resize.bounds);
        let horizontal = axis == SplitAxis::Horizontal;
        let (min_a, min_b) = (drag.min_first, drag.min_second);
        let handle = div()
            .flex_shrink_0()
            .hover(|s| s.bg(self.theme.border_focus()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        this.resize.drag = None;
                        this.set_split_ratio(&drag.ws, &drag.path, 0.5, cx);
                    } else {
                        this.resize.drag = Some(drag.clone());
                    }
                }),
            );
        let handle = if horizontal {
            handle.w(px(GAP_PX)).h_full().cursor_col_resize()
        } else {
            handle.h(px(GAP_PX)).w_full().cursor_row_resize()
        };
        let part = |el: AnyElement, ratio: f32, min: f32| {
            let d = div().flex();
            if horizontal {
                d.w(gpui::relative(ratio)).min_w(px(min)).h_full()
            } else {
                d.h(gpui::relative(ratio)).min_h(px(min)).w_full()
            }
            .child(el)
        };
        let container = div().relative().flex_1().flex();
        let container = if horizontal {
            container.flex_row()
        } else {
            container.flex_col()
        };
        container
            .child(
                canvas(
                    move |b, _, _| {
                        store.borrow_mut().insert(path, b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(part(children.0, r, min_a))
            .child(handle)
            .child(part(children.1, 1.0 - r, min_b))
            .into_any_element()
    }

    fn set_split_ratio(
        &mut self,
        ws: &WorkspaceId,
        path: &[bool],
        ratio: f32,
        cx: &mut Context<Self>,
    ) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let _ = mgr.resize_split(*ws, path, ratio);
        drop(mgr);
        cx.notify();
    }

    /// Window-level move: while a divider is held, follow the pointer.
    pub(super) fn drag_divider(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(d) = self.resize.drag.clone() else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.resize.drag = None;
            return;
        }
        let Some(b) = self.resize.bounds.borrow().get(&d.path).copied() else {
            return;
        };
        let (pointer, start, len) = match d.axis {
            SplitAxis::Horizontal => (ev.position.x, b.origin.x, b.size.width),
            SplitAxis::Vertical => (ev.position.y, b.origin.y, b.size.height),
        };
        let r = ratio_from_pointer(
            f32::from(pointer),
            f32::from(start),
            f32::from(len),
            d.min_first,
            d.min_second,
        );
        self.set_split_ratio(&d.ws, &d.path, r, cx);
    }

    pub(super) fn end_divider_drag(&mut self) {
        self.resize.drag = None;
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.resize.drag.is_some()
    }
}
