//! Re-wraps the primary screen and its history for a new size.
//!
//! The line at the top of the screen stays there and history never returns to the screen: the
//! Windows console layer keeps its own screen that way and does not repaint it after a resize.

use alacritty_terminal::grid::{Cursor, Dimensions, Grid, GridCell, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};

use super::{is_wrapped, Size};

/// Place in the joined line that is being read, then row and column in the new rows.
#[derive(Clone, Copy, Default)]
struct Mark {
    in_line: Option<usize>,
    row: usize,
    col: usize,
}

/// End of the cells that belong to the line. A row that wraps can end in fillers: one for a wide
/// char that did not fit, or several where a line was cut at the top of the screen.
pub(super) fn content_end(row: &Row<Cell>) -> usize {
    let filler = |col: usize| {
        row[Column(col)]
            .flags
            .contains(Flags::LEADING_WIDE_CHAR_SPACER)
    };
    let mut end = row.len();
    if is_wrapped(row) && (filler(end - 1) || filler(end - 2)) {
        end -= 1;
        while end > 0 && filler(end - 1) {
            end -= 1;
        }
    }
    end
}

/// The grid's content at the new size, with at most `limit` lines of history.
pub(super) fn resized(mut grid: Grid<Cell>, size: &Size, limit: usize) -> Grid<Cell> {
    let history = grid.history_size();
    let mark = |cursor: &Cursor<Cell>| Mark {
        in_line: None,
        row: history + cursor.point.line.0 as usize,
        col: cursor.point.column.0 + usize::from(cursor.input_needs_wrap),
    };
    let top = Mark {
        row: history,
        ..Mark::default()
    };
    let mut marks = [top, mark(&grid.cursor), mark(&grid.saved_cursor)];
    let mut rows: Vec<Row<Cell>> = (grid.topmost_line().0..=grid.bottommost_line().0)
        .map(|line| std::mem::take(&mut grid[Line(line)]))
        .collect();
    if grid.columns() != size.cols {
        rows = rewrap(rows, size.cols, &mut marks);
    }

    // Rows below the last content are blank, so cutting them off loses nothing.
    let [top, cursor, saved] = marks;
    let last_text = rows.iter().rposition(|row| !row.is_clear()).unwrap_or(0);
    let top = top
        .row
        .max((last_text.max(cursor.row) + 1).saturating_sub(size.rows));
    rows.truncate(top + size.rows);
    if let Some(cell) = rows.last_mut().and_then(Row::last_mut) {
        cell.flags.remove(Flags::WRAPLINE);
    }
    let history = top.min(limit);

    let mut out = Grid::new(size.rows, size.cols, limit);
    out.scroll_up(&(Line(0)..Line(size.rows as i32)), history);
    for (row, line) in rows
        .into_iter()
        .skip(top - history)
        .zip(-(history as i32)..)
    {
        out[Line(line)] = row;
    }
    out.cursor = placed(grid.cursor, &cursor, top, size);
    out.saved_cursor = placed(grid.saved_cursor, &saved, top, size);
    out
}

/// Joins the rows of each line and cuts the lines at the new width. `marks` (the screen's top,
/// then the cursors) move along with their cells.
fn rewrap(rows: Vec<Row<Cell>>, cols: usize, marks: &mut [Mark; 3]) -> Vec<Row<Cell>> {
    let count = rows.len();
    let mut out = Vec::with_capacity(count);
    let mut line = Vec::new();
    let old = *marks;
    for (index, mut row) in rows.into_iter().enumerate() {
        let end = content_end(&row);
        for (mark, old) in marks.iter_mut().zip(&old) {
            if old.row == index {
                mark.in_line = Some(line.len() + old.col.min(end));
            }
        }
        let wraps = is_wrapped(&row) && index + 1 < count;
        push_cells(&mut line, row.front_split_off(end));
        if !wraps {
            let keep = marks.iter().filter_map(|mark| mark.in_line).max();
            while line.len() > keep.unwrap_or(0) && line.last().is_some_and(Cell::is_empty) {
                line.pop();
            }
            cut(&mut line, cols, marks, &mut out);
        }
    }
    out
}

/// Appends a row's cells without the flags that depend on the width. Half of a wide char whose
/// other half was erased becomes a blank.
fn push_cells(line: &mut Vec<Cell>, cells: Vec<Cell>) {
    let start = line.len();
    for mut cell in cells {
        cell.flags
            .remove(Flags::WRAPLINE | Flags::LEADING_WIDE_CHAR_SPACER);
        let second_half = cell.flags.contains(Flags::WIDE_CHAR_SPACER);
        match line[start..].last_mut() {
            Some(last) if last.flags.contains(Flags::WIDE_CHAR) => {
                if !second_half {
                    last.clear_wide();
                }
            }
            _ => cell.flags.remove(Flags::WIDE_CHAR_SPACER),
        }
        line.push(cell);
    }
    if let Some(last) = line.last_mut() {
        if last.flags.contains(Flags::WIDE_CHAR) {
            last.clear_wide();
        }
    }
}

/// Empties `line` into rows of `cols` cells; a new row also starts at the screen's top.
fn cut(line: &mut Vec<Cell>, cols: usize, marks: &mut [Mark; 3], out: &mut Vec<Row<Cell>>) {
    let top = marks[0].in_line.filter(|&at| at > 0);
    let marked = marks.iter().any(|mark| mark.in_line.is_some());
    let len = line.len();
    let mut row: Vec<Cell> = Vec::with_capacity(cols);
    let mut cells = line.drain(..);
    for at in 0..=len {
        let cell = cells.next();
        let needs = cell.as_ref().map_or(0, |cell| {
            1 + usize::from(cell.flags.contains(Flags::WIDE_CHAR))
        });
        if row.len() + needs > cols || top == Some(at) {
            let mut filler = Cell::default();
            filler.flags.insert(Flags::LEADING_WIDE_CHAR_SPACER);
            row.resize(cols, filler);
            row[cols - 1].flags.insert(Flags::WRAPLINE);
            let full = std::mem::replace(&mut row, Vec::with_capacity(cols));
            out.push(Row::from_vec(full, cols));
        }
        if marked {
            for mark in marks.iter_mut().filter(|mark| mark.in_line == Some(at)) {
                (mark.in_line, mark.row, mark.col) = (None, out.len(), row.len());
            }
        }
        row.extend(cell);
    }
    let used = row.len();
    row.resize(cols, Cell::default());
    out.push(Row::from_vec(row, used));
}

/// The cursor at its mark, or in the nearest row when its own is not on the screen.
fn placed(mut cursor: Cursor<Cell>, mark: &Mark, top: usize, size: &Size) -> Cursor<Cell> {
    let row = mark.row.clamp(top, top + size.rows - 1);
    cursor.point.line = Line((row - top) as i32);
    cursor.point.column = Column(mark.col.min(size.cols - 1));
    cursor.input_needs_wrap = row == mark.row && mark.col == size.cols;
    cursor
}
