//! The find bar of a pane: its field, its matches and the marks it lays over the rows.
use std::time::{Duration, Instant};

use arvine_mux::workspace::PaneId;
use arvine_pty::{find_in_snapshot, Found, Match, Piece, PtySession, ScreenSnapshot};
use gpui::{
    div, prelude::*, px, rgba, AnyElement, Context, KeyDownEvent, MouseButton, Rgba, SharedString,
};

use super::pane_header::HEADER_PX;
use super::sheen::sheen;
use super::terminal_element::Segment;
use super::{icons, tooltips, ArvineView};
use crate::selection::cell_width;
use crate::shortcuts::{is_leader, leader_action, leader_live};
use crate::terminal_input::{map_keystroke, type_key, AppShortcut, InputAction, Typed, MAX_CHARS};
use crate::theme::{Radius, Space, Theme};

/// While output runs, the text is searched again this often at most.
const SEARCH_EVERY: Duration = Duration::from_millis(250);
/// `Found::pushed` jumps by this or more when rows cannot be tracked.
const UNTRACKED: u64 = 1 << 32;

/// The open find bar. It belongs to one pane.
pub(super) struct FindBar {
    pane: PaneId,
    field: Field,
    /// Oldest first, as `PtySession::find` gives them.
    matches: Vec<Match>,
    more: bool,
    /// Position of the current match, counted from the oldest.
    current: Option<usize>,
    /// `Found::pushed` of `matches`, while the view is held on the current match.
    held: Option<u64>,
    /// Where the last search saw the current match in the view, with the text of its rows.
    shown: Vec<(Piece, String)>,
    /// Output generation of the pane that `matches` belong to.
    searched: u64,
    searched_at: Instant,
    /// A timer for the next search is running.
    waiting: bool,
}

/// What a search does to the current match.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Go {
    Newest,
    Older,
    Newer,
    Stay,
}

impl FindBar {
    fn new(pane: PaneId, text: String) -> Self {
        Self {
            pane,
            field: Field {
                text,
                selected: false,
            },
            matches: Vec::new(),
            more: false,
            current: None,
            held: None,
            shown: Vec::new(),
            searched: 0,
            searched_at: Instant::now(),
            waiting: false,
        }
    }

    /// Takes a fresh search result and moves the current match.
    fn take(&mut self, found: Found, go: Go) {
        let len = found.matches.len();
        let newest = len.checked_sub(1);
        let same = self.same_line(&found);
        // Without it, the current match is gone or the hold is off: keep the position.
        self.held = same.map(|_| found.pushed);
        let kept = same.or_else(|| newest.and_then(|last| self.current.map(|i| i.min(last))));
        self.current = match (go, kept) {
            (Go::Newest, _) | (_, None) => newest,
            (Go::Stay, kept) => kept,
            (Go::Older, Some(i)) => Some((i + len - 1) % len),
            (Go::Newer, Some(i)) => Some((i + 1) % len),
        };
        self.matches = found.matches;
        self.more = found.more;
    }

    /// Where `found` has the current match, on a held view: its rows moved up by the new lines.
    fn same_line(&self, found: &Found) -> Option<usize> {
        let moved = found.pushed.checked_sub(self.held?)?;
        if moved >= UNTRACKED {
            return None;
        }
        let mut want = *self.current_pieces().first()?;
        want.row += moved as usize;
        let mut matches = found.matches.iter();
        matches.position(|m| m.pieces.first() == Some(&want))
    }

