//! The pane with the selection keeps the picture the selection was made on.

use arvine::selection::{Pos, Selection};
use arvine_pty::render_ansi_spans;

const MARKED: &str = "marked text";

/// The rows the real emulator shows after `output`, on a screen of 20x4.
fn screen(output: &str) -> Vec<String> {
    render_ansi_spans(output.as_bytes(), 20, 4)
        .iter()
        .map(|row| row.iter().map(|span| span.text.as_str()).collect())
        .collect()
}

#[test]
fn the_held_picture_keeps_the_marked_text_and_a_newer_one_does_not() {
    let first = format!("$ run\r\n{MARKED}\r\ndone");
    let held = screen(&first);
    // No row is long enough to wrap.
    let wrapped = [false; 4];
    let mark = Selection::span(
        Pos { row: 1, col: 0 },
        Pos {
            row: 1,
            col: MARKED.len() - 1,
        },
    );
    assert_eq!(mark.extract(&held, &wrapped), MARKED);

    let newer = [
        ("200 equal lines", "\r\nsame".repeat(200)),
        ("clear", "\x1b[2J\x1b[H".to_string()),
        (
            "full repaint",
            format!("\x1b[2J\x1b[Hagent\r\nthinking\r\ndone\r\n{MARKED}"),
        ),
    ];
    for (name, more) in newer {
        let new = screen(&format!("{first}{more}"));
        assert_ne!(mark.extract(&new, &wrapped), MARKED, "{name}");
        assert_eq!(mark.extract(&held, &wrapped), MARKED, "{name}");
    }
}
