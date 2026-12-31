//! The terminal emulator behind a pane: output bytes in; screen, scrollback and replies out.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Grid, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode, MIN_COLUMNS, MIN_SCREEN_LINES};
use alacritty_terminal::vte::ansi::{Color, CursorShape as AnsiShape, NamedColor, Processor};

use crate::{xterm256_to_rgb, CellColor, ScreenSnapshot, StyledSpan};

/// Added to `pushed` when rows can no longer be told apart: more than any history holds.
const LOST: u64 = 1 << 32;
/// Bytes fed at once while the view is held, and the spare history lines for them.
const SLICE: usize = 1000;
/// Put on the newest history row to find it again; output never leaves a NUL in a cell.
const MARK: char = '\0';

// The path makes the file resolve also where a test includes this one through `#[path]`.
#[path = "marks.rs"]
mod marks;
#[path = "reflow.rs"]
mod reflow;

/// Keeps text replies only; clipboard, title, color and size events are dropped.
pub(crate) struct Replies(Sender<String>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            let _ = self.0.send(text);
        }
    }
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Size {
    /// Clamped to the smallest grid the emulator handles: a wide char in one column never fits.
    fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols: usize::from(cols).max(MIN_COLUMNS),
            rows: usize::from(rows).max(MIN_SCREEN_LINES),
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

pub(crate) struct Emulator {
    pub(crate) term: Term<Replies>,
    processor: Processor,
    marks: marks::Marks,
    replies: Receiver<String>,
    /// Lines the view is scrolled back. The grid's own offset stays 0: it also moves for scrolls
    /// that put nothing into the history.
    offset: usize,
    /// Output keeps the view on its lines, also from the bottom.
    hold: bool,
    /// Lines that moved into the history while held, plus a `LOST` for each break.
    pushed: u64,
    scrollback_lines: usize,
    /// Size asked for, which the grid may exceed (see `Size::new`).
    cols: u16,
    rows: u16,
}

impl Emulator {
    pub fn new(cols: u16, rows: u16, scrollback_lines: usize) -> Self {
        let (tx, replies) = channel();
        let config = Config {
            scrolling_history: scrollback_lines,
            kitty_keyboard: false,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &Size::new(cols, rows), Replies(tx)),
            processor: Processor::new(),
            marks: marks::Marks::default(),
            replies,
            offset: 0,
            hold: false,
            pushed: 0,
            scrollback_lines,
            cols,
            rows,
        }
    }

    /// Feeds output and returns the replies to send to the program.
    #[must_use]
    pub fn advance(&mut self, mut bytes: &[u8]) -> String {
        let mut replies = String::new();
        // In slices while held, so the lines of one fit the spare history.
        // shortcut: a slice border inside a synchronized update or on the alternate screen drops
        // the repaint memory of the marks, as a read border does; feed the marks whole if it shows.
        while self.hold && bytes.len() > SLICE {
            let (slice, rest) = bytes.split_at(SLICE);
            replies += &self.feed(|e| e.marks.advance(&mut e.processor, &mut e.term, slice));
            bytes = rest;
        }
        replies + &self.feed(|e| e.marks.advance(&mut e.processor, &mut e.term, bytes))
    }

    /// Runs `output`, keeps a scrolled-back view on its lines and returns the replies.
    fn feed(&mut self, output: impl FnOnce(&mut Self)) -> String {
        if self.hold {
            return self.feed_held(output);
        }
        let before = self.term.grid().history_size();
        if self.offset > 0 {
            // Room to see how many lines enter a full history. More than fit here would scroll
            // the view's lines out anyway.
            let room = self.scrollback_lines.saturating_mul(2);
            self.term.grid_mut().update_history(room);
        }
        output(self);
        if self.offset > 0 {
            self.offset += self.term.grid().history_size().saturating_sub(before);
        }
        // The alternate screen has no history; the primary one is trimmed once it is back.
        if !self.alternate_screen() {
            self.term.grid_mut().update_history(self.scrollback_lines);
        }
        self.offset = self.offset.min(self.term.grid().history_size());
        self.replies.try_iter().collect()
    }

    /// `feed` while held: counts the lines that enter the history and moves the view with them.
    fn feed_held(&mut self, output: impl FnOnce(&mut Self)) -> String {
        let alternate = self.alternate_screen();
        let before = self.term.grid().history_size();
        // The newest history row's first cell, as it was before it got the mark.
        let mut marked = None;
        // The history size that shows more lines came than could be counted.
        let mut max = 0;
        if !alternate {
            // A synchronized update is applied all at once, however long it is.
            let room = if self.sync_deadline().is_some() {
                self.scrollback_lines
                    .saturating_add(self.term.grid().screen_lines())
            } else {
                // A slice of line feeds pushes a line per byte and must still be counted.
                SLICE + 1
            };
            // Never below the limit: nothing that would be kept without the hold is dropped.
            max = before.saturating_add(room).max(self.scrollback_lines);
            let grid = self.term.grid_mut();
            grid.update_history(max);
            if before > 0 {
                let cell = &mut grid[Line(-1)][Column(0)];
                marked = Some(cell.clone());
                cell.push_zerowidth(MARK);
            }
        }
        output(self);
        let mut lost = self.alternate_screen() != alternate;
        let mut moved = 0;
        let mut uncounted = false;
        if !alternate {
            self.on_primary(|e| {
                let limit = e.scrollback_lines;
                let grid = e.term.grid_mut();
                let history = grid.history_size();
                moved = history.saturating_sub(before);
                uncounted = history == max;
                if let Some(cell) = marked {
                    let has_mark = |grid: &Grid<Cell>, up: usize| {
                        let cell = &grid[Line(-(up as i32))][Column(0)];
                        cell.zerowidth().is_some_and(|marks| marks.contains(&MARK))
                    };
                    let expected = moved + 1;
                    let found = if expected <= history && has_mark(grid, expected) {
                        Some(expected)
                    } else {
                        // Cleared or reset, unless more lines came than there was room for.
                        lost |= !uncounted;
                        (1..=history).find(|&up| has_mark(grid, up))
                    };
                    if let Some(up) = found {
                        grid[Line(-(up as i32))][Column(0)] = cell;
                    }
                }
                grid.update_history(limit);
            });
        }
        // Also when this output left the alternate screen: an earlier one may have left the
        // primary history above its limit.
        if !self.alternate_screen() {
            self.term.grid_mut().update_history(self.scrollback_lines);
        }
        if uncounted {
            // Past the history, so the view goes to its oldest line.
            self.offset = self.term.grid().history_size();
        } else if !lost || self.offset > 0 {
            self.offset += moved;
        }
        self.offset = self.offset.min(self.term.grid().history_size());
        if lost {
            self.hold_view(false);
        } else if uncounted {
            // Too many to count, and still held.
            // shortcut: a history that is cleared and then filled past this size in one update
            // counts as this too, until the emulator reports a clear.
            self.pushed += LOST;
        } else {
            self.pushed += moved as u64;
        }
        self.replies.try_iter().collect()
    }

    /// While on, output keeps the same lines in view, also from the bottom. A scroll, a resize, a
    /// reset, a cleared history and a switch of screens turn it off. At the history limit the view
    /// stays at the oldest line. Without a history there is nothing to hold.
    pub fn hold_view(&mut self, on: bool) {
        let on = on && self.scrollback_lines > 0;
        if on != self.hold {
            self.hold = on;
            self.pushed += LOST;
        }
    }

    /// See `Found::pushed`.
    pub fn pushed(&self) -> u64 {
        self.pushed
    }

    /// Lines that moved into the history since `pushed` was read; None when the hold is off or they
    /// could not all be tracked.
    pub fn pushed_since(&self, pushed: u64) -> Option<usize> {
        let lines = self.pushed.checked_sub(pushed)?;
        if !self.hold || lines >= LOST {
            return None;
        }
        usize::try_from(lines).ok()
    }

    /// Runs a `scroll` that is not the user's, so it ends no hold.
    pub fn keep_hold(&mut self, scroll: impl FnOnce(&mut Self) -> bool) -> bool {
        let hold = std::mem::replace(&mut self.hold, false);
        let done = scroll(self);
        self.hold = hold;
        done
    }

    /// When the pending synchronized update must be shown; None when there is none.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.processor.sync_timeout().sync_timeout()
    }

    /// Shows the output held by a synchronized update; returns replies like `advance`.
    #[must_use]
    pub fn flush_sync(&mut self) -> String {
        self.feed(|e| e.processor.stop_sync(&mut e.term))
    }

    /// A changed size re-wraps the primary screen and returns the view to the bottom.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        self.scroll_to_bottom();
        (self.cols, self.rows) = (cols, rows);
        let size = Size::new(cols, rows);
        let grid = self.term.grid();
        if (grid.columns(), grid.screen_lines()) == (size.cols, size.rows) {
            return;
        }
        if !self.alternate_screen() {
            self.marks.resized();
        }
        self.on_primary(|e| {
            let primary = e.take_grid();
            // Sets the tabs and the scroll region; the grids it resizes here are empty.
            e.term.resize(Size::new(cols, rows));
            *e.term.grid_mut() = reflow::resized(primary, &size, e.scrollback_lines);
        });
        if self.alternate_screen() {
            self.term.grid_mut().resize(false, size.rows, size.cols);
        }
    }

    /// Runs `change` with the primary grid active, also while the alternate one is shown.
    fn on_primary(&mut self, change: impl FnOnce(&mut Self)) {
        // The primary grid is only reachable while it is active, and activating the alternate
        // one clears it, so that one is set aside.
        let alternate = self.alternate_screen().then(|| {
            let grid = self.take_grid();
            self.term.swap_alt();
            grid
        });
        change(self);
        if let Some(grid) = alternate {
            // This saves the primary cursor, which entering the alternate screen did as well.
            self.term.swap_alt();
            *self.term.grid_mut() = grid;
        }
    }

    /// To set when input is sent to the program; takes no lock of the emulator.
    pub fn input(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        self.marks.input()
    }

    /// Input is going to the program, as a session says it.
    #[cfg(test)]
    pub fn typed(&mut self) {
        self.input()
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Takes the active grid and leaves an empty one.
    fn take_grid(&mut self) -> Grid<Cell> {
        let grid = self.term.grid_mut();
        let empty = Grid::new(grid.screen_lines(), grid.columns(), 0);
        std::mem::replace(grid, empty)
    }

    pub fn scroll_up(&mut self, lines: usize) {
        self.hold_view(false);
        let history = self.term.grid().history_size();
        self.offset = self.offset.saturating_add(lines).min(history);
    }

    pub fn scroll_down(&mut self, lines: usize) {
        self.hold_view(false);
        self.offset = self.offset.saturating_sub(lines);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.hold_view(false);
        self.offset = 0;
    }

    /// Scrolls the nearest prompt above the view into its first row; false when there is none.
    pub fn previous_prompt(&mut self) -> bool {
        self.hold_view(false);
        let grid = self.term.grid();
        let above = grid.topmost_line().0..-(self.offset as i32);
        let line = above
            .rev()
            .find(|&line| marks::begins_prompt(&grid[Line(line)]));
        if let Some(line) = line {
            self.offset = -line as usize;
        }
        line.is_some()
    }

    /// Scrolls the nearest prompt below the view's first row into it, or as near as the bottom
    /// allows. Without one, goes to the bottom and returns false.
    pub fn next_prompt(&mut self) -> bool {
        self.hold_view(false);
        let grid = self.term.grid();
        let mut below = 1 - self.offset as i32..=grid.bottommost_line().0;
        let line = below.find(|&line| marks::begins_prompt(&grid[Line(line)]));
        self.offset = line.map_or(0, |line| (-line).max(0) as usize);
        line.is_some()
    }

    pub fn scrollback_offset(&self) -> usize {
        self.offset
    }

    pub fn alternate_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    pub fn snapshot(&self, alive: bool) -> ScreenSnapshot {
        let cursor = &self.term.grid().cursor;
        let shape = self.term.cursor_style().shape;
        ScreenSnapshot {
            cols: self.cols,
            rows: self.rows,
            lines: self.visible_rows().map(row_text).collect(),
            styled_lines: self.styled_lines(),
            wrapped: self.visible_rows().map(is_wrapped).collect(),
            cursor_row: cursor.point.line.0 as u16,
            // One past the last column while the next char is due to wrap.
            cursor_col: cursor.point.column.0 as u16 + u16::from(cursor.input_needs_wrap),
            cursor_visible: self.term.mode().contains(TermMode::SHOW_CURSOR)
                && shape != AnsiShape::Hidden,
            cursor_shape: shape.into(),
            scrollback_offset: self.scrollback_offset(),
            alive,
        }
    }

    pub fn styled_lines(&self) -> Vec<Vec<StyledSpan>> {
        self.visible_rows().map(row_spans).collect()
    }

    /// Last `max_lines` lines of history plus screen, oldest first, trailing blanks dropped.
    pub fn tail(&self, max_lines: usize) -> Vec<String> {
        let grid = self.term.grid();
        let mut out: Vec<String> = (grid.topmost_line().0..=grid.bottommost_line().0)
            .rev()
            .map(|line| row_text(&grid[Line(line)]))
            .skip_while(|text| text.trim().is_empty())
            .take(max_lines)
            .collect();
        out.reverse();
        out
    }

    fn visible_rows(&self) -> impl Iterator<Item = &Row<Cell>> {
        let grid = self.term.grid();
        let top = -(self.offset as i32);
        (top..top + grid.screen_lines() as i32).map(move |line| &grid[Line(line)])
    }
}