    /// Searches the pane. A jump shows the current match and holds the view on it, so output
    /// cannot take it away; the user's own scrolling ends the hold.
    fn search(&mut self, session: &PtySession, go: Go) {
        // An empty field finds nothing, and `find` would still copy the whole history.
        let look = |text: &str| match text {
            "" => Found::default(),
            text => session.find(text),
        };
        let mut hold = false;
        if go != Go::Stay {
            // On before the search, so that lines arriving after it are counted.
            hold = !session.in_alternate_screen();
            session.hold_view(hold);
            let found = look(&self.field.text);
            let pushed = found.pushed;
            self.take(found, go);
            if let Some(piece) = self.current_pieces().first() {
                if session.show_found(piece.row, pushed) {
                    self.held = Some(pushed);
                } else {
                    // The row cannot be placed any more: search once more and show it without.
                    self.take(look(&self.field.text), Go::Stay);
                    if let Some(piece) = self.current_pieces().first() {
                        session.show_row(piece.row);
                    }
                }
            }
            hold &= self.current.is_some();
            session.hold_view(hold);
        }
        // Again after a jump: the view has moved.
        let before = session.generation();
        let found = look(&self.field.text);
        let (pushed, offset) = (found.pushed, found.scrollback_offset);
        self.take(found, Go::Stay);
        if hold {
            self.held = Some(pushed);
        } else if self.held.is_none() {
            session.hold_view(false);
        }
        let snap = session.snapshot();
        let unchanged = session.generation() == before;
        // A held or scrolled-back view keeps its lines in place; at the bottom output moves them.
        self.shown = if self.held.is_some() || offset > 0 || unchanged {
            // Only cells that show a hit: at the history limit even a held view moves.
            let drawn = find_in_snapshot(&snap, &self.field.text, cell_width).matches;
            let pieces = self.current_pieces().iter();
            pieces
                .filter_map(|&p| in_view(p, offset, snap.lines.len()))
                .filter(|p| drawn.iter().any(|m| m.pieces.contains(p)))
                .filter_map(|p| Some((p, snap.lines.get(p.row)?.clone())))
                .collect()
        } else {
            Vec::new()
        };
        // Output during the search moves the matches.
        self.searched = if unchanged {
            session.generation()
        } else {
            before
        };
        self.searched_at = Instant::now();
    }

    /// The current match in `snap`; `fresh` when it shows the output that was searched.
    fn current_marks(&self, snap: &ScreenSnapshot, fresh: bool) -> Vec<Piece> {
        // Without a hold only the searched picture is sure to have the match at its place.
        if self.held.is_none() && !fresh {
            return Vec::new();
        }
        // shortcut: after a scroll, a line with the same text at that place is marked until
        // the next search; needs `pushed` in the snapshot to tell them apart.
        let shown = self.shown.iter();
        shown
            .filter(|(p, line)| snap.lines.get(p.row) == Some(line))
            .map(|&(p, _)| p)
            .collect()
    }

    fn current_pieces(&self) -> &[Piece] {
        self.current
            .and_then(|i| self.matches.get(i))
            .map_or(&[], |m| &m.pieces)
    }

    fn counter(&self) -> String {
        if self.field.text.is_empty() {
            return String::new();
        }
        match self.current {
            Some(i) if self.more => format!("{} of 10,000+", i + 1),
            Some(i) => format!("{} of {}", i + 1, self.matches.len()),
            None => "No match".to_string(),
        }
    }
}

/// The one-line text field of the bar.
struct Field {
    text: String,
    /// The whole text is selected: what comes next replaces it.
    selected: bool,
}

impl Field {
    /// Feeds one typing key; true when the text changed.
    fn key(&mut self, key: &str, key_char: Option<&str>, control: bool, alt: bool) -> bool {
        // AltGr arrives as Ctrl+Alt with the letter it types.
        let altgr = control && alt && key_char.is_some();
        let key_char = match key_char {
            None if key == "space" => Some(" "),
            other => other,
        };
        let before = self.text.clone();
        let deletes = key.eq_ignore_ascii_case("backspace");
        let types = key_char.is_some_and(|c| c.chars().any(|c| !c.is_control()));
        if self.selected && (deletes || types) {
            self.selected = false;
            self.text.clear();
            if deletes {
                return !before.is_empty();
            }
        }
        let typed = type_key(
            &mut self.text,
            key,
            key_char,
            control && !altgr,
            alt && !altgr,
        );
        typed == Typed::Edited && self.text != before
    }

    /// Takes the first line of a paste; true when the text changed.
    fn paste(&mut self, pasted: &str) -> bool {
        let line = pasted.split(['\r', '\n']).next().unwrap_or_default();
        let mut line = line.chars().filter(|c| !c.is_control()).peekable();
        if line.peek().is_none() {
            return false;
        }
        let before = self.text.clone();
        if std::mem::take(&mut self.selected) {
            self.text.clear();
        }
        let room = MAX_CHARS.saturating_sub(self.text.chars().count());
        self.text.extend(line.take(room));
        self.text != before
    }
}

