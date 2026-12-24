//! Pure helpers between the chars of a row and the terminal's cell columns. The selection
//! itself lives in the terminal.

use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, Copy)]
pub struct Pos {
    pub row: usize,
    pub col: usize,
}

/// Cells the emulator gives a char: the same crate and clamp as `alacritty_terminal`, so paint and
/// selection stay on its grid. Combining marks take 0.
pub fn cell_width(ch: char) -> usize {
    ch.width().unwrap_or(1).min(2)
}

/// Char index under terminal cell column `col`; past the end gives the char count.
pub fn char_at_col(line: &str, col: usize) -> usize {
    let mut acc = 0;
    for (i, ch) in line.chars().enumerate() {
        acc += cell_width(ch);
        if acc > col {
            return i;
        }
    }
    line.chars().count()
}

/// First cell column of char `idx`; past the end gives the width of the line.
pub fn col_of_char(line: &str, idx: usize) -> usize {
    line.chars().take(idx).map(cell_width).sum()
}

/// Chars (end exclusive) of view row `row` inside a selection of (row, cell column) pairs,
/// both included.
pub fn row_chars(
    line: &str,
    row: usize,
    (start, end): ((usize, usize), (usize, usize)),
) -> Option<(usize, usize)> {
    if row < start.0 || row > end.0 {
        return None;
    }
    let len = line.chars().count();
    let from = if row == start.0 {
        char_at_col(line, start.1)
    } else {
        0
    };
    let to = if row == end.0 {
        let next = char_at_col(line, end.1) + 1;
        // Combining marks go with their base.
        let marks = line.chars().skip(next).take_while(|&c| cell_width(c) == 0);
        (next + marks.count()).min(len)
    } else {
        len
    };
    (from < to).then_some((from, to))
}

fn is_word(ch: char) -> bool {
    !ch.is_whitespace() && !"\"'`()[]{}<>,;|".contains(ch)
}

/// Inclusive char range of the word (or blank run) at `idx`.
pub fn word_range(line: &str, idx: usize) -> (usize, usize) {
    let chars: Vec<char> = line.chars().collect();
    let Some(&at) = chars.get(idx) else {
        return (idx, idx);
    };
    let kind = is_word(at);
    let same = |i: usize| is_word(chars[i]) == kind && (kind || chars[i].is_whitespace());
    let mut s = idx;
    while s > 0 && same(s - 1) {
        s -= 1;
    }
    let mut e = idx;
    while e + 1 < chars.len() && same(e + 1) {
        e += 1;
    }
    (s, e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_width_matches_the_emulator() {
        for (ch, width) in [
            ('a', 1),
            ('é', 1),
            ('\u{301}', 0),
            ('\u{fe0f}', 0),
            ('界', 2),
            ('\u{1F680}', 2),
            ('\u{2705}', 2),
            ('\u{2B50}', 2),
        ] {
            assert_eq!(cell_width(ch), width, "{ch:?}");
            // The emulator fills a 6-cell row with exactly 6 of these cells.
            let rows = arvine_pty::render_ansi_spans(format!("x{ch}abcdef").as_bytes(), 6, 2);
            let cells: usize = rows[0][0].text.chars().map(cell_width).sum();
            assert_eq!(cells, 6, "{ch:?}");
        }
        // Rocket, check, star and CJK before the pipe: it sits in column 8.
        assert_eq!(char_at_col("\u{1F680}\u{2705}\u{2B50}界|", 8), 4);
    }

    #[test]
    fn wide_chars_map_two_cells_to_one_char() {
        let line = "a日本b";
        assert_eq!(char_at_col(line, 0), 0);
        assert_eq!(char_at_col(line, 1), 1);
        assert_eq!(char_at_col(line, 2), 1);
        assert_eq!(char_at_col(line, 3), 2);
        assert_eq!(char_at_col(line, 5), 3);
        assert_eq!(char_at_col(line, 99), 4);
    }

    #[test]
    fn word_and_blank_runs() {
        let line = "cd  /tmp/x.rs now";
        assert_eq!(word_range(line, 6), (4, 12));
        assert_eq!(word_range(line, 2), (2, 3));
        assert_eq!(word_range(line, 99), (99, 99));
        assert_eq!(word_range("(foo)", 2), (1, 3));
    }
}