pub(crate) fn is_wrapped(row: &Row<Cell>) -> bool {
    row[Column(row.len() - 1)].flags.contains(Flags::WRAPLINE)
}

/// Columns to read: up to the last cell that `shows` something, or the full width of a row that
/// wraps, whose trailing spaces are part of the text.
pub(crate) fn row_end(row: &Row<Cell>, shows: impl Fn(&Cell) -> bool) -> usize {
    if is_wrapped(row) {
        return reflow::content_end(row);
    }
    (0..row.len())
        .rev()
        .find(|&col| shows(&row[Column(col)]))
        .map_or(0, |col| col + 1)
}

pub(crate) fn has_text(cell: &Cell) -> bool {
    !matches!(cell.c, ' ' | '\t') || cell.zerowidth().is_some_and(|marks| !marks.is_empty())
}

/// Cells and their base char, without the second half of wide chars. Half of a wide char whose
/// other half was erased reads as a space, so columns stay aligned.
pub(crate) fn glyphs(row: &Row<Cell>, end: usize) -> impl Iterator<Item = (&Cell, char)> {
    let has = move |col: usize, flag| col < row.len() && row[Column(col)].flags.contains(flag);
    let is_pair = move |col| has(col, Flags::WIDE_CHAR) && has(col + 1, Flags::WIDE_CHAR_SPACER);
    (0..end)
        .filter(move |&col| col == 0 || !is_pair(col - 1))
        .map(move |col| {
            let cell = &row[Column(col)];
            // The emulator stores a tab in the cell it starts from; the rest are spaces.
            let blank = cell.c == '\t' || (has(col, Flags::WIDE_CHAR) && !is_pair(col));
            (cell, if blank { ' ' } else { cell.c })
        })
}

