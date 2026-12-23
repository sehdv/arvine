//! Pure text-selection model over a terminal snapshot. Columns are char indices into a row.

use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub row: usize,
    pub col: usize,
}

/// An inclusive selection from `anchor` to `head`; either may come first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
    /// True for a bare click that has not been dragged: nothing is selected yet.
    pub caret: bool,
}

impl Selection {
    pub fn caret(at: Pos) -> Self {
        Self {
            anchor: at,
            head: at,
            caret: true,
        }
    }

    pub fn span(anchor: Pos, head: Pos) -> Self {
        Self {
            anchor,
            head,
            caret: false,
        }
    }

    pub fn drag_to(&mut self, head: Pos) {
        self.head = head;
        if head != self.anchor {
            self.caret = false;
        }
    }

    pub fn ordered(&self) -> (Pos, Pos) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// Selected half-open char range of `row`, given the row has `len` chars.
    pub fn row_span(&self, row: usize, len: usize) -> Option<(usize, usize)> {
        if self.caret {
            return None;
        }
        let (s, e) = self.ordered();
        if row < s.row || row > e.row {
            return None;
        }
        let start = if row == s.row { s.col } else { 0 };
        let end = if row == e.row {
            e.col.saturating_add(1)
        } else {
            len
        };
        let (start, end) = (start.min(len), end.min(len));
        (start < end).then_some((start, end))
    }

    /// Selected text. Rows that soft-wrap into the next one are joined without a newline;
    /// other rows lose trailing spaces. Out-of-range rows are ignored.
    pub fn extract(&self, lines: &[String], wrapped: &[bool]) -> String {
        if self.caret || lines.is_empty() {
            return String::new();
        }
        let (s, e) = self.ordered();
        let last = e.row.min(lines.len() - 1);
        let mut out = String::new();
        for (row, line) in lines.iter().enumerate().take(last + 1).skip(s.row) {
            let chars: Vec<char> = line.chars().collect();
            let text: String = match self.row_span(row, chars.len()) {
                Some((a, b)) => chars[a..b].iter().collect(),
                None => String::new(),
            };
            let soft = wrapped.get(row).copied().unwrap_or(false);
            if soft {
                out.push_str(&text);
            } else {
                out.push_str(text.trim_end());
                if row != last {
                    out.push('\n');
                }
            }
        }
        out
    }
}

/// Selection of every row.
pub fn select_all(lines: &[String]) -> Option<Selection> {
    let last = lines.len().checked_sub(1)?;
    let end_col = lines[last].chars().count().saturating_sub(1);
    Some(Selection::span(
        Pos { row: 0, col: 0 },
        Pos {
            row: last,
            col: end_col,
        },
    ))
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

    fn p(row: usize, col: usize) -> Pos {
        Pos { row, col }
    }
    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reversed_drag_is_normalised() {
        let l = lines(&["hello world"]);
        let a = Selection::span(p(0, 4), p(0, 0));
        let b = Selection::span(p(0, 0), p(0, 4));
        assert_eq!(a.ordered(), b.ordered());
        assert_eq!(a.extract(&l, &[false]), "hello");
    }

    #[test]
    fn multi_line_trims_trailing_spaces_and_joins_rows_with_newlines() {
        let l = lines(&["abc   ", "def", "ghi"]);
        let s = Selection::span(p(0, 1), p(2, 1));
        assert_eq!(s.extract(&l, &[false; 3]), "bc\ndef\ngh");
    }

    #[test]
    fn soft_wrapped_rows_join_without_newline() {
        let l = lines(&["abc ", "def"]);
        let s = Selection::span(p(0, 0), p(1, 2));
        assert_eq!(s.extract(&l, &[true, false]), "abc def");
    }

    #[test]
    fn caret_selects_nothing_until_dragged() {
        let l = lines(&["abc"]);
        let mut s = Selection::caret(p(0, 1));
        assert_eq!(s.extract(&l, &[false]), "");
        assert_eq!(s.row_span(0, 3), None);
        s.drag_to(p(0, 2));
        assert_eq!(s.extract(&l, &[false]), "bc");
    }

    #[test]
    fn out_of_range_never_panics() {
        let l = lines(&["abc"]);
        let s = Selection::span(p(0, 2), p(9, 99));
        assert_eq!(s.extract(&l, &[]), "c");
        assert_eq!(Selection::span(p(5, 0), p(6, 0)).extract(&l, &[]), "");
        assert_eq!(Selection::span(p(0, 0), p(0, 1)).extract(&[], &[]), "");
        assert_eq!(select_all(&[]), None);
    }

    #[test]
    fn row_span_covers_middle_rows_fully() {
        let s = Selection::span(p(0, 2), p(2, 0));
        assert_eq!(s.row_span(0, 5), Some((2, 5)));
        assert_eq!(s.row_span(1, 4), Some((0, 4)));
        assert_eq!(s.row_span(2, 4), Some((0, 1)));
        assert_eq!(s.row_span(3, 4), None);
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

    #[test]
    fn select_all_spans_every_row() {
        let l = lines(&["ab", "cde"]);
        let s = select_all(&l).expect("rows");
        assert_eq!(s.extract(&l, &[false, false]), "ab\ncde");
    }
}
