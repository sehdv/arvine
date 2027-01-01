//! Mouse input glue for terminal panes. Pure logic lives in the sibling modules.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId};
use arvine_pty::ScreenSnapshot;
use gpui::{
    anchored, div, prelude::*, px, AnyElement, ClipboardItem, Context, Div, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollDelta, ScrollEvent, Stateful,
    Window,
};

use super::terminal_element::{highlight_segments, Grids, Segment};
use super::ArvineView;
use crate::context_menu::{menu_entries, MenuAction};
use crate::links::link_at;
use crate::selection::{char_at_col, select_all, word_range, Pos, Selection};
use crate::theme::{Radius, Space, Theme};
use crate::wheel::{vertical_step, wheel_to_lines, WheelDelta};

#[derive(Default)]
pub(super) struct MouseState {
    pub selection: Option<(PaneId, Selection)>,
    /// Open right-click menu: workspace, pane and window position.
    context_menu: Option<(WorkspaceId, PaneId, Point<Pixels>)>,
    dragging: bool,
    /// Painted cell grid per pane, written by the terminal element.
    pub bounds: Grids,
    /// Link under the pointer: pane, row and char index.
    hover: Option<(PaneId, usize, usize)>,
    /// When a selection was last copied, or the copy key repeated after it.
    copied: Option<Instant>,
}

impl MouseState {
    /// The pane whose picture must not be replaced: the one with the selection, caret included.
    /// A selection whose picture is gone, hidden or of another size ends here, so its rows can
    /// never point into a newer picture. So does a finished one that covers no visible character.
    pub fn held(
        &mut self,
        shown: &[PaneId],
        pictures: &BTreeMap<PaneId, (u64, Arc<ScreenSnapshot>)>,
        sizes: &BTreeMap<PaneId, (u16, u16)>,
    ) -> Option<PaneId> {
        let (pid, sel) = self.selection?;
        let fits = shown.contains(&pid)
            && pictures.get(&pid).is_some_and(|(_, s)| {
                sizes.get(&pid).is_none_or(|&size| size == (s.cols, s.rows))
                    && (self.dragging || covers_text(sel, &s.lines))
            });
        if !fits {
            self.selection = None;
            self.dragging = false;
        }
        fits.then_some(pid)
    }

    /// Copying ends the selection. Its text, read from the held picture, when there is any.
    fn take_copy(
        &mut self,
        pictures: &BTreeMap<PaneId, (u64, Arc<ScreenSnapshot>)>,
    ) -> Option<String> {
        self.dragging = false;
        let (pid, sel) = self.selection.take()?;
        let (_, snap) = pictures.get(&pid)?;
        Some(sel.extract(&snap.lines, &snap.wrapped))
            .filter(|text| !text.is_empty())
            .inspect(|_| self.copied = Some(Instant::now()))
    }

    /// True right after a selection was copied: a repeated or held copy key must not replace
    /// that text with the whole buffer. Each repeat starts the two seconds anew.
    fn copied_again(&mut self, now: Instant) -> bool {
        let again = self
            .copied
            .is_some_and(|at| now.duration_since(at) < Duration::from_secs(2));
        self.copied = again.then_some(now);
        again
    }

    /// A drag whose release never arrived: the pointer moves without the left button.
    fn missed_release(&self, pressed: Option<MouseButton>) -> bool {
        self.dragging && pressed != Some(MouseButton::Left)
    }

    /// End the drag and drop a caret; true when one was dropped.
    fn release(&mut self) -> bool {
        self.dragging = false;
        let caret = self.selection.is_some_and(|(_, s)| s.caret);
        if caret {
            self.selection = None;
        }
        caret
    }

    /// Highlighted row when it holds the selection or the hovered link.
    pub fn row_highlight(
        &self,
        pid: PaneId,
        row: usize,
        line: &str,
        t: &Theme,
    ) -> Option<Vec<Segment>> {
        let sel = self
            .selection
            .as_ref()
            .filter(|(p, _)| *p == pid)
            .and_then(|(_, s)| s.row_span(row, line.chars().count()));
        let link = self
            .hover
            .filter(|(p, r, _)| *p == pid && *r == row)
            .and_then(|(_, _, i)| link_at(line, i))
            .map(|l| (l.start, l.end));
        (sel.is_some() || link.is_some()).then(|| highlight_segments(line, sel, link, t))
    }
}