/// What a key does while the bar is open.
#[derive(Debug, Clone, Copy, PartialEq)]
enum BarKey {
    Close,
    Older,
    Newer,
    SelectAll,
    Paste,
    Type,
    /// The app handles it: a shortcut or the leader.
    Pass,
    /// Nobody gets it, least of all the program.
    Swallow,
}

fn bar_key(
    key: &str,
    key_char: Option<&str>,
    control: bool,
    shift: bool,
    alt: bool,
    leader_armed: bool,
) -> BarKey {
    let lower = key.to_ascii_lowercase();
    let leader = is_leader(key, control, shift, alt);
    if leader_armed {
        // A second leader would send a NUL to the program.
        let plain = !(control || shift || alt);
        return match leader_action(key) {
            _ if leader => BarKey::Swallow,
            Some(AppShortcut::PasteClipboard) if plain => BarKey::Paste,
            _ => BarKey::Pass,
        };
    }
    if leader {
        return BarKey::Pass;
    }
    match lower.as_str() {
        "escape" => return BarKey::Close,
        "enter" if shift => return BarKey::Newer,
        "enter" => return BarKey::Older,
        "up" if !(control || shift || alt) => return BarKey::Older,
        "down" if !(control || shift || alt) => return BarKey::Newer,
        "v" if control && !shift && !alt => return BarKey::Paste,
        "backspace" => return BarKey::Type,
        _ => {}
    }
    match map_keystroke(key, key_char, control, shift, alt) {
        InputAction::Shortcut(AppShortcut::Find) => BarKey::SelectAll,
        InputAction::Shortcut(AppShortcut::PasteClipboard) => BarKey::Paste,
        InputAction::Shortcut(_) => BarKey::Pass,
        _ if control == alt && (!control || key_char.is_some()) => BarKey::Type,
        _ => BarKey::Swallow,
    }
}

/// A match piece counted from the last screen row, as a row of a view of `lines` rows that is
/// scrolled back by `offset`; none when it is out of view.
fn in_view(piece: Piece, offset: usize, lines: usize) -> Option<Piece> {
    let above_bottom = piece.row.checked_sub(offset)?;
    let row = lines.checked_sub(above_bottom + 1)?;
    Some(Piece { row, ..piece })
}

/// Neutral greys: quiet for a match, strong for the current one.
fn mark_color(current: bool, light: bool) -> Rgba {
    rgba(match (current, light) {
        (false, false) => 0x383838ff,
        (false, true) => 0xdededeff,
        (true, false) => 0xe0e0e0ff,
        (true, true) => 0x303030ff,
    })
}

/// The look of a cell of `segment`, without text; `mark` is set in a match, true in the current one.
fn look(segment: &Segment, mark: Option<bool>, t: &Theme) -> Segment {
    let (mut fg, mut bg) = (segment.fg, segment.bg);
    if let Some(current) = mark {
        let marked = mark_color(current, t.light);
        fg = if bg == Some(fg) {
            marked // hidden text stays hidden
        } else {
            // A see-through color, as inverse text has on glass, would vanish into the mark.
            let solid = Rgba { a: 1., ..fg };
            // The light rule, in both themes: keep the color if it reads, else dark or pale.
            Theme { light: true, ..*t }.readable(solid, marked)
        };
        bg = Some(marked);
    }
    Segment {
        text: String::new(),
        fg,
        bg,
        bold: segment.bold,
        italic: segment.italic,
        underline: segment.underline,
    }
}

/// Splits the rows so that the cells of each piece get a mark; `true` is the current match.
fn lay_marks(rows: &mut [Vec<Segment>], marks: &[(Piece, bool)], t: &Theme) {
    for (index, row) in rows.iter_mut().enumerate() {
        let here: Vec<_> = marks.iter().filter(|(p, _)| p.row == index).collect();
        if here.is_empty() {
            continue;
        }
        let mut out: Vec<Segment> = Vec::new();
        let (mut column, mut mark) = (0, None);
        for segment in row.iter() {
            for ch in segment.text.chars() {
                let width = cell_width(ch);
                // A combining mark keeps the mark of the char it sits on.
                if width > 0 {
                    mark = here
                        .iter()
                        .filter(|(p, _)| {
                            usize::from(p.start) < column + width && usize::from(p.end) > column
                        })
                        .map(|&&(_, current)| current)
                        .max();
                    column += width;
                }
                let mut next = look(segment, mark, t);
                match out.last_mut() {
                    Some(last) if same_look(last, &next) => last.text.push(ch),
                    _ => {
                        next.text.push(ch);
                        out.push(next);
                    }
                }
            }
        }
        *row = out;
    }
}

