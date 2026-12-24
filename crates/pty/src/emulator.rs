//! The terminal emulator behind a pane: output bytes in; screen, scrollback and replies out.

use std::ops::Range;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Grid, Row};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{
    Config, Osc52, Term, TermDamage, TermMode, MIN_COLUMNS, MIN_SCREEN_LINES,
};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};

use crate::{xterm256_to_rgb, CellColor, ScreenSnapshot, StyledSpan};

// The path makes the file resolve also where a test includes this one through `#[path]`.
#[path = "reflow.rs"]
mod reflow;

/// Keeps text replies only; clipboard, title, color and size events are dropped.
struct Replies(Sender<String>);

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
    term: Term<Replies>,
    processor: Processor,
    replies: Receiver<String>,
    /// Lines the view is scrolled back. The grid's own offset stays 0: it also moves for scrolls
    /// that put nothing into the history.
    offset: usize,
    scrollback_lines: usize,
    /// Size asked for, which the grid may exceed (see `Size::new`).
    cols: u16,
    rows: u16,
    /// Chunks of output fed, to check that a pressed start does not feed byte by byte.
    #[cfg(test)]
    feeds: usize,
}

/// A start that is not extended yet, and where its row keeps its cells. Scrolling swaps rows
/// without copying cells, so the address says which row is which.
type Pressed = (Point, *const Cell);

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
            replies,
            offset: 0,
            scrollback_lines,
            cols,
            rows,
            #[cfg(test)]
            feeds: 0,
        }
    }

    /// Feeds output and returns the replies to send to the program.
    #[must_use]
    pub fn advance(&mut self, bytes: &[u8]) -> String {
        self.feed(|e| {
            let mut pressed = e.pressed();
            let mut rest = bytes;
            // One chunk can scroll the pressed row out and back, so each byte is checked. A view
            // that is scrolled back stays on single bytes: where it ends up depends on the steps.
            // shortcut: a synchronized update is applied at once: a row it scrolls out, brings
            // back and writes on passes for the pressed one.
            if pressed.is_some() {
                while pressed.is_some() || e.offset > 0 {
                    let Some((byte, after)) = rest.split_first() else {
                        break;
                    };
                    rest = after;
                    // The last bytes of the sequences that scroll down.
                    let down = b"LMT".contains(byte);
                    pressed = e.step(pressed, down, |e| {
                        e.processor.advance(&mut e.term, std::slice::from_ref(byte));
                    });
                }
            }
            e.step(pressed, false, |e| e.processor.advance(&mut e.term, rest));
        })
    }

    /// Runs `output` with the history open for a scrolled-back view and returns the replies.
    fn feed(&mut self, output: impl FnOnce(&mut Self)) -> String {
        #[cfg(test)]
        {
            self.feeds += 1;
        }
        let selected = self.held_text();
        if self.offset > 0 {
            // Room to see how many lines enter a full history. More than fit here would scroll
            // the view's lines out anyway.
            let room = self.scrollback_lines.saturating_mul(2);
            self.term.grid_mut().update_history(room);
        }
        output(self);
        // The alternate screen has no history; the primary one is trimmed once it is back.
        if !self.alternate_screen() {
            self.term.grid_mut().update_history(self.scrollback_lines);
        }
        // The emulator keeps a selection on cells that were overwritten, and a reverse scroll
        // moves it on history rows, which stay: a selection never changes its text.
        if selected.is_some() && self.held_text() != selected {
            self.clear_selection();
        }
        self.replies.try_iter().collect()
    }

    /// Runs `output`, keeps a scrolled-back view on its lines and a pressed start on its row.
    /// `down`: the output may have scrolled down.
    fn step(
        &mut self,
        pressed: Option<Pressed>,
        down: bool,
        output: impl FnOnce(&mut Self),
    ) -> Option<Pressed> {
        let before = self.term.grid().history_size();
        let held = self.processor.sync_bytes_count();
        // The library marks the whole screen damaged when it scrolls, which tells a scroll down
        // from a letter that merely ends like one.
        if down || held > 0 {
            self.term.reset_damage();
        }
        output(self);
        let history = self.term.grid().history_size();
        if self.offset > 0 {
            self.offset += history.saturating_sub(before);
        }
        self.offset = self.offset.min(history.min(self.scrollback_lines));
        // A synchronized update that was shown may have scrolled down as well.
        let shown = self.processor.sync_bytes_count() < held;
        let down = (down || shown) && matches!(self.term.damage(), TermDamage::Full);
        self.keep_pressed(pressed?, down)
    }

    /// When the pending synchronized update must be shown; None when there is none.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.processor.sync_timeout().sync_timeout()
    }

    /// Shows the output held by a synchronized update; returns replies like `advance`.
    #[must_use]
    pub fn flush_sync(&mut self) -> String {
        self.feed(|e| {
            let pressed = e.pressed();
            e.step(pressed, false, |e| e.processor.stop_sync(&mut e.term));
        })
    }

    /// A changed size re-wraps the primary screen and returns the view to the bottom.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        self.scroll_to_bottom();
        (self.cols, self.rows) = (cols, rows);
        self.clear_selection();
        let size = Size::new(cols, rows);
        let grid = self.term.grid();
        if (grid.columns(), grid.screen_lines()) == (size.cols, size.rows) {
            return;
        }
        // The primary grid is only reachable while it is active, and activating the alternate
        // one clears it, so that one is set aside.
        let alternate = self.alternate_screen().then(|| {
            let grid = self.take_grid();
            self.term.swap_alt();
            grid
        });
        let primary = self.take_grid();
        // Sets the tabs and the scroll region; the grids it resizes here are empty.
        self.term.resize(Size::new(cols, rows));
        *self.term.grid_mut() = reflow::resized(primary, &size, self.scrollback_lines);
        if let Some(mut grid) = alternate {
            // This saves the primary cursor, which entering the alternate screen did as well.
            self.term.swap_alt();
            grid.resize(false, size.rows, size.cols);
            *self.term.grid_mut() = grid;
        }
    }

    /// Takes the active grid and leaves an empty one.
    fn take_grid(&mut self) -> Grid<Cell> {
        let grid = self.term.grid_mut();
        let empty = Grid::new(grid.screen_lines(), grid.columns(), 0);
        std::mem::replace(grid, empty)
    }

    pub fn scroll_up(&mut self, lines: usize) {
        let history = self.term.grid().history_size();
        self.offset = self.offset.saturating_add(lines).min(history);
    }

    pub fn scroll_down(&mut self, lines: usize) {
        self.offset = self.offset.saturating_sub(lines);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.offset = 0;
    }

    pub fn scrollback_offset(&self) -> usize {
        self.offset
    }

    /// Remembers where a selection starts; nothing is selected until it is extended.
    pub fn start_selection(&mut self, row: usize, col: usize) {
        let point = self.point(row, col);
        self.term.selection = Some(Selection::new(SelectionType::Simple, point, Side::Left));
    }

    /// Selects from the start to this cell, both included.
    pub fn extend_selection(&mut self, row: usize, col: usize) {
        let point = self.point(row, col);
        if let Some(selection) = &mut self.term.selection {
            selection.update(point, Side::Left);
            selection.include_all();
        }
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    /// Read from the rows the way `row_text` does, so it is what the pane prints. The library's
    /// text takes a wrong char after a wide char wrapped and panics on half of one in column 0.
    pub fn selection_text(&self) -> Option<String> {
        let (start, end) = self.selected_cells()?;
        let mut text = String::new();
        for line in start.line.0..=end.line.0 {
            let row = &self.term.grid()[Line(line)];
            let from = if line == start.line.0 {
                start.column.0
            } else {
                0
            };
            let mut to = row_end(row, has_text);
            if line == end.line.0 {
                to = to.min(end.column.0 + 1);
            }
            for (cell, ch) in glyphs(row, from..to) {
                push_glyph(&mut text, cell, ch);
            }
            if line < end.line.0 && !is_wrapped(row) {
                text.push('\n');
            }
        }
        Some(text)
    }

    /// What an extended selection holds, to notice output that changes it.
    // shortcut: reads the whole selection around each output chunk; compare rows lazily if a
    // large selection ever slows output down.
    fn held_text(&self) -> Option<String> {
        self.term.selection.as_ref().filter(|s| !s.is_empty())?;
        self.selection_text()
    }

    fn pressed(&self) -> Option<Pressed> {
        let point = self.start_point()?;
        Some((point, self.row_cells(point.line)))
    }

    /// Where a start that is not extended yet is.
    fn start_point(&self) -> Option<Point> {
        let mut cell = self.term.selection.clone().filter(Selection::is_empty)?;
        cell.include_all();
        Some(cell.to_range(&self.term)?.start)
    }

    fn row_cells(&self, line: Line) -> *const Cell {
        std::ptr::from_ref(&self.term.grid()[line][Column(0)])
    }

    /// Leaves the start on the pressed row, wherever output moved it, or drops it. `down`: the
    /// output may have scrolled down.
    fn keep_pressed(&mut self, (was, row): Pressed, down: bool) -> Option<Pressed> {
        let moved = self.start_point().map(|point| point.line);
        let grid = self.term.grid();
        // The history is only trimmed to its limit once the whole chunk is in.
        let oldest = -(grid.history_size().min(self.scrollback_lines) as i32);
        // History rows stay on a reverse scroll, though the library moves the point.
        let stayed = Some(was.line).filter(|line| line.0 < 0);
        let line = [moved, stayed]
            .into_iter()
            .flatten()
            .find(|&line| line.0 >= oldest && self.row_cells(line) == row)
            // Pushed off the bottom, the point is clamped to the last row. A region one line
            // high empties that row where it is, so the address stays.
            .filter(|&line| {
                !(down && line == grid.bottommost_line() && row_end(&grid[line], has_text) == 0)
            });
        let at = line.map(|line| Point::new(line, was.column));
        self.term.selection = at.map(|at| Selection::new(SelectionType::Simple, at, Side::Left));
        Some((at?, row))
    }

    /// The grid point of a viewport cell, clamped to the grid.
    fn point(&self, row: usize, col: usize) -> Point {
        let grid = self.term.grid();
        let row = row.min(grid.screen_lines() - 1);
        Point::new(
            Line(row as i32 - self.offset as i32),
            Column(col.min(grid.columns() - 1)),
        )
    }

    /// The first and last selected cell that are in view, as (row, col).
    fn visible_selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let (start, end) = self.selected_cells()?;
        let grid = self.term.grid();
        let (rows, last) = (grid.screen_lines() as i32, grid.columns() - 1);
        let (first_row, last_row) = (
            start.line.0 + self.offset as i32,
            end.line.0 + self.offset as i32,
        );
        if last_row < 0 || first_row >= rows {
            return None;
        }
        Some((
            if first_row < 0 {
                (0, 0)
            } else {
                (first_row as usize, start.column.0)
            },
            if last_row >= rows {
                (rows as usize - 1, last)
            } else {
                (last_row as usize, end.column.0)
            },
        ))
    }

    /// The first and last selected cell in the grid, history included.
    fn selected_cells(&self) -> Option<(Point, Point)> {
        let range = self.term.selection.as_ref()?.to_range(&self.term)?;
        let grid = self.term.grid();
        let last = grid.columns() - 1;
        let has = |at: Point, flag| grid[at.line][at.column].flags.contains(flag);
        // Either half of a wide char selects all of it.
        let (mut start, mut end) = (range.start, range.end);
        if start.column.0 > 0 && has(start, Flags::WIDE_CHAR_SPACER) {
            start.column -= 1;
        }
        if end.column.0 < last && has(end, Flags::WIDE_CHAR) {
            end.column += 1;
        }
        Some((start, end))
    }

    pub fn alternate_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    pub fn snapshot(&self, alive: bool) -> ScreenSnapshot {
        let cursor = &self.term.grid().cursor;
        ScreenSnapshot {
            cols: self.cols,
            rows: self.rows,
            lines: self.visible_rows().map(row_text).collect(),
            styled_lines: self.styled_lines(),
            wrapped: self.visible_rows().map(is_wrapped).collect(),
            cursor_row: cursor.point.line.0 as u16,
            // One past the last column while the next char is due to wrap.
            cursor_col: cursor.point.column.0 as u16 + u16::from(cursor.input_needs_wrap),
            cursor_visible: self.term.mode().contains(TermMode::SHOW_CURSOR),
            scrollback_offset: self.scrollback_offset(),
            selection: self.visible_selection(),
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

fn is_wrapped(row: &Row<Cell>) -> bool {
    row[Column(row.len() - 1)].flags.contains(Flags::WRAPLINE)
}

/// Columns to read: up to the last cell that `shows` something, or the full width of a row that
/// wraps, whose trailing spaces are part of the text.
fn row_end(row: &Row<Cell>, shows: impl Fn(&Cell) -> bool) -> usize {
    if is_wrapped(row) {
        return reflow::content_end(row);
    }
    (0..row.len())
        .rev()
        .find(|&col| shows(&row[Column(col)]))
        .map_or(0, |col| col + 1)
}

fn has_text(cell: &Cell) -> bool {
    !matches!(cell.c, ' ' | '\t') || cell.zerowidth().is_some_and(|marks| !marks.is_empty())
}

/// Cells and their base char, without the second half of wide chars. Half of a wide char whose
/// other half was erased reads as a space, so columns stay aligned.
fn glyphs(row: &Row<Cell>, cols: Range<usize>) -> impl Iterator<Item = (&Cell, char)> {
    let has = move |col: usize, flag| col < row.len() && row[Column(col)].flags.contains(flag);
    let is_pair = move |col| has(col, Flags::WIDE_CHAR) && has(col + 1, Flags::WIDE_CHAR_SPACER);
    cols.filter(move |&col| col == 0 || !is_pair(col - 1))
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
    for (cell, ch) in glyphs(row, 0..row_end(row, has_text)) {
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
    for (cell, ch) in glyphs(row, 0..end) {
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
    fn a_chunk_is_fed_once_while_a_start_is_pending() {
        let mut e = emu(20, 3, "one\r\ntwo");
        e.start_selection(1, 0);
        let before = e.feeds;
        let _ = e.advance("more output\r\n".repeat(100).as_bytes());
        assert_eq!(e.feeds, before + 1);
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
