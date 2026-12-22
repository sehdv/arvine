//! Mouse input glue for terminal panes. Pure logic lives in the sibling modules.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId};
use gpui::{
    div, font, prelude::*, px, AnyElement, Bounds, ClipboardItem, Context, Div, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollDelta, ScrollEvent, Stateful,
    Window,
};

use super::ArvineView;
use crate::context_menu::{menu_entries, MenuAction};
use crate::links::link_at;
use crate::selection::{char_at_col, select_all, word_range, Pos, Selection};
use crate::theme::{Radius, Space, Theme};
use crate::wheel::{wheel_to_lines, WheelDelta};

/// Row height of the pane text (`text_xs` line height).
const ROW_PX: f32 = 16.0;
const FALLBACK_CELL_PX: f32 = 7.2;

#[derive(Default)]
pub(super) struct MouseState {
    pub selection: Option<(PaneId, Selection)>,
    /// Open right-click menu: workspace, pane and window position.
    context_menu: Option<(WorkspaceId, PaneId, Point<Pixels>)>,
    dragging: bool,
    /// Text-area bounds per pane, written during prepaint by the pane's canvas.
    pub bounds: Rc<RefCell<BTreeMap<PaneId, Bounds<Pixels>>>>,
    cell_px: Cell<f32>,
    /// Link under the pointer: pane, row and char index.
    hover: Option<(PaneId, usize, usize)>,
}

impl MouseState {
    /// Highlighted row: plain text split into before / selected / after.
    pub fn row_override(
        &self,
        pid: PaneId,
        row: usize,
        line: &str,
        t: &Theme,
    ) -> Option<AnyElement> {
        let chars: Vec<char> = line.chars().collect();
        let in_range =
            |r: Option<(usize, usize)>, i: usize| r.is_some_and(|(a, b)| (a..b).contains(&i));
        let sel = self
            .selection
            .as_ref()
            .filter(|(p, _)| *p == pid)
            .and_then(|(_, s)| s.row_span(row, chars.len()));
        let link = self
            .hover
            .filter(|(p, r, _)| *p == pid && *r == row)
            .and_then(|(_, _, i)| link_at(line, i))
            .map(|l| (l.start, l.end));
        if sel.is_none() && link.is_none() {
            return None;
        }
        // Group consecutive chars with the same (selected, underlined) look into one run.
        let mut runs: Vec<(bool, bool, String)> = Vec::new();
        for (i, ch) in chars.iter().enumerate() {
            let look = (in_range(sel, i), in_range(link, i));
            match runs.last_mut() {
                Some((s, u, text)) if (*s, *u) == look => text.push(*ch),
                _ => runs.push((look.0, look.1, ch.to_string())),
            }
        }
        let mut row_el = div()
            .flex()
            .flex_row()
            .whitespace_nowrap()
            .text_color(t.text_primary());
        for (selected, underlined, text) in runs {
            let mut run = div().child(text);
            if selected {
                run = run.bg(t.border_focus()).text_color(t.bg_base());
            }
            if underlined {
                run = run.underline();
            }
            row_el = row_el.child(run);
        }
        Some(row_el.into_any_element())
    }
}

