//! Plain text search over rows of text cells.

use std::collections::VecDeque;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::Flags;

use crate::emulator::{glyphs, has_text, is_wrapped, row_end, Emulator};
use crate::{Found, Match, Piece, ScreenSnapshot};

const MAX_MATCHES: usize = 10_000;

/// The text of one row: each char with the cells it takes (0 for a combining mark).
pub(crate) struct TextRow {
    chars: Vec<(char, u8)>,
    wrapped: bool,
}

/// History and screen, oldest first, with the text a snapshot shows. The alternate screen has no
/// history, so only the screen is read there.
pub(crate) fn rows(emulator: &Emulator) -> Vec<TextRow> {
    let grid = emulator.term.grid();
    (grid.topmost_line().0..=grid.bottommost_line().0)
        .map(|line| {
            let row = &grid[Line(line)];
            let mut chars = Vec::new();
            for (cell, ch) in glyphs(row, row_end(row, has_text)) {
                // Half of a wide char whose other half was erased reads as a space.
                let wide = ch != ' ' && cell.flags.contains(Flags::WIDE_CHAR);
                chars.push((ch, 1 + u8::from(wide)));
                chars.extend(
                    cell.zerowidth()
                        .into_iter()
                        .flatten()
                        .map(|&mark| (mark, 0)),
                );
            }
            TextRow {
                chars,
                wrapped: is_wrapped(row),
            }
        })
        .collect()
}

/// Matches with each row counted from the last one (0).
pub(crate) fn search(rows: &[TextRow], text: &str) -> Found {
    let mut found = matches(rows, text);
    let pieces = found.matches.iter_mut().flat_map(|m| &mut m.pieces);
    for piece in pieces {
        piece.row = rows.len() - 1 - piece.row;
    }
    found
}

/// Searches the rows a snapshot shows, with the rules of `PtySession::find`; a piece's `row` is
/// the index into `snapshot.lines`. `width` gives the cells a char takes, as the window draws it.
/// A match cut by the edge of the view is not found here, and a text that overlaps itself (`aa` in
/// `aaaaa`) may pair up differently when the view cuts its line.
pub fn find_in_snapshot(
    snapshot: &ScreenSnapshot,
    text: &str,
    width: impl Fn(char) -> usize,
) -> Found {
    let rows: Vec<TextRow> = snapshot
        .lines
        .iter()
        .zip(&snapshot.wrapped)
        .map(|(line, &wrapped)| TextRow {
            chars: line.chars().map(|c| (c, width(c).min(2) as u8)).collect(),
            wrapped,
        })
        .collect();
    matches(&rows, text)
}

/// Where a part of the joined line comes from.
struct Source {
    at: usize,
    row: usize,
    start: u16,
    end: u16,
}

/// The newest matches, oldest first, with each row counted from the first one (0).
fn matches(rows: &[TextRow], text: &str) -> Found {
    if text.is_empty() {
        return Found::default();
    }
    // An upper case letter in the text asks for the exact case.
    let exact = text.chars().any(char::is_uppercase);
    let push = |line: &mut String, ch: char| {
        if exact {
            line.push(ch);
        } else {
            // Greek has two small sigmas for one capital.
            // shortcut: other letters with a second small form (ſ, µ, ϑ) stay apart, until
            // someone needs full Unicode case folding.
            line.extend(ch.to_lowercase().map(|c| if c == 'ς' { 'σ' } else { c }));
        }
    };
    let mut needle = String::new();
    text.chars().for_each(|ch| push(&mut needle, ch));
    let mut newest = VecDeque::new();
    let mut more = false;

    let (mut line, mut sources) = (String::new(), Vec::<Source>::new());
    for (index, row) in rows.iter().enumerate() {
        let mut column = 0;
        for &(ch, width) in &row.chars {
            // A mark belongs to the cells of the char before it.
            let (start, end) = match sources.last() {
                Some(base) if width == 0 && base.row == index => (base.start, base.end),
                _ => (column, column + u16::from(width)),
            };
            column = end;
            sources.push(Source {
                at: line.len(),
                row: index,
                start,
                end,
            });
            push(&mut line, ch);
        }
        if row.wrapped && index + 1 < rows.len() {
            continue;
        }
        for (at, hit) in line.match_indices(&needle) {
            let first = sources.partition_point(|s| s.at <= at) - 1;
            let after = sources.partition_point(|s| s.at < at + hit.len());
            let mut pieces: Vec<Piece> = Vec::new();
            for source in &sources[first..after] {
                match pieces.last_mut() {
                    Some(piece) if piece.row == source.row => piece.end = source.end,
                    _ => pieces.push(Piece {
                        row: source.row,
                        start: source.start,
                        end: source.end,
                    }),
                }
            }
            newest.push_back(Match { pieces });
            if newest.len() > MAX_MATCHES {
                newest.pop_front();
                more = true;
            }
        }
        line.clear();
        sources.clear();
    }
    Found {
        matches: newest.into(),
        more,
        pushed: 0,
        scrollback_offset: 0,
    }
}

/// `show_row` for a row that was found while the view was held and `pushed` was as given; the
/// hold stays on. False, with nothing changed, when the row can no longer be placed.
pub(crate) fn show_found(emulator: &mut Emulator, row: usize, pushed: u64) -> bool {
    let row = emulator
        .pushed_since(pushed)
        .and_then(|lines| row.checked_add(lines));
    row.is_some_and(|row| emulator.keep_hold(|emulator| show_row(emulator, row)))
}

/// Scrolls so that `row` (counted from the last screen row) is visible, about mid-screen if it was
/// not. False when the history does not reach that far.
pub(crate) fn show_row(emulator: &mut Emulator, row: usize) -> bool {
    let grid = emulator.term.grid();
    let (screen, history) = (grid.screen_lines(), grid.history_size());
    if row >= screen.saturating_add(history) {
        return false;
    }
    // How far the view must be scrolled back to have the row at its bottom.
    let lowest = row.saturating_sub(screen - 1);
    let offset = emulator.scrollback_offset();
    if offset < lowest || offset > row {
        // At the middle line; the scroll calls stop at both ends of the history.
        let middle = row.saturating_sub(screen - 1 - screen / 2);
        emulator.scroll_to_bottom();
        emulator.scroll_up(middle);
    }
    true
}