fn push_glyph(text: &mut String, cell: &Cell, ch: char) {
    text.push(ch);
    text.extend(cell.zerowidth().into_iter().flatten());
}

fn row_text(row: &Row<Cell>) -> String {
    let mut text = String::new();
    for (cell, ch) in glyphs(row, row_end(row, has_text)) {
        push_glyph(&mut text, cell, ch);
    }
    text
}

fn row_spans(row: &Row<Cell>) -> Vec<StyledSpan> {
    let end = row_end(row, |cell| {
        has_text(cell)
            || cell_color(cell.bg) != CellColor::Default
            || cell
                .flags
                .intersects(Flags::INVERSE | Flags::ALL_UNDERLINES)
    });
    let mut spans: Vec<StyledSpan> = Vec::new();
    let mut style = None;
    for (cell, ch) in glyphs(row, end) {
        let shown =
            Flags::BOLD | Flags::ITALIC | Flags::ALL_UNDERLINES | Flags::DIM | Flags::INVERSE;
        let cell_style = (cell.fg, cell.bg, cell.flags & shown);
        if style != Some(cell_style) {
            style = Some(cell_style);
            spans.push(StyledSpan {
                text: String::new(),
                fg: cell_color(cell.fg),
                bg: cell_color(cell.bg),
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                dim: cell.flags.contains(Flags::DIM),
                inverse: cell.flags.contains(Flags::INVERSE),
            });
        }
        if let Some(span) = spans.last_mut() {
            push_glyph(&mut span.text, cell, ch);
        }
    }
    spans
}

