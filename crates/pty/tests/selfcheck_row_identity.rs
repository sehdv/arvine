//! A pressed start is told apart by its row's own cells, not by text: it ends up on the row that
//! was pressed, or nothing is selected.
#![allow(dead_code)]

use arvine_pty::{render_ansi_spans, CellColor, ScreenSnapshot, StyledSpan};

// The emulator is private to the crate, so its source is compiled into this test.
#[path = "../src/emulator.rs"]
mod emulator;
use emulator::Emulator;

/// The emulator asks its crate root for this one; answered through the public API.
fn xterm256_to_rgb(idx: u8) -> (u8, u8, u8) {
    let rows = render_ansi_spans(format!("\x1b[38;5;{idx}mX").as_bytes(), 2, 1);
    match rows[0][0].fg {
        CellColor::Rgb(r, g, b) => (r, g, b),
        other => panic!("{idx}: {other:?}"),
    }
}

const COLS: usize = 6;
const ROWS: usize = 4;
/// Rows above the screen; with a history of this many lines, it is full.
const ABOVE: usize = 3;
const LAST: (usize, usize) = (ROWS - 1, COLS - 1);

/// The alternate screen, or the primary one with a full history, showing the last four of seven
/// rows. `mark` gives the text of each.
fn filled(alternate: bool, mark: fn(usize) -> String) -> Emulator {
    let mut e = Emulator::new(COLS as u16, ROWS as u16, ABOVE);
    let text: Vec<String> = (0..ABOVE + ROWS).map(mark).collect();
    let enter = if alternate { "\x1b[?1049h\x1b[H" } else { "" };
    let _ = e.advance(format!("{enter}{}", text.join("\r\n")).as_bytes());
    e
}

fn unique(row: usize) -> String {
    format!("row-{row}")
}

const MARKS: [fn(usize) -> String; 3] = [unique, |_| "======".to_string(), |_| String::new()];

/// Lines to scroll back, and the row in that view, where a uniquely marked row is.
fn place(e: &mut Emulator, row: usize) -> Option<(usize, usize)> {
    for back in 0..=ABOVE {
        e.scroll_to_bottom();
        e.scroll_up(back);
        let lines = e.snapshot(true).lines;
        if let Some(at) = lines.iter().position(|line| *line == unique(row)) {
            return Some((e.scrollback_offset(), at));
        }
    }
    None
}

type Span = Option<((usize, usize), (usize, usize))>;

/// Presses the row, sends the output and drags to the last cell of the view where a twin with
/// unique rows has the pressed one. Returns the highlighted cells and the right ones.

fn press(alternate: bool, mark: fn(usize) -> String, output: &str, row: usize) -> (Span, Span) {
    let mut twin = filled(alternate, unique);
    let _ = twin.advance(output.as_bytes());
    let at = place(&mut twin, row);

    let mut e = filled(alternate, mark);
    let back = ABOVE.saturating_sub(row);
    e.scroll_up(back);
    e.start_selection(row + back - ABOVE, COLS - 1);
    let _ = e.advance(output.as_bytes());
    e.scroll_to_bottom();
    e.scroll_up(at.map_or(0, |(back, _)| back));
    e.extend_selection(LAST.0, LAST.1);
    let want = at.map(|(_, line)| ((line, COLS - 1), LAST));
    (e.snapshot(true).selection, want)
}

#[test]
fn a_pressed_row_is_the_one_selected_or_nothing_is() {
    let mut outputs = Vec::new();
    for n in 1..=ROWS {
        // Regions one line high: insert and delete line on a region's last row.
        for (bottom, ch) in [(4, 'L'), (4, 'M'), (3, 'L'), (3, 'M')] {
            outputs.push(format!("\x1b[1;{bottom}r\x1b[{bottom};1H\x1b[{n}{ch}"));
        }
        // Both directions, the whole screen and the two lowest rows.
        for region in ["", "\x1b[3;4r"] {
            for ch in ['S', 'T'] {
                outputs.push(format!("{region}\x1b[{n}{ch}"));
            }
        }
        outputs.push(format!("\x1b[4;1H{}", "\n".repeat(n)));
        outputs.push(format!("\x1b[H{}", "\x1bM".repeat(n)));
    }
    let (mut ran, mut kept, mut faults) = (0, 0, Vec::new());
    for alternate in [false, true] {
        for output in &outputs {
            for sync in [false, true] {
                let output = match sync {
                    true => format!("\x1b[?2026h{output}\x1b[?2026l"),
                    false => output.clone(),
                };
                for row in if alternate { ABOVE } else { 0 }..ABOVE + ROWS {
                    for mark in MARKS {
                        let (got, want) = press(alternate, mark, &output, row);
                        ran += 1;
                        kept += usize::from(got.is_some());
                        if got.is_some() && got != want {
                            let text = mark(row);
                            faults.push(format!(
                                "{alternate} {output:?} {row} {text:?}: {got:?}, not {want:?}"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert_eq!(ran, outputs.len() * 2 * (ROWS + ABOVE + ROWS) * MARKS.len());
    assert!(
        faults.is_empty(),
        "{} wrong: {:#?}",
        faults.len(),
        faults.first()
    );
    assert!(kept > ran / 3, "only {kept} of {ran} kept");
}

#[test]
fn a_one_row_screen_emptied_in_place_drops_the_start() {
    for output in ["\x1bM", "\x1b[T", "\x1b[L", "\x1b[?2026h\x1b[T\x1b[?2026l"] {
        let mut e = Emulator::new(COLS as u16, 1, 0);
        let _ = e.advance(b"\x1b[?1049hgone");
        e.start_selection(0, 0);
        let _ = e.advance(output.as_bytes());
        e.extend_selection(0, COLS - 1);
        assert_eq!(e.selection_text(), None, "{output:?}");
    }
}

#[test]
fn a_history_press_holds_through_an_overlong_synchronized_update() {
    const HELD: usize = 0x20_0000;
    // Two lines enter the full history: rows 0 and 1 leave it, row 2 is the oldest after that.
    for (row, kept) in [(0, false), (1, false), (2, true)] {
        let mut e = filled(false, unique);
        let start = "\x1b[?2026h\r\n\r\n";
        let filler = "\x07".repeat(HELD - 500);
        let _ = e.advance(format!("{start}{filler}").as_bytes());
        e.scroll_up(ABOVE - row);
        e.start_selection(0, 0);
        let _ = e.advance("\x07".repeat(1000).as_bytes());
        e.extend_selection(0, COLS - 1);
        assert_eq!(e.selection_text(), kept.then(|| unique(row)), "{row}");
    }
}

#[test]
fn a_blank_last_row_keeps_its_start_while_letters_are_written_elsewhere() {
    for output in [
        "\x1b[HLMT",
        "\x1b[1;2HTo LM\x1b[6n",
        "\x1b[?2026h\x1b[HLMT\x1b[?2026l",
        "\x1b[?2026h\x1b[2;1Hrow\x1b[?2026l",
        "\x1b[1;3r\x1b[3;1H\nLMT",
    ] {
        let mut e = Emulator::new(COLS as u16, ROWS as u16, 0);
        let _ = e.advance(b"\x1b[?1049h");
        e.start_selection(LAST.0, 0);
        let _ = e.advance(output.as_bytes());
        e.extend_selection(LAST.0, LAST.1);
        let want = Some(((LAST.0, 0), LAST));
        assert_eq!(e.snapshot(true).selection, want, "{output:?}");
    }
}