/// True when the highlight of `sel` holds a character that is not whitespace.
fn covers_text(sel: Selection, lines: &[String]) -> bool {
    lines.iter().enumerate().any(|(row, line)| {
        sel.row_span(row, line.chars().count())
            .is_some_and(|(a, b)| line.chars().take(b).skip(a).any(|c| !c.is_whitespace()))
    })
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
    /// A vertical wheel step over a pane scrolls that pane's history (not while modal overlays
    /// are open) and never reaches the row of panes. A sideways step is the row's.
    pub(super) fn wheel_pane(&mut self, pid: PaneId, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let (x, y, delta) = match ev.delta {
            ScrollDelta::Lines(p) => (p.x, p.y, WheelDelta::Lines(p.y)),
            ScrollDelta::Pixels(p) => (
                f32::from(p.x),
                f32::from(p.y),
                WheelDelta::Pixels(f32::from(p.y)),
            ),
        };
        if !vertical_step(x, y) {
            return;
        }
        cx.stop_propagation();
        if self.show_palette || self.show_menu || self.show_view_settings {
            return;
        }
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
    pub(super) fn mouse_move(&mut self, pid: PaneId, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.mouse.missed_release(ev.pressed_button) {
            self.mouse_up_left(cx);
        }
        let selecting = self.mouse.dragging || ev.pressed_button.is_some();
        let active = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
                .and_then(|id| mgr.workspace(id))
                .map(|w| w.active_pane)
        };
        // An open find bar keeps the focus on its pane until a click or a command moves it.
        if active.is_some_and(|a| {
            self.find_bar.is_none()
                && crate::hover::should_hover_focus(a, pid, self.is_dragging(), selecting)
        }) {
            self.canvas_scroll.hovered = Some(pid);
            self.focus_pane_by_id(pid);
            cx.notify();
        }
        let Some(pos) = self.pos_at(pid, ev.position) else {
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
        self.mouse.release();
        // The next render lets a pane with a mark over no text go.
        cx.notify();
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
            self.mouse.selection = None;
            if !self.ask_before_paste(&text, cx) {
                self.write_active_pty_each(|s| {
                    crate::paste::paste_bytes(&text, s.bracketed_paste())
                });
            }
        } else if let Some(image) = item.and_then(|i| {
            i.into_entries().find_map(|e| match e {
                gpui::ClipboardEntry::Image(image) => Some(image),
                _ => None,
            })
        }) {
            self.mouse.selection = None;
            self.paste_image(image, cx);
        }
        cx.notify();
    }

    /// Copy the selection to the clipboard and end it; false when there was no text to copy.
    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.mouse.take_copy(&self.cached_snapshots);
        cx.notify();
        let Some(text) = text else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    /// Ctrl+Shift+C: the selection if there is one, otherwise the whole buffer as before.
    pub(super) fn copy_selection_or_buffer(&mut self, cx: &mut Context<Self>) {
        let repeat = self.mouse.copied_again(Instant::now());
        if !self.copy_selection(cx) && !repeat {
            self.copy_active_buffer(cx);
        }
    }

    fn open_context_menu(&mut self, pid: PaneId, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(ws) = self.focus_pane_by_id(pid) {
            self.mouse.context_menu = Some((ws, pid, at));
            cx.notify();
        }
    }

    pub(super) fn context_menu_open(&self) -> bool {
        self.mouse.context_menu.is_some()
    }

    /// Esc closes the context menu first; true when it did.
    pub(super) fn escape_closes_menu(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.mouse.context_menu.is_none() || !ev.keystroke.key.eq_ignore_ascii_case("escape") {
            return false;
        }
        self.close_context_menu();
        cx.notify();
        true
    }

    pub(super) fn close_context_menu(&mut self) {
        self.mouse.context_menu = None;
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
            MenuAction::ClearSelection => self.mouse.selection = None,
            MenuAction::SplitRight => {
                self.split_pane_by_id(ws, pid, SplitAxis::Horizontal, window, cx)
            }
            MenuAction::SplitDown => {
                self.split_pane_by_id(ws, pid, SplitAxis::Vertical, window, cx)
            }
            MenuAction::ClosePane => self.ask_or_close_pane(ws, pid, window, cx),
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
            .min_w(px(180.))
            .p(Space::xs())
            .rounded(Radius::md())
            .bg(t.bg_dropdown())
            .shadow_lg()
            .border_1()
            .border_color(t.border())
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        for e in menu_entries(has_sel) {
            if e.divider {
                panel = panel.child(div().my(Space::xs()).h(px(1.)).bg(t.border()));
            }
            let mut row = div()
                .id(e.label)
                .px(px(10.))
                .py(px(6.))
                .rounded(Radius::sm())
                .text_size(px(13.))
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
                // Nothing below gets the press, the pointer or the wheel.
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| close(this, cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| close(this, cx)),
                )
                .child(
                    anchored()
                        .position(at)
                        .snap_to_window_with_margin(Space::xs())
                        .child(panel),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of pane 1 or 2, always 80x24.
    fn picture(pid: PaneId) -> (PaneId, (u64, Arc<ScreenSnapshot>)) {
        let snap = ScreenSnapshot {
            cols: 80,
            rows: 24,
            lines: Vec::new(),
            styled_lines: Vec::new(),
            wrapped: Vec::new(),
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: true,
            cursor_shape: arvine_pty::CursorShape::Block,
            scrollback_offset: 0,
            alive: true,
        };
        (pid, (0, Arc::new(snap)))
    }

    /// Pane 1 with these rows.
    fn pictures(rows: &[&str]) -> BTreeMap<PaneId, (u64, Arc<ScreenSnapshot>)> {
        let (pid, (g, mut snap)) = picture(1);
        let snap_mut = Arc::make_mut(&mut snap);
        snap_mut.lines = rows.iter().map(|r| r.to_string()).collect();
        snap_mut.wrapped = vec![false; rows.len()];
        BTreeMap::from([(pid, (g, snap))])
    }

    fn row_mark(row: usize, last_col: usize) -> Selection {
        Selection::span(Pos { row, col: 0 }, Pos { row, col: last_col })
    }

    #[test]
    fn copying_ends_the_selection_and_gives_the_held_text() {
        let pictures = pictures(&["marked text", "      "]);
        let caret = Selection::caret(Pos { row: 0, col: 2 });
        // name, selection, copied text
        let cases = [
            ("mark", Some((1, row_mark(0, 5))), Some("marked")),
            ("mark of blanks", Some((1, row_mark(1, 3))), None),
            ("caret", Some((1, caret)), None),
            ("no selection", None, None),
            ("no picture", Some((2, row_mark(0, 5))), None),
        ];
        for (name, selection, copied) in cases {
            for dragging in [false, true] {
                let mut mouse = MouseState {
                    selection,
                    dragging,
                    ..MouseState::default()
                };
                assert_eq!(mouse.take_copy(&pictures).as_deref(), copied, "{name}");
                assert_eq!(mouse.selection, None, "{name}");
                assert!(!mouse.dragging, "{name}");
            }
        }
    }

    #[test]
    fn only_a_copy_that_gave_text_is_remembered() {
        let pictures = pictures(&["marked text", "      "]);
        // name, selection, remembered
        let cases = [
            ("mark", Some((1, row_mark(0, 5))), true),
            ("mark of blanks", Some((1, row_mark(1, 3))), false),
            ("no selection", None, false),
            ("no picture", Some((2, row_mark(0, 5))), false),
        ];
        for (name, selection, remembered) in cases {
            let mut mouse = MouseState {
                selection,
                ..MouseState::default()
            };
            mouse.take_copy(&pictures);
            assert_eq!(mouse.copied.is_some(), remembered, "{name}");
            assert_eq!(mouse.copied_again(Instant::now()), remembered, "{name}");
        }
    }

    #[test]
    fn the_copy_key_repeats_for_two_seconds_after_a_copied_selection() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        // name, copied, pressed at, repeat
        let cases = [
            ("nothing copied", None, 0, false),
            ("same moment", Some(0), 0, true),
            ("shortly after", Some(0), 1900, true),
            ("last moment", Some(0), 1999, true),
            ("two seconds later", Some(0), 2000, false),
            ("much later", Some(0), 60_000, false),
        ];
        for (name, copied, pressed, repeat) in cases {
            let mut mouse = MouseState {
                copied: copied.map(at),
                ..MouseState::default()
            };
            assert_eq!(mouse.copied_again(at(pressed)), repeat, "{name}");
            assert_eq!(mouse.copied, repeat.then(|| at(pressed)), "{name}");
        }
    }

    #[test]
    fn a_held_copy_key_never_gets_through() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        let mut mouse = MouseState {
            copied: Some(base),
            ..MouseState::default()
        };
        for ms in (500..=10_000).step_by(30) {
            assert!(mouse.copied_again(at(ms)), "held for {ms} ms");
        }
        // The last press of the loop was at 9980 ms.
        assert!(!mouse.copied_again(at(11_980)));
        assert!(!mouse.copied_again(at(11_981)));
    }

    #[test]
    fn a_move_without_the_left_button_ends_a_drag_as_a_release_does() {
        let mark = Some((1, row_mark(0, 5)));
        let caret = Some((1, Selection::caret(Pos { row: 0, col: 2 })));
        let left = Some(MouseButton::Left);
        let right = Some(MouseButton::Right);
        // name, selection, dragging, button held during the move, missed, selection after
        let cases = [
            ("mark", mark, true, None, true, mark),
            ("caret", caret, true, None, true, None),
            ("mark, other button", mark, true, right, true, mark),
            ("caret, other button", caret, true, right, true, None),
            ("no selection left", None, true, None, true, None),
            ("no drag", mark, false, None, false, mark),
            ("no drag, no selection", None, false, None, false, None),
            ("mark, still down", mark, true, left, false, mark),
            ("caret, still down", caret, true, left, false, caret),
        ];
        for (name, selection, dragging, button, missed, after) in cases {
            let mut mouse = MouseState {
                selection,
                dragging,
                ..MouseState::default()
            };
            assert_eq!(mouse.missed_release(button), missed, "{name}");
            if missed {
                assert_eq!(mouse.release(), after != selection, "{name}");
            }
            assert_eq!(mouse.selection, after, "{name}");
            assert_eq!(mouse.dragging, dragging && !missed, "{name}");
        }
    }

    #[test]
    fn a_finished_mark_without_visible_text_holds_nothing() {
        let rows = ["ab cd", "", "   ", "日本 語", "", "  ", "end"];
        let span = |(row, col): (usize, usize), (to_row, to_col): (usize, usize)| {
            Selection::span(
                Pos { row, col },
                Pos {
                    row: to_row,
                    col: to_col,
                },
            )
        };
        // name, rows of the picture, selection, covers text
        let cases: [(&str, &[&str], Selection, bool); 14] = [
            ("word", &rows, span((0, 0), (0, 1)), true),
            ("one character", &rows, span((0, 4), (0, 4)), true),
            ("blank between words", &rows, span((0, 2), (0, 2)), false),
            ("blank and the next word", &rows, span((0, 2), (0, 3)), true),
            ("empty row", &rows, span((1, 0), (1, 0)), false),
            ("right of a row's end", &rows, span((0, 5), (0, 40)), false),
            (
                "only the last row has text",
                &rows,
                span((4, 0), (6, 0)),
                true,
            ),
            (
                "dragged upwards onto text",
                &rows,
                span((2, 1), (0, 4)),
                true,
            ),
            ("several blank rows", &rows, span((4, 0), (5, 1)), false),
            (
                "every row of an empty picture",
                &[],
                span((0, 0), (23, 79)),
                false,
            ),
            ("wide character", &rows, span((3, 1), (3, 1)), true),
            ("last wide character", &rows, span((3, 3), (3, 3)), true),
            (
                "blank between wide characters",
                &rows,
                span((3, 2), (3, 2)),
                false,
            ),
            (
                "caret on text",
                &rows,
                Selection::caret(Pos { row: 0, col: 0 }),
                false,
            ),
        ];
        for (name, rows, sel, text) in cases {
            for dragging in [true, false] {
                let mut mouse = MouseState {
                    selection: Some((1, sel)),
                    dragging,
                    ..MouseState::default()
                };
                let holds = dragging || text;
                let held = mouse.held(&[1], &pictures(rows), &BTreeMap::new());
                assert_eq!(held, holds.then_some(1), "{name}, dragging {dragging}");
                assert_eq!(mouse.selection, holds.then_some((1, sel)), "{name}");
                assert_eq!(mouse.dragging, dragging, "{name}");
            }
        }
    }

    #[test]
    fn only_a_selection_on_a_shown_picture_of_the_right_size_holds() {
        let at = Pos { row: 3, col: 4 };
        let caret = Some(Selection::caret(at));
        let marked = Some(Selection::span(Pos { row: 0, col: 0 }, at));
        let fit = Some((80, 24));
        // name, selection in pane 1, shown, pictured, size of pane 1, holds
        type Case<'a> = (
            &'a str,
            Option<Selection>,
            &'a [PaneId],
            &'a [PaneId],
            Option<(u16, u16)>,
            bool,
        );
        let cases: [Case; 10] = [
            ("no selection", None, &[1], &[1], fit, false),
            ("caret", caret, &[1], &[1], fit, true),
            ("marked text", marked, &[1], &[1], fit, true),
            ("pane not shown", marked, &[2], &[1, 2], fit, false),
            ("no picture", marked, &[1], &[2], fit, false),
            ("other cols", marked, &[1], &[1], Some((81, 24)), false),
            ("other rows", caret, &[1], &[1], Some((80, 23)), false),
            ("no size entry", marked, &[1], &[1], None, true),
            (
                "another pane shown too",
                marked,
                &[2, 1],
                &[1, 2],
                fit,
                true,
            ),
            ("nothing shown", caret, &[], &[], fit, false),
        ];
        for (name, sel, shown, pictured, size, holds) in cases {
            let mut mouse = MouseState {
                selection: sel.map(|s| (1, s)),
                dragging: true,
                ..MouseState::default()
            };
            let pictures = pictured.iter().map(|&p| picture(p)).collect();
            let sizes = size.map(|s| (1, s)).into_iter().collect();
            let held = mouse.held(shown, &pictures, &sizes);
            assert_eq!(held, holds.then_some(1), "{name}");
            let kept = sel.filter(|_| holds).map(|s| (1, s));
            assert_eq!(mouse.selection, kept, "{name}");
            // Without a selection there is nothing to end.
            assert_eq!(mouse.dragging, holds || sel.is_none(), "{name}");
        }
    }
}