fn cell_color(color: Color) -> CellColor {
    const DIM_BLACK: usize = NamedColor::DimBlack as usize;
    const DIM_WHITE: usize = NamedColor::DimWhite as usize;
    match color {
        Color::Spec(rgb) => CellColor::Rgb(rgb.r, rgb.g, rgb.b),
        Color::Indexed(idx @ 0..16) => CellColor::Ansi(idx),
        Color::Indexed(idx) => {
            let (r, g, b) = xterm256_to_rgb(idx);
            CellColor::Rgb(r, g, b)
        }
        Color::Named(name) => match name as usize {
            idx @ 0..16 => CellColor::Ansi(idx as u8),
            idx @ DIM_BLACK..=DIM_WHITE => CellColor::Ansi((idx - DIM_BLACK) as u8),
            _ => CellColor::Default,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emu(cols: u16, rows: u16, output: &str) -> Emulator {
        let mut e = Emulator::new(cols, rows, 100);
        let _ = e.advance(output.as_bytes());
        e
    }

    fn lines(e: &Emulator) -> Vec<String> {
        e.snapshot(true).lines
    }

    fn numbered(n: usize) -> String {
        let rows: Vec<String> = (0..n).map(|i| format!("L{i}")).collect();
        rows.join("\r\n")
    }

    #[test]
    fn narrow_then_widen_keeps_the_line_on_one_row() {
        let line: String = ('a'..='z').cycle().take(80).collect();
        let mut e = emu(80, 24, &format!("{line}\r\n$ "));
        e.resize(40, 24);
        assert_eq!(e.tail(100), [&line[..40], &line[40..], "$"]);
        e.resize(80, 24);
        assert_eq!(lines(&e)[..2], [&line, "$"]);
        assert_eq!(e.snapshot(true).cursor_row, 1);
    }

    #[test]
    fn full_line_with_the_cursor_at_its_end_is_not_lost() {
        let mut e = emu(8, 3, "abcdefgh");
        e.resize(4, 3);
        e.resize(8, 3);
        assert_eq!(e.tail(100), ["abcdefgh"]);
    }

    #[test]
    fn scrollback_reflows() {
        let mut e = emu(8, 2, &format!("abcdefgh\r\n{}", numbered(6)));
        e.resize(4, 2);
        assert_eq!(e.tail(100)[..3], ["abcd", "efgh", "L0"]);
        e.resize(8, 2);
        assert_eq!(e.tail(100)[..2], ["abcdefgh", "L0"]);
    }

    #[test]
    fn a_line_after_input_ends_what_a_repaint_needs() {
        for (input, marked) in [(false, true), (true, false)] {
            let mut e = emu(20, 3, "\x1b]133;A\x07$ ");
            e.resize(30, 3);
            if input {
                e.typed();
            }
            let _ = e.advance(b"\n\x1b[?25l\x1b[H$ \x1b[K\x1b[?25h");
            let row = &e.term.grid()[Line(0)];
            assert_eq!(marks::begins_prompt(row), marked, "{input}");
        }
    }

    #[test]
    fn alternate_screen_does_not_reflow_but_the_primary_behind_it_does() {
        let mut e = emu(8, 3, "primary!\r\n$ \x1b[?1049h\x1b[Habcdefgh");
        e.resize(4, 3);
        assert_eq!(lines(&e), ["abcd", "", ""]);
        e.resize(8, 3);
        let _ = e.advance(b"\x1b[?1049l");
        assert_eq!(lines(&e)[0], "primary!");
    }

    #[test]
    fn queries_get_one_reply_each_also_when_split() {
        let mut e = emu(20, 5, "ab");
        assert_eq!(e.advance(b"\x1b[6n"), "\x1b[1;3R");
        assert_eq!(e.advance(b"\x1b[6"), "");
        assert_eq!(e.advance(b"n"), "\x1b[1;3R");
        assert_eq!(e.advance(b"\x1b[6n\r\n\x1b[6n"), "\x1b[1;3R\x1b[2;1R");
        assert_eq!(e.advance(b"\x1b[c").matches('c').count(), 1);
        assert_eq!(e.advance(b"text"), "");
    }

    #[test]
    fn synchronized_update_shows_at_its_end_or_on_flush() {
        let mut e = emu(20, 2, "\x1b[?2026hheld");
        assert_eq!(lines(&e)[0], "");
        assert!(e.sync_deadline().is_some());
        let _ = e.advance(b"\x1b[?2026l");
        assert_eq!(lines(&e)[0], "held");
        assert!(e.sync_deadline().is_none());

        assert_eq!(e.advance(b"\x1b[?2026h+\x1b[6n"), "");
        assert_eq!(e.flush_sync(), "\x1b[1;6R");
        assert_eq!(lines(&e)[0], "held+");
        assert!(e.sync_deadline().is_none());
    }

    #[test]
    fn clipboard_color_and_keyboard_requests_are_not_answered() {
        let mut e = emu(20, 2, "");
        for seq in [
            "\x1b]52;c;aGk=\x07",
            "\x1b]52;c;?\x07",
            "\x1b]11;?\x07",
            "\x1b[>1u\x1b[?u",
        ] {
            assert_eq!(e.advance(seq.as_bytes()), "", "{seq:?}");
        }
        assert_eq!(lines(&e)[0], "");
    }

    #[test]
    fn wide_and_combining_chars_read_without_spacers() {
        let e = emu(20, 1, "中e\u{301}文x");
        let snap = e.snapshot(true);
        assert_eq!(snap.lines[0], "中e\u{301}文x");
        assert_eq!(snap.styled_lines[0].len(), 1);
        assert_eq!(snap.styled_lines[0][0].text, snap.lines[0]);
        assert_eq!(snap.cursor_col, 6);
    }

    #[test]
    fn half_erased_wide_char_keeps_columns() {
        // Erase one cell: first the second half, then the first half.
        assert_eq!(lines(&emu(10, 1, "中x\x1b[2G\x1b[X"))[0], "  x");
        assert_eq!(lines(&emu(10, 1, "中x\x1b[1G\x1b[X"))[0], "  x");
    }

    #[test]
    fn tabs_read_as_spaces() {
        assert_eq!(lines(&emu(20, 1, "a\tb\t"))[0], "a       b");
    }

    #[test]
    fn wrapped_marks_soft_wraps_only_and_keeps_their_spaces() {
        let snap = emu(4, 5, "abc def\r\nxyz中\r\nend").snapshot(true);
        assert_eq!(snap.lines, ["abc ", "def", "xyz", "中", "end"]);
        assert_eq!(snap.wrapped, [true, false, true, false, false]);
    }

    #[test]
    fn trailing_blanks_show_only_when_styled() {
        let snap = emu(10, 1, "ab  \x1b[44m  ").snapshot(true);
        assert_eq!(snap.lines[0], "ab");
        let texts: Vec<&str> = snap.styled_lines[0].iter().map(|s| &*s.text).collect();
        assert_eq!(texts, ["ab  ", "  "]);
    }

    #[test]
    fn colors_map_to_theme_index_or_rgb() {
        for (sgr, want) in [
            ("31", CellColor::Ansi(1)),
            ("91", CellColor::Ansi(9)),
            ("2;31", CellColor::Ansi(1)),
            ("38;5;9", CellColor::Ansi(9)),
            ("38;5;46", CellColor::Rgb(0, 255, 0)),
            ("38;5;244", CellColor::Rgb(128, 128, 128)),
            ("38;2;1;2;3", CellColor::Rgb(1, 2, 3)),
            ("39", CellColor::Default),
        ] {
            let e = emu(10, 1, &format!("\x1b[{sgr}mX"));
            assert_eq!(e.styled_lines()[0][0].fg, want, "{sgr}");
        }
        let dim = Color::Named(NamedColor::DimWhite);
        assert_eq!(cell_color(dim), CellColor::Ansi(7));
    }

    #[test]
    fn cursor_stays_put_when_scrolled_back_and_passes_the_edge_before_a_wrap() {
        let mut e = emu(4, 3, &format!("{}\r\nabcd", numbered(8)));
        let at = |e: &Emulator| (e.snapshot(true).cursor_row, e.snapshot(true).cursor_col);
        assert_eq!(at(&e), (2, 4));
        e.scroll_up(2);
        assert_eq!(at(&e), (2, 4));
    }

    #[test]
    fn scroll_is_bounded_and_output_does_not_move_a_scrolled_view() {
        let mut e = emu(10, 3, &numbered(10));
        e.scroll_up(4);
        let before = lines(&e);
        assert_eq!(before, ["L3", "L4", "L5"]);
        let _ = e.advance(b"\r\nnew1\r\nnew2");
        assert_eq!(lines(&e), before);
        assert_eq!(e.scrollback_offset(), 6);
        e.scroll_up(usize::MAX);
        assert_eq!(lines(&e)[0], "L0");
        e.scroll_down(usize::MAX);
        assert_eq!(e.scrollback_offset(), 0);
        e.scroll_up(2);
        e.resize(10, 3);
        assert_eq!(e.scrollback_offset(), 2);
        e.resize(12, 3);
        assert_eq!(e.scrollback_offset(), 0);
    }

    #[test]
    fn tail_reads_history_then_screen_and_keeps_the_scroll_offset() {
        let mut e = emu(10, 3, &format!("{}\r\n\r\n", numbered(6)));
        e.scroll_up(2);
        assert_eq!(e.tail(100), ["L0", "L1", "L2", "L3", "L4", "L5"]);
        assert_eq!(e.tail(2), ["L4", "L5"]);
        assert!(e.tail(0).is_empty());
        assert_eq!(e.scrollback_offset(), 2);
    }

    #[test]
    fn tail_on_the_alternate_screen_leaves_history_out() {
        let e = emu(10, 3, &format!("{}\x1b[?1049h\x1b[Happ", numbered(6)));
        assert!(e.alternate_screen());
        assert_eq!(e.tail(100), ["app"]);
    }

    #[test]
    fn one_by_one_survives_wide_chars_and_growing_back() {
        let mut e = emu(10, 3, "a中文b\r\n");
        e.resize(1, 1);
        let _ = e.advance("中x\r\n文".as_bytes());
        let snap = e.snapshot(true);
        assert_eq!((snap.cols, snap.rows, snap.lines.len()), (1, 1, 1));
        e.resize(10, 3);
        assert!(e.tail(100).contains(&"a中文b".to_string()));
    }

    /// Next pseudo-random number below `n`.
    fn pick(seed: &mut u64, n: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 16) as usize % n
    }

    fn random_text(seed: &mut u64, max: usize) -> String {
        const CHARS: [&str; 8] = ["a", "B", "7", "中", "文", "e\u{301}", "界\u{301}", " "];
        (0..pick(seed, max)).map(|_| CHARS[pick(seed, 8)]).collect()
    }

    fn rows(e: &Emulator) -> impl Iterator<Item = &Row<Cell>> {
        let grid = e.term.grid();
        (grid.topmost_line().0..=grid.bottommost_line().0).map(move |line| &grid[Line(line)])
    }

    /// History and screen with the rows of each line joined, without blank ends.
    fn joined(e: &Emulator) -> Vec<String> {
        let mut out = vec![String::new()];
        for row in rows(e) {
            out.last_mut().unwrap().push_str(&row_text(row));
            if !is_wrapped(row) {
                out.push(String::new());
            }
        }
        for line in &mut out {
            line.truncate(line.trim_end().len());
        }
        while out.last().is_some_and(String::is_empty) {
            out.pop();
        }
        out
    }

    fn assert_bounds(e: &Emulator, limit: usize) {
        let history = e.term.grid().history_size();
        assert!(e.scrollback_offset() <= history && history <= limit);
        assert_eq!(e.term.grid().display_offset(), 0);
        let snap = e.snapshot(true);
        assert_eq!(snap.lines.len(), e.term.grid().screen_lines());
        assert!(e.tail(usize::MAX).len() <= limit + snap.lines.len());
    }

    /// What a re-wrap must leave: whole wide chars, and wrap marks and fillers only at row ends.
    fn assert_well_formed(e: &Emulator) {
        let mut wraps = false;
        for row in rows(e) {
            wraps = is_wrapped(row);
            let end = reflow::content_end(row);
            for col in 0..row.len() {
                let has =
                    |col: usize, flag| col < row.len() && row[Column(col)].flags.contains(flag);
                assert_eq!(
                    has(col, Flags::WIDE_CHAR),
                    has(col + 1, Flags::WIDE_CHAR_SPACER)
                );
                assert!(!has(col, Flags::WRAPLINE) || col + 1 == row.len());
                assert_eq!(has(col, Flags::LEADING_WIDE_CHAR_SPACER), col >= end);
            }
            assert!(!row[Column(0)].flags.contains(Flags::WIDE_CHAR_SPACER));
        }
        assert!(!wraps, "the last row wraps into nothing");
    }

    #[test]
    fn random_programs_keep_the_state_consistent() {
        const LIMIT: usize = 30;
        for program in 1..=300u64 {
            let seed = &mut program.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut e = Emulator::new(20, 6, LIMIT);
            for _ in 0..60 {
                let (a, b) = (pick(seed, 12) + 1, pick(seed, 30) + 1);
                let cols = e.term.grid().columns();
                match pick(seed, 14) {
                    0 => {
                        let to = (pick(seed, 119) + 2, pick(seed, 50) + 1);
                        e.resize(to.0 as u16, to.1 as u16);
                        if cols != to.0 && !e.alternate_screen() {
                            assert_well_formed(&e);
                        }
                    }
                    1 => e.scroll_up(b),
                    2 => e.scroll_down(a),
                    step => {
                        let out = match step {
                            3 => format!("\x1b[{a};{b}H"),
                            4 => format!("\x1b[{}{}", a % 4, ["J", "K"][b % 2]),
                            5 => format!("\x1b[{a}X"),
                            6 => format!("\x1b[{a};{}r", a + b),
                            7 => format!("\x1b[{a}{}", ["S", "T", "L", "M"][b % 4]),
                            8 => ["\x1b[?1049h", "\x1b[?1049l"][b % 2].to_string(),
                            9 => format!("\x1b[{}m", [0, 1, 4, 7, 31, 44][b % 6]),
                            10 => ["\x1b7", "\x1b8", "\t", "\x1b[r"][b % 4].to_string(),
                            11 => "\r\n".repeat(b * 3),
                            _ => random_text(seed, 60) + ["", "\r\n"][a % 2],
                        };
                        let _ = e.advance(out.as_bytes());
                    }
                }
                assert_bounds(&e, LIMIT);
            }
        }
    }

    #[test]
    fn random_resizes_keep_every_line_and_the_place_of_the_next_output() {
        for case in 1..=80u64 {
            let seed = &mut case.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut e = Emulator::new(pick(seed, 40) as u16 + 2, pick(seed, 12) as u16 + 1, 5000);
            let mut sizes = Vec::new();
            for _ in 0..3 {
                let text: Vec<String> = (0..12).map(|_| random_text(seed, 70)).collect();
                let _ = e.advance((text.join("\r\n") + "x").as_bytes());
                let before = joined(&e);
                for _ in 0..=pick(seed, 10) {
                    sizes.push((pick(seed, 119) as u16 + 2, pick(seed, 50) as u16 + 1));
                    let (cols, rows) = sizes[sizes.len() - 1];
                    e.resize(cols, rows);
                    assert_eq!(joined(&e), before, "case {case}: {sizes:?}");
                }
                let _ = e.advance(b"Z");
                let mut want = before;
                want.last_mut().unwrap().push('Z');
                assert_eq!(joined(&e), want, "case {case}: {sizes:?}");
            }
        }
    }

    #[test]
    fn history_stays_out_of_the_screen_and_new_rows_are_blank() {
        let mut e = emu(8, 3, &numbered(6));
        e.resize(8, 5);
        assert_eq!(lines(&e), ["L3", "L4", "L5", "", ""]);
        assert_eq!(e.snapshot(true).cursor_row, 2);
        e.resize(20, 2);
        assert_eq!(lines(&e), ["L4", "L5"]);
        assert_eq!(e.tail(100).len(), 6);
    }

    #[test]
    fn line_cut_by_the_top_of_the_screen_keeps_its_top_row() {
        let mut e = emu(4, 2, "abcdefghijkl");
        assert_eq!(lines(&e), ["efgh", "ijkl"]);
        e.resize(6, 2);
        assert_eq!(e.tail(100), ["abcd", "efghij", "kl"]);
        assert_eq!(joined(&e), ["abcdefghijkl"]);
        e.resize(3, 4);
        assert_eq!(e.tail(100), ["abc", "d", "efg", "hij", "kl"]);
        assert_eq!(lines(&e)[0], "efg");
    }

    #[test]
    fn cursor_pushed_off_the_top_stays_in_the_first_row() {
        let mut e = emu(8, 4, &format!("{}\x1b[H", numbered(4)));
        e.resize(8, 2);
        let snap = e.snapshot(true);
        assert_eq!((snap.cursor_row, snap.cursor_col), (0, 0));
        assert_eq!(snap.lines, ["L2", "L3"]);
    }

    #[test]
    fn alternate_screen_resizes_as_the_emulator_does_and_the_primary_reflows() {
        let out = format!("{}abcdefgh\x1b[?1049h\x1b[H中文alt\x1b[2;3Hx", numbered(5));
        for (to_cols, to_rows) in [(4, 3), (5, 2), (12, 6), (8, 1), (3, 4)] {
            let mut e = emu(8, 3, &out);
            let mut plain = emu(8, 3, &out);
            plain.term.resize(Size::new(to_cols, to_rows));
            e.resize(to_cols, to_rows);
            assert!(e.alternate_screen());
            assert_eq!(e.term.grid().cursor, plain.term.grid().cursor);
            assert!(rows(&e).eq(rows(&plain)));
            let _ = e.advance(b"\x1b[?1049lZ");
            assert_eq!(joined(&e), ["L0", "L1", "L2", "L3", "L4abcdefghZ"]);
        }
    }

    #[test]
    fn styles_links_and_marks_survive_a_round_trip() {
        let out = "\x1b[44m    \x1b[0m\x1b[1;4:3;58;5;9mbold\x1b[0m\r\n\
                   \x1b]8;;http://a\x07li\u{301}nk中\x1b]8;;\x07\x1b[42m   ";
        let mut e = emu(20, 9, out);
        let before: Vec<Row<Cell>> = rows(&e).cloned().collect();
        for cols in [3, 7, 2, 20] {
            e.resize(cols, 9);
        }
        assert!(rows(&e).eq(&before));
    }

    #[test]
    fn tabs_and_the_saved_cursor_follow_the_new_width() {
        let mut e = emu(10, 4, "abcdefg\x1b7hij\r\nend");
        e.resize(4, 6);
        let _ = e.advance(b"\x1b8G");
        assert_eq!(e.tail(100), ["abcd", "efgG", "ij", "end"]);
        e.resize(30, 6);
        let _ = e.advance(b"\x1b[4H\t\tT");
        assert_eq!(lines(&e)[3], format!("{:16}T", ""));
    }

    #[test]
    fn view_stays_on_its_lines_while_a_full_history_moves() {
        let mut e = Emulator::new(10, 3, 20);
        let _ = e.advance(numbered(50).as_bytes());
        e.scroll_up(5);
        let before = lines(&e);
        for _ in 0..3 {
            let _ = e.advance(b"\r\nx\r\ny\r\nz");
            assert_eq!(lines(&e), before);
            assert_bounds(&e, 20);
        }
        let _ = e.advance("\r\nmore".repeat(100).as_bytes());
        assert_eq!(e.scrollback_offset(), 20);
        assert_bounds(&e, 20);
    }

    #[test]
    fn clearing_the_history_reset_and_the_alternate_screen_bound_the_offset() {
        for seq in ["\x1b[3J", "\x1bc", "\x1b[?1049h"] {
            let mut e = emu(10, 3, &numbered(20));
            e.scroll_up(9);
            let _ = e.advance(seq.as_bytes());
            assert_eq!(e.scrollback_offset(), 0, "{seq:?}");
            assert_bounds(&e, 100);
        }
    }

    #[test]
    fn a_hidden_cursor_is_reported_until_shown_or_reset() {
        let visible = |e: &Emulator| e.snapshot(true).cursor_visible;
        let mut e = emu(8, 3, "");
        assert!(visible(&e));
        let _ = e.advance(b"\x1b[?2");
        let _ = e.advance(b"5l");
        assert!(!visible(&e));
        e.resize(4, 5);
        assert!(!visible(&e));
        let _ = e.advance(b"\x1b[?1049h");
        e.resize(10, 4);
        assert!(!visible(&e));
        let _ = e.advance(b"\x1b[?1049l");
        assert!(!visible(&e));
        let _ = e.advance(b"\x1b[?25h");
        assert!(visible(&e));
        let _ = e.advance(b"\x1b[?25l\x1bc");
        assert!(visible(&e));
    }

    #[test]
    fn a_shape_no_sequence_asks_for_reads_as_block() {
        use alacritty_terminal::vte::ansi::Handler;
        for (asked, visible) in [(AnsiShape::HollowBlock, true), (AnsiShape::Hidden, false)] {
            let mut e = emu(8, 3, "\x1b[5 q");
            e.term.set_cursor_shape(asked);
            let snap = e.snapshot(true);
            assert_eq!(snap.cursor_shape, AnsiShape::Block.into(), "{asked:?}");
            assert_eq!(snap.cursor_visible, visible, "{asked:?}");
        }
    }

    #[test]
    fn resize_time_with_a_long_history() {
        let mut e = Emulator::new(200, 50, 4000);
        let _ = e.advance(("x".repeat(200) + "\r\n").repeat(4100).as_bytes());
        for cols in [120, 200] {
            let start = Instant::now();
            e.resize(cols, 50);
            println!("resize to {cols} columns: {:?}", start.elapsed());
        }
    }
}
