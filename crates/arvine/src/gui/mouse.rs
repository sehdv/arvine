//! Mouse input glue for terminal panes. Pure logic lives in the sibling modules.

use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId};
use arvine_pty::PtySession;
use gpui::{
    div, prelude::*, px, AnyElement, ClipboardItem, Context, Div, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollDelta, ScrollEvent, Stateful, Window,
};

use super::terminal_element::{highlight_segments, Grids, Segment};
use super::ArvineView;
use crate::context_menu::{menu_entries, MenuAction};
use crate::links::link_at;
use crate::selection::{char_at_col, col_of_char, row_chars, word_range, Pos};
use crate::theme::{Radius, Space, Theme};
use crate::wheel::{wheel_to_lines, WheelDelta};

#[derive(Default)]
pub(super) struct MouseState {
    /// Pane whose terminal holds the selection.
    selected: Option<PaneId>,
    /// Open right-click menu: workspace, pane and window position.
    context_menu: Option<(WorkspaceId, PaneId, Point<Pixels>)>,
    /// While the button is down: the pane and the last (row, cell column) reached.
    drag: Option<(PaneId, (usize, usize))>,
    /// Pressed once and not dragged: nothing is selected yet.
    caret: bool,
    /// Painted cell grid per pane, written by the terminal element.
    pub bounds: Grids,
    /// Link under the pointer: pane, row and char index.
    hover: Option<(PaneId, usize, usize)>,
}

impl MouseState {
    /// Highlighted row when it holds selected cells or the hovered link.
    pub fn row_highlight(
        &self,
        pid: PaneId,
        selection: Option<((usize, usize), (usize, usize))>,
        row: usize,
        line: &str,
        t: &Theme,
    ) -> Option<Vec<Segment>> {
        let sel = selection.and_then(|cells| row_chars(line, row, cells));
        let link = self
            .hover
            .filter(|(p, r, _)| *p == pid && *r == row)
            .and_then(|(_, _, i)| link_at(line, i))
            .map(|l| (l.start, l.end));
        (sel.is_some() || link.is_some()).then(|| highlight_segments(line, sel, link, t))
    }
}

