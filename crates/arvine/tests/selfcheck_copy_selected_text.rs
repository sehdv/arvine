//! The highlight comes from the terminal's selection, which stays on its text.

use arvine::selection::{cell_width, char_at_col, col_of_char, row_chars};

type Cells = ((usize, usize), (usize, usize));
/// Row text, row number, selected cells and the highlighted chars.
type Highlighted = (&'static str, usize, Cells, Option<(usize, usize)>);

#[test]
fn the_first_cell_of_every_char() {
    for line in ["", "abc", "a中b界", "e\u{301}x", "\u{1F680} ok", "中中"] {
        let mut col = 0;
        for (i, ch) in line.chars().enumerate() {
            assert_eq!(col_of_char(line, i), col, "{line:?} {i}");
            // Every cell of the char leads back to the same first cell.
            for cell in col..col + cell_width(ch) {
                assert_eq!(col_of_char(line, char_at_col(line, cell)), col);
            }
            col += cell_width(ch);
        }
        for past in [line.chars().count(), 99] {
            assert_eq!(col_of_char(line, past), col, "{line:?}");
        }
    }
}

#[test]
fn highlighted_chars_of_a_row() {
    let cases: [Highlighted; 16] = [
        ("hello", 0, ((0, 1), (0, 3)), Some((1, 4))),
        ("hello", 0, ((0, 2), (0, 2)), Some((2, 3))),
        ("hello", 0, ((0, 0), (0, 79)), Some((0, 5))),
        ("hello", 1, ((0, 2), (2, 0)), Some((0, 5))),
        ("hello", 0, ((0, 2), (2, 0)), Some((2, 5))),
        ("hello", 2, ((0, 2), (2, 0)), Some((0, 1))),
        ("hello", 3, ((0, 2), (2, 0)), None),
        ("hello", 0, ((1, 0), (2, 0)), None),
        ("hello", 0, ((0, 9), (1, 0)), None),
        ("", 1, ((0, 0), (2, 0)), None),
        // A wide char counts whole, from its first and from its second cell.
        ("a中b", 0, ((0, 1), (0, 1)), Some((1, 2))),
        ("a中b", 0, ((0, 2), (0, 3)), Some((1, 3))),
        ("a中b", 0, ((0, 0), (0, 2)), Some((0, 2))),
        // A combining mark goes with its base.
        ("e\u{301}x", 0, ((0, 0), (0, 0)), Some((0, 2))),
        ("e\u{301}x", 0, ((0, 1), (0, 1)), Some((2, 3))),
        ("xe\u{301}", 0, ((0, 1), (0, 5)), Some((1, 3))),
    ];
    for (line, row, cells, want) in cases {
        assert_eq!(
            row_chars(line, row, cells),
            want,
            "{line:?} {row} {cells:?}"
        );
    }
}

fn source(path: &str) -> String {
    let full = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(full)
        .expect("source file")
        .replace("\r\n", "\n")
}

/// The body of one function, up to the next one.
fn body<'a>(src: &'a str, name: &str) -> &'a str {
    let from = src.find(&format!("fn {name}(")).expect(name);
    let rest = &src[from + 3..];
    &rest[..rest.find(" fn ").unwrap_or(rest.len())]
}

#[test]
fn the_mouse_selects_copies_and_clears_through_the_engine() {
    let mouse = source("src/gui/mouse.rs");
    for (function, call) in [
        ("mouse_down_left", "start_selection"),
        ("mouse_down_left", "extend_selection"),
        ("mouse_down_left", "clear_selection"),
        ("mouse_move", "extend_selection"),
        ("mouse_up_left", "clear_selection"),
        ("select_all_in", "extend_selection"),
        ("paste_clipboard", "clear_selection"),
        ("run_menu_action", "clear_selection"),
        ("selected_text", "selection_text"),
        ("selected_text", "cached_snapshots"),
        ("copy_selection", "selected_text"),
        ("render_context_menu", "selected_text"),
        ("row_highlight", "row_chars"),
        ("edit_selection", "last_pty_gens"),
    ] {
        assert!(body(&mouse, function).contains(call), "{function}: {call}");
    }
    assert!(!body(&mouse, "wheel_pane").contains("selection"));
    let painted = source("src/gui/terminal_element.rs");
    assert!(body(&painted, "terminal_element").contains("s.selection"));
    // Typing, and the leader key typed twice, clear it too.
    let gui = source("src/gui/mod.rs");
    assert_eq!(gui.matches("self.clear_selection();").count(), 2);
    assert!(!gui.contains("mouse.selection"));
}

/// Second model: the row as a list of cells, each naming the char that fills it.
fn model(line: &str, from: usize, to: usize) -> Option<(usize, usize)> {
    let cells: Vec<usize> = line
        .chars()
        .enumerate()
        .flat_map(|(i, c)| std::iter::repeat_n(i, cell_width(c)))
        .collect();
    let mut hit = cells.iter().enumerate();
    let mut hit = hit.by_ref().filter(|(cell, _)| (from..=to).contains(cell));
    let first = *hit.next()?.1;
    let mut end = hit.last().map_or(first, |(_, &i)| i) + 1;
    let chars: Vec<char> = line.chars().collect();
    while end < chars.len() && cell_width(chars[end]) == 0 {
        end += 1;
    }
    Some((first, end))
}

#[test]
fn every_selection_of_every_short_row() {
    let pieces = ['a', ' ', '中', '\u{301}', '\u{1F680}'];
    let mut lines = vec![String::new()];
    let mut from = 0;
    for _ in 0..4 {
        let to = lines.len();
        for i in from..to {
            for c in pieces {
                // A row cannot start with a combining mark: it has no cell of its own.
                if !(lines[i].is_empty() && cell_width(c) == 0) {
                    lines.push(format!("{}{c}", lines[i]));
                }
            }
        }
        from = to;
    }
    assert_eq!(lines.len(), 625);
    let cells: Vec<(usize, usize)> = (0..3).flat_map(|r| (0..10).map(move |c| (r, c))).collect();
    let mut ran = 0;
    for line in &lines {
        for (n, &start) in cells.iter().enumerate() {
            for &end in &cells[n..] {
                for row in 0..3 {
                    let want = (start.0..=end.0).contains(&row).then(|| {
                        let from = if row == start.0 { start.1 } else { 0 };
                        let to = if row == end.0 { end.1 } else { usize::MAX };
                        model(line, from, to)
                    });
                    let got = row_chars(line, row, (start, end));
                    assert_eq!(got, want.flatten(), "{line:?} {row} {start:?} {end:?}");
                    ran += 1;
                }
            }
        }
    }
    assert_eq!(ran, 625 * 465 * 3);
}