fn same_look(a: &Segment, b: &Segment) -> bool {
    (a.fg, a.bg, a.bold, a.italic, a.underline) == (b.fg, b.bg, b.bold, b.italic, b.underline)
}

impl ArvineView {
    fn focused_pane(&self) -> Option<PaneId> {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ws = mgr.workspace(mgr.active_workspace_id()?)?;
        Some(ws.active_pane)
    }

    /// Opens the bar on the focused pane, with a one-line selection of it as the text.
    pub(super) fn open_find(&mut self, cx: &mut Context<Self>) {
        if self.wiring.tab.shown() || self.show_view_settings {
            return;
        }
        let Some(pane) = self.focused_pane() else {
            return;
        };
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        if !ptys.contains_key(&pane) {
            return; // no program ever started here
        }
        drop(ptys);
        let selected = self
            .mouse
            .selection
            .filter(|(p, s)| *p == pane && !s.caret)
            .and_then(|(_, s)| {
                let (_, snap) = self.cached_snapshots.get(&pane)?;
                Some(s.extract(&snap.lines, &snap.wrapped))
            })
            .filter(|text| !text.contains('\n') && !text.trim().is_empty());
        self.rename_edit = None;
        self.close_find();
        let mut bar = FindBar::new(pane, String::new());
        bar.field.paste(&selected.unwrap_or_default());
        self.find_bar = Some(bar);
        self.find_search(Go::Newest);
        cx.notify();
    }

    /// Searches the bar's pane; every jump also shows the current match.
    fn find_search(&mut self, go: Go) {
        let Some(bar) = self.find_bar.as_mut() else {
            return;
        };
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        let Some(session) = ptys.get(&bar.pane) else {
            return;
        };
        // A selection holds the pane's picture, which would then not move.
        if go != Go::Stay && self.mouse.selection.is_some_and(|(p, _)| p == bar.pane) {
            self.mouse.selection = None;
        }
        bar.search(session, go);
    }

    /// Closes the bar; a view held for it follows the output again.
    fn close_find(&mut self) {
        let Some(bar) = self.find_bar.take() else {
            return;
        };
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(session) = ptys.get(&bar.pane) {
            session.hold_view(false);
        }
    }