/// Attach every mouse handler a terminal pane needs to its scroll area.
pub(super) fn wire_pane_mouse(
    el: Stateful<Div>,
    pid: PaneId,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    el.on_scroll(cx.listener(move |this, ev, _, cx| this.wheel_pane(pid, ev, cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev, _, cx| this.mouse_down_left(pid, ev, cx)),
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
        .on_mouse_move(cx.listener(move |this, ev, _, cx| this.mouse_move(pid, ev, cx)))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.mouse_up_left(cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.mouse_up_left(cx)),
        )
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
        cx.notify();
    }

    /// Snapshot row and char index under a window point, clamped into the pane.
    fn pos_at(&self, pid: PaneId, at: Point<Pixels>) -> Option<Pos> {
        let snap = self.cached_snapshots.get(&pid).map(|(_, s)| s.clone())?;
        let (row, col) = self.mouse.bounds.borrow().get(&pid)?.cell_at(at);
        let row = row.min(snap.lines.len().saturating_sub(1));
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
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self.pos_at(pid, ev.position) else {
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
        let end = col_of_char(&line, line.chars().count());
        // First and last cell column that a double or triple click selects.
        let span = match ev.click_count {
            0 | 1 => None,
            2 => {
                let (a, b) = word_range(&line, pos.col);
                let first = col_of_char(&line, a);
                let last = col_of_char(&line, b + 1).saturating_sub(1);
                Some((first, last.max(first)))
            }
            _ => Some((0, end.saturating_sub(1))),
        };
        let cell = (pos.row, col_of_char(&line, pos.col));
        if self.mouse.selected != Some(pid) {
            self.clear_selection();
        }
        let from = span.map_or(cell.1, |(a, _)| a);
        self.edit_selection(pid, |s| s.start_selection(cell.0, from));
        // shortcut: two engine calls, so output between them can move the end down a row;
        // give the engine one call for a span if that ever shows.
        if let Some((_, to)) = span {
            self.edit_selection(pid, |s| s.extend_selection(cell.0, to));
        }
        self.mouse.selected = Some(pid);
        self.mouse.drag = Some((pid, cell));
        self.mouse.caret = span.is_none();
        cx.notify();
    }

    /// Changes a pane's selection. That is not output, so the poll loop must not count it
    /// as pane activity.
    fn edit_selection(&mut self, pid: PaneId, edit: impl FnOnce(&PtySession)) {
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = ptys.get(&pid) else {
            return;
        };
        let before = session.generation();
        edit(session);
        // Output that arrived meanwhile makes a larger step, which the poll loop still sees.
        if self.last_pty_gens.get(&pid) == Some(&before) && session.generation() == before + 1 {
            self.last_pty_gens.insert(pid, before + 1);
        }
    }

    pub(super) fn clear_selection(&mut self) {
        if let Some(pid) = self.mouse.selected.take() {
            self.edit_selection(pid, PtySession::clear_selection);
        }
    }

    /// Focus follows the mouse; never during a divider drag or a selection.
    pub(super) fn mouse_move(&mut self, pid: PaneId, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let selecting = self.mouse.drag.is_some() || ev.pressed_button.is_some();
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
        let Some(pos) = self.pos_at(pid, ev.position) else {
            return;
        };
        let drag = self
            .mouse
            .drag
            .filter(|_| ev.pressed_button == Some(MouseButton::Left));
        let Some((dpid, last)) = drag else {
            let over = self.link_at_pos(pid, pos).map(|_| (pid, pos.row, pos.col));
            if over != self.mouse.hover {
                self.mouse.hover = over;
                cx.notify();
            }
            return;
        };
        let Some((_, snap)) = self.cached_snapshots.get(&pid) else {
            return;
        };
        let line = snap.lines.get(pos.row).map_or("", String::as_str);
        let cell = (pos.row, col_of_char(line, pos.col));
        if dpid == pid && cell != last {
            self.edit_selection(pid, |s| s.extend_selection(cell.0, cell.1));
            self.mouse.drag = Some((pid, cell));
            self.mouse.caret = false;
            cx.notify();
        }
    }

    pub(super) fn mouse_up_left(&mut self, cx: &mut Context<Self>) {
        if self.mouse.drag.take().is_some() && self.mouse.caret {
            self.clear_selection();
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
        let item = cx.read_from_clipboard();
        if let Some(text) = item.as_ref().and_then(|i| i.text()) {
            self.clear_selection();
            self.write_active_pty_each(|s| crate::paste::paste_bytes(&text, s.bracketed_paste()));
        } else if let Some(image) = item.and_then(|i| {
            i.into_entries().find_map(|e| match e {
                gpui::ClipboardEntry::Image(image) => Some(image),
                _ => None,
            })
        }) {
            self.clear_selection();
            self.paste_image(image, cx);
        }
        cx.notify();
    }

    /// The selected text of a pane in view.
    fn selected_text(&self) -> Option<String> {
        let pid = self.mouse.selected?;
        if !self.cached_snapshots.contains_key(&pid) {
            return None;
        }
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        ptys.get(&pid)?.selection_text().filter(|t| !t.is_empty())
    }

    /// Copy the selection to the clipboard; false when nothing is selected.
    fn copy_selection(&self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selected_text() else {
            return false;
        };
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
        if self.wiring.tab.shown() {
            return; // the hidden layout stays as it is
        }
        match action {
            MenuAction::Copy => {
                self.copy_selection(cx);
            }
            MenuAction::Paste => self.paste_clipboard(cx),
            MenuAction::SelectAll => self.select_all_in(pid, cx),
            MenuAction::ClearSelection => self.clear_selection(),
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
        let Some((_, snap)) = self.cached_snapshots.get(&pid) else {
            return;
        };
        let last_row = snap.lines.len().saturating_sub(1);
        let last_col = usize::from(snap.cols).saturating_sub(1);
        if self.mouse.selected != Some(pid) {
            self.clear_selection();
        }
        self.edit_selection(pid, |s| s.start_selection(0, 0));
        self.edit_selection(pid, |s| s.extend_selection(last_row, last_col));
        self.mouse.selected = Some(pid);
        cx.notify();
    }

    /// The right-click menu overlay, if open. A click outside it closes it.
    pub(super) fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (ws, pid, at) = self.mouse.context_menu?;
        let t = self.theme;
        let has_sel = self.selected_text().is_some();
        let mut panel = div()
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(px(180.))
            .py(Space::xs())
            .rounded(Radius::md())
            .bg(t.bg_dropdown())
            .shadow_lg()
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
