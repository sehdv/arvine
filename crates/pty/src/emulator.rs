//! The terminal emulator behind a pane: output bytes in; screen, scrollback and replies out.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Row, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode, MIN_COLUMNS, MIN_SCREEN_LINES};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};

use crate::{xterm256_to_rgb, CellColor, ScreenSnapshot, StyledSpan};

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
            replies,
            cols,
            rows,
        }
    }

    /// Feeds output and returns the replies to send to the program.
    #[must_use]
    pub fn advance(&mut self, bytes: &[u8]) -> String {
        self.processor.advance(&mut self.term, bytes);
        self.replies.try_iter().collect()
    }

    /// When the pending synchronized update must be shown; None when there is none.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.processor.sync_timeout().sync_timeout()
    }

    /// Shows the output held by a synchronized update; returns replies like `advance`.
    #[must_use]
    pub fn flush_sync(&mut self) -> String {
        self.processor.stop_sync(&mut self.term);
        self.replies.try_iter().collect()
    }

    /// A changed size re-wraps the primary screen and returns the view to the bottom.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        self.scroll_to_bottom();
        self.term.resize(Size::new(cols, rows));
        (self.cols, self.rows) = (cols, rows);
    }

    pub fn scroll_up(&mut self, lines: usize) {
        self.scroll_by(lines, 1);
    }

    pub fn scroll_down(&mut self, lines: usize) {
        self.scroll_by(lines, -1);
    }

    fn scroll_by(&mut self, lines: usize, sign: i32) {
        let lines = lines.min(self.term.grid().history_size()) as i32;
        self.term
            .grid_mut()
            .scroll_display(Scroll::Delta(sign * lines));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.grid_mut().scroll_display(Scroll::Bottom);
    }

    pub fn scrollback_offset(&self) -> usize {
        self.term.grid().display_offset()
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
        let top = -(grid.display_offset() as i32);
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
        let last = &row[Column(row.len() - 1)];
        // This filler stands for a wide char that moved to the next row.
        return row.len() - usize::from(last.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER));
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
fn glyphs(row: &Row<Cell>, end: usize) -> impl Iterator<Item = (&Cell, char)> {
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
}