    /// Called on every render: closes a bar whose pane lost the focus, and follows new output.
    pub(super) fn sync_find_bar(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = self.find_bar.as_ref().map(|b| b.pane) else {
            return;
        };
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        let generation = ptys.get(&pane).map(|s| s.generation());
        drop(ptys);
        let focused = !self.wiring.tab.shown() && self.focused_pane() == Some(pane);
        let Some(generation) = generation.filter(|_| focused) else {
            self.close_find();
            return;
        };
        let Some(bar) = self.find_bar.as_mut() else {
            return;
        };
        if bar.searched == generation {
            return;
        }
        let age = bar.searched_at.elapsed();
        if age >= SEARCH_EVERY {
            self.find_search(Go::Stay);
        } else if !bar.waiting {
            // The output may stop now, and no other render would come.
            bar.waiting = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_EVERY - age).await;
                let _ = this.update(cx, |view, cx| {
                    if let Some(bar) = view.find_bar.as_mut() {
                        bar.waiting = false;
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Takes a key for the open bar; true when the app must not see it.
    pub(super) fn find_bar_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(pane) = self.find_bar.as_ref().map(|b| b.pane) else {
            return false;
        };
        if self.show_view_settings || self.focused_pane() != Some(pane) {
            return false;
        }
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        let armed = leader_live(self.leader_armed, Instant::now());
        let key = bar_key(
            &ks.key,
            ks.key_char.as_deref(),
            m.control,
            m.shift,
            m.alt,
            armed,
        );
        match key {
            BarKey::Pass => return false,
            BarKey::Close if self.show_menu => return false,
            BarKey::Close => self.close_find(),
            BarKey::Older => self.find_search(Go::Older),
            BarKey::Newer => self.find_search(Go::Newer),
            BarKey::Swallow => {}
            BarKey::SelectAll | BarKey::Paste | BarKey::Type => {
                let pasted = (key == BarKey::Paste)
                    .then(|| cx.read_from_clipboard().and_then(|item| item.text()))
                    .flatten();
                let Some(bar) = self.find_bar.as_mut() else {
                    return false;
                };
                let changed = match key {
                    BarKey::Paste => pasted.is_some_and(|text| bar.field.paste(&text)),
                    BarKey::Type => {
                        bar.field
                            .key(&ks.key, ks.key_char.as_deref(), m.control, m.alt)
                    }
                    _ => {
                        bar.field.selected = true;
                        false
                    }
                };
                if changed {
                    self.find_search(Go::Newest);
                }
            }
        }
        self.leader_armed = None;
        cx.notify();
        true
    }

    /// Lays the marks of the bar's matches over the rows drawn for its pane.
    pub(super) fn mark_matches(
        &self,
        pid: PaneId,
        snap: &ScreenSnapshot,
        rows: &mut [Vec<Segment>],
    ) {
        let Some(bar) = self.find_bar.as_ref().filter(|b| b.pane == pid) else {
            return;
        };
        let drawn = find_in_snapshot(snap, &bar.field.text, cell_width);
        let mut marks: Vec<(Piece, bool)> = drawn
            .matches
            .into_iter()
            .flat_map(|m| m.pieces)
            .map(|piece| (piece, false))
            .collect();
        let fresh = self.cached_snapshots.get(&pid).map(|(g, _)| *g) == Some(bar.searched);
        let current = bar.current_marks(snap, fresh).into_iter();
        marks.extend(current.map(|p| (p, true)));
        lay_marks(rows, &marks, &self.theme);
    }

    /// The bar at the top right of its pane, over the terminal.
    pub(super) fn render_find_bar(
        &self,
        pid: PaneId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let bar = self.find_bar.as_ref().filter(|b| b.pane == pid)?;
        let t = self.theme;
        let (selected_bg, selected_fg) = t.selection();
        let text = div()
            .whitespace_nowrap()
            .when(bar.field.selected, |el| {
                el.bg(selected_bg).text_color(selected_fg)
            })
            .child(SharedString::from(bar.field.text.clone()));
        let button = |id: &'static str, tip: &'static str| {
            div()
                .id((id, pid))
                .px(Space::xs())
                .rounded(Radius::md())
                .cursor_pointer()
                .hover(|el| el.bg(t.list_hover()))
                .tooltip(tooltips::tip(t, tip.to_string()))
        };
        let jump = |id, tip, label: &'static str, go: Go| {
            button(id, tip)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.find_search(go);
                        cx.notify();
                    }),
                )
                .child(label)
        };
        let older = jump("find-older", "Older match (Enter)", "↑", Go::Older);
        let newer = jump("find-newer", "Newer match (Shift+Enter)", "↓", Go::Newer);
        let close = button("find-close", "Close (Esc)")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_find();
                    cx.notify();
                }),
            )
            .child(icons::icon(icons::CLOSE, 12., t.text_secondary()));
        let panel = div()
            .absolute()
            .top(px(HEADER_PX) + Space::xs())
            .right(Space::sm())
            .occlude()
            .flex()
            .flex_row()
            .items_center()
            .gap(Space::xs())
            .px(Space::sm())
            .py(Space::xs())
            .rounded(Radius::md())
            .bg(t.bg_dropdown())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .text_xs()
            .text_color(t.text_primary())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(sheen(Radius::md() - px(1.), t.light))
            .child(
                // The end of a long text stays in view, with the caret.
                // shortcut: a count of chars stands for the width, so a long run of wide
                // letters can push the caret out of view; measure the text if that shows.
                div()
                    .w(px(160.))
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .when(bar.field.text.chars().count() > 22, |el| el.justify_end())
                    .child(text)
                    .child("█"),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .text_color(t.text_muted())
                    .child(bar.counter()),
            )
            .child(older)
            .child(newer)
            .child(close);
        Some(panel.into_any_element())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_find_hold.rs"]
mod selfcheck_find_hold;
#[cfg(test)]
mod tests;