/// Invisible child that records the pane text area so pixels map to cells.
fn mouse_bounds_probe(
    store: &Rc<RefCell<BTreeMap<PaneId, Bounds<Pixels>>>>,
    pid: PaneId,
) -> impl IntoElement {
    let store = Rc::clone(store);
    gpui::canvas(
        move |b, _, _| {
            store.borrow_mut().insert(pid, b);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// Attach every mouse handler a terminal pane needs to its scroll area.
pub(super) fn wire_pane_mouse(
    el: Stateful<Div>,
    pid: PaneId,
    bounds: &Rc<RefCell<BTreeMap<PaneId, Bounds<Pixels>>>>,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    el.on_scroll(cx.listener(move |this, ev, _, cx| this.wheel_pane(pid, ev, cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev, w, cx| this.mouse_down_left(pid, ev, w, cx)),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                this.open_context_menu(pid, ev.position, cx)
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, _, cx| {
                this.focus_pane_by_id(pid);
                this.paste_clipboard(cx);
            }),
        )
        .on_mouse_move(cx.listener(move |this, ev, w, cx| this.mouse_move(pid, ev, w, cx)))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.mouse_up_left(cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.mouse_up_left(cx)),
        )
        .relative()
        .child(mouse_bounds_probe(bounds, pid))
}

impl ArvineView {
    /// Wheel over a pane scrolls that pane's history (ignored while modal overlays are open).
    pub(super) fn wheel_pane(&mut self, pid: PaneId, ev: &ScrollEvent, cx: &mut Context<Self>) {
        if self.show_palette || self.show_menu || self.show_view_settings {
            return;
        }
        let delta = match ev.delta {
            ScrollDelta::Lines(p) => WheelDelta::Lines(p.y),
            ScrollDelta::Pixels(p) => WheelDelta::Pixels(f32::from(p.y)),
        };
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = ptys.get(&pid) else {
            return;
        };
        let lines = wheel_to_lines(delta, session.in_alternate_screen());
        if lines > 0 {
            session.scroll_up(lines as usize);
        } else if lines < 0 {
            session.scroll_down(lines.unsigned_abs() as usize);
        } else {
            return;
        }
        drop(ptys);
        // Selection is in viewport rows, so it no longer points at the same text.
        self.mouse.selection = None;
        cx.notify();
    }

    fn cell_px(&self, window: &Window) -> f32 {
        let cached = self.mouse.cell_px.get();
        if cached > 0.0 {
            return cached;
        }
        let ts = window.text_system();
        let w = ts
            .advance(ts.resolve_font(&font("Consolas")), px(12.), 'm')
            .map_or(FALLBACK_CELL_PX, |s| f32::from(s.width));
        let w = if w > 1.0 { w } else { FALLBACK_CELL_PX };
        self.mouse.cell_px.set(w);
        w
    }

    /// Snapshot row and char index under a window point, clamped into the pane.
    fn pos_at(&self, pid: PaneId, at: Point<Pixels>, window: &Window) -> Option<Pos> {
        let snap = self.cached_snapshots.get(&pid).map(|(_, s)| s.clone())?;
        let b = *self.mouse.bounds.borrow().get(&pid)?;
        let x = f32::from(at.x - b.origin.x) - Space::SM;
        let y = f32::from(at.y - b.origin.y) - Space::SM;
        let row = ((y / ROW_PX).floor().max(0.0) as usize).min(snap.lines.len().saturating_sub(1));
        let col = (x / self.cell_px(window)).floor().max(0.0) as usize;
        let line = snap.lines.get(row).map_or("", String::as_str);
        Some(Pos {
            row,
            col: char_at_col(line, col),
        })
    }

    pub(super) fn mouse_down_left(
        &mut self,
        pid: PaneId,
        ev: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self.pos_at(pid, ev.position, window) else {
            return;
        };
        if ev.modifiers.control {
            if let Some(link) = self.link_at_pos(pid, pos) {
                // find_urls only yields http and https links.
                cx.open_url(&link.url);
                return;
            }
        }
        let line = self
            .cached_snapshots
            .get(&pid)
            .and_then(|(_, s)| s.lines.get(pos.row).cloned())
            .unwrap_or_default();
        let sel = match ev.click_count {
            0 | 1 => Selection::caret(pos),
            2 => {
                let (a, b) = word_range(&line, pos.col);
                Selection::span(
                    Pos {
                        row: pos.row,
                        col: a,
                    },
                    Pos {
                        row: pos.row,
                        col: b,
                    },
                )
            }
            _ => Selection::span(
                Pos {
                    row: pos.row,
                    col: 0,
                },
                Pos {
                    row: pos.row,
                    col: line.chars().count().saturating_sub(1),
                },
            ),
        };
        self.mouse.selection = Some((pid, sel));
        self.mouse.dragging = true;
        cx.notify();
    }

    /// Focus follows the mouse; never during a divider drag or a selection.
    pub(super) fn mouse_move(
        &mut self,
        pid: PaneId,
        ev: &MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let selecting = self.mouse.dragging || ev.pressed_button.is_some();
        let active = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
                .and_then(|id| mgr.workspace(id))
                .map(|w| w.active_pane)
        };
        if active.is_some_and(|a| {
            crate::hover::should_hover_focus(a, pid, self.is_dragging(), selecting)
        }) {
            self.focus_pane_by_id(pid);
            cx.notify();
        }
        let Some(pos) = self.pos_at(pid, ev.position, window) else {
            return;
        };
        if !self.mouse.dragging || ev.pressed_button != Some(MouseButton::Left) {
            let over = self.link_at_pos(pid, pos).map(|_| (pid, pos.row, pos.col));
            if over != self.mouse.hover {
                self.mouse.hover = over;
                cx.notify();
            }
            return;
        }
        if let Some((spid, sel)) = self.mouse.selection.as_mut() {
            if *spid == pid && sel.head != pos {
                sel.drag_to(pos);
                cx.notify();
            }
        }
    }

    pub(super) fn mouse_up_left(&mut self, cx: &mut Context<Self>) {
        self.mouse.dragging = false;
        if self.mouse.selection.is_some_and(|(_, s)| s.caret) {
            self.mouse.selection = None;
            cx.notify();
        }
    }

    fn link_at_pos(&self, pid: PaneId, pos: Pos) -> Option<crate::links::Link> {
        let (_, snap) = self.cached_snapshots.get(&pid)?;
        link_at(snap.lines.get(pos.row)?, pos.col)
    }

    fn focus_pane_by_id(&self, pid: PaneId) -> Option<WorkspaceId> {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ws = mgr.active_workspace_id()?;
        let _ = mgr.focus_pane(ws, pid);
        Some(ws)
    }

    pub(super) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.mouse.selection = None;
            self.write_active_pty_each(|s| crate::paste::paste_bytes(&text, s.bracketed_paste()));
        }
        cx.notify();
    }

    /// Copy the selection to the clipboard; false when nothing is selected.
    fn copy_selection(&self, cx: &mut Context<Self>) -> bool {
        let Some((pid, sel)) = self.mouse.selection else {
            return false;
        };
        let Some((_, snap)) = self.cached_snapshots.get(&pid) else {
            return false;
        };
        let text = sel.extract(&snap.lines, &snap.wrapped);
        if text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    /// Ctrl+Shift+C: the selection if there is one, otherwise the whole buffer as before.
    pub(super) fn copy_selection_or_buffer(&self, cx: &mut Context<Self>) {
        if !self.copy_selection(cx) {
            self.copy_active_buffer(cx);
        }
    }

    fn open_context_menu(&mut self, pid: PaneId, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(ws) = self.focus_pane_by_id(pid) {
            self.mouse.context_menu = Some((ws, pid, at));
            cx.notify();
        }
    }

    /// Esc closes the context menu first; true when it did.
    pub(super) fn escape_closes_menu(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.mouse.context_menu.is_none() || !ev.keystroke.key.eq_ignore_ascii_case("escape") {
            return false;
        }
        self.mouse.context_menu = None;
        cx.notify();
        true
    }

    fn run_menu_action(
        &mut self,
        action: MenuAction,
        ws: WorkspaceId,
        pid: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mouse.context_menu = None;
        match action {
            MenuAction::Copy => {
                self.copy_selection(cx);
            }
            MenuAction::Paste => self.paste_clipboard(cx),
            MenuAction::SelectAll => self.select_all_in(pid, cx),
            MenuAction::ClearSelection => self.mouse.selection = None,
            MenuAction::SplitRight => {
                self.split_pane_by_id(ws, pid, SplitAxis::Horizontal, window, cx)
            }
            MenuAction::SplitDown => {
                self.split_pane_by_id(ws, pid, SplitAxis::Vertical, window, cx)
            }
            MenuAction::ClosePane => self.close_pane_or_workspace(ws, pid, window, cx),
            MenuAction::DetachPane => {
                let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                let target = arvine_mux::workspace::MoveTarget::New { name: None };
                match mgr.move_pane(ws, pid, target) {
                    Ok(_) => self.zoomed_pane = None,
                    Err(e) => {
                        let _ = mgr.notify_pane(ws, pid, Some("could not detach".into()), e);
                    }
                }
            }
        }
        cx.notify();
    }

    fn select_all_in(&mut self, pid: PaneId, cx: &mut Context<Self>) {
        let all = self
            .cached_snapshots
            .get(&pid)
            .and_then(|(_, s)| select_all(&s.lines));
        self.mouse.selection = all.map(|s| (pid, s));
        cx.notify();
    }

    /// The right-click menu overlay, if open. A click outside it closes it.
    pub(super) fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (ws, pid, at) = self.mouse.context_menu?;
        let t = self.theme;
        let has_sel = self.mouse.selection.is_some_and(|(_, s)| !s.caret);
        let mut panel = div()
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(px(180.))
            .py(Space::xs())
            .rounded(Radius::md())
            .bg(t.bg_dropdown())
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        for e in menu_entries(has_sel) {
            if e.divider {
                panel = panel.child(div().my(Space::xs()).h(px(1.)).bg(t.border()));
            }
            let mut row = div()
                .px(Space::md())
                .py(px(4.))
                .text_xs()
                .text_color(if e.enabled {
                    t.text_primary()
                } else {
                    t.text_muted()
                })
                .child(e.label);
            if e.enabled {
                row = row
                    .cursor_pointer()
                    .hover(|s| s.bg(t.bg_card_active()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.run_menu_action(e.action, ws, pid, window, cx);
                        }),
                    );
            }
            panel = panel.child(row);
        }
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.mouse.context_menu = None;
            cx.notify();
        };
        Some(
            div()
                .absolute()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| close(this, cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| close(this, cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}
