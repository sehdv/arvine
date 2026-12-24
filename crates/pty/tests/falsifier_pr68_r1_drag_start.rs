#![allow(warnings, clippy::all)]
//! Regression tests: a selection that was started (button down) but not yet extended must not
//! continue from other text when output pushes the pressed line out of the terminal.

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

const ROWS: usize = 4;

#[derive(Clone, Copy, Debug)]
enum Screen {
    Alternate,
    /// The primary screen with this history limit.
    Primary(usize),
}

const SCREENS: [Screen; 4] = [
    Screen::Alternate,
    Screen::Primary(0),
    Screen::Primary(3),
    Screen::Primary(100),
];

impl Screen {
    /// Lines that can still be reached above the screen.
    fn history(self) -> usize {
        match self {
            Screen::Alternate => 0,
            Screen::Primary(limit) => limit,
        }
    }

    /// A full screen of the lines s0 to s3, the cursor on the last one.
    fn filled(self) -> Emulator {
        let (limit, enter) = match self {
            Screen::Alternate => (100, "\x1b[?1049h\x1b[H"),
            Screen::Primary(limit) => (limit, ""),
        };
        let mut e = Emulator::new(10, ROWS as u16, limit);
        let _ = e.advance(format!("{enter}{}", first_lines().join("\r\n")).as_bytes());
        assert_eq!(e.snapshot(true).lines, first_lines(), "{self:?}");
        e
    }
}

fn first_lines() -> Vec<String> {
    (0..ROWS).map(|i| format!("s{i}")).collect()
}

/// How the output reaches the emulator.
#[derive(Clone, Copy, Debug)]
enum Feed {
    OneChunk,
    ByteByByte,
    SynchronizedUpdate,
}

const FEEDS: [Feed; 3] = [Feed::OneChunk, Feed::ByteByByte, Feed::SynchronizedUpdate];

impl Feed {
    fn send(self, e: &mut Emulator, output: &str) {
        match self {
            Feed::OneChunk => {
                let _ = e.advance(output.as_bytes());
            }
            Feed::ByteByByte => {
                for byte in output.as_bytes() {
                    let _ = e.advance(&[*byte]);
                }
            }
            Feed::SynchronizedUpdate => {
                let _ = e.advance(format!("\x1b[?2026h{output}\x1b[?2026l").as_bytes());
            }
        }
    }
}

/// Drags on from the pressed cell. `want` is the text from there to the end of the screen, or
/// None when the pressed line is gone: then no drag may select anything.
fn check(e: &mut Emulator, want: Option<String>, case: &str) {
    if let Some(want) = want {
        e.extend_selection(ROWS - 1, 9);
        assert_eq!(e.selection_text(), Some(want), "{case}");
        assert!(e.snapshot(true).selection.is_some(), "{case}");
    } else {
        for row in 0..ROWS {
            e.extend_selection(row, 9);
            assert_eq!(e.selection_text(), None, "{case}, dragged to row {row}");
            assert_eq!(e.snapshot(true).selection, None, "{case}, to row {row}");
        }
    }
}

#[test]
fn a_pressed_line_that_scrolled_off_the_alternate_screen_is_not_replaced() {
    let mut e = Screen::Alternate.filled();
    e.start_selection(0, 0); // on "s0"
    let _ = e.advance(b"\r\nnew");
    assert_eq!(e.snapshot(true).lines, ["s1", "s2", "s3", "new"]);
    e.extend_selection(0, 9);
    assert_eq!(e.selection_text(), None, "s0 was pressed and is gone");
    assert_eq!(e.snapshot(true).selection, None);
}

#[test]
fn a_pressed_line_pushed_off_the_bottom_is_not_replaced() {
    let mut e = Screen::Primary(100).filled();
    e.start_selection(3, 0); // on "s3"
    let _ = e.advance(b"\x1b[H\x1bM");
    assert_eq!(e.snapshot(true).lines, ["", "s0", "s1", "s2"]);
    e.extend_selection(3, 9);
    assert_eq!(e.selection_text(), None, "s3 was pressed and is gone");
    assert_eq!(e.snapshot(true).selection, None);
}

#[test]
fn a_drag_goes_on_from_the_pressed_text_or_selects_nothing_when_output_scrolls_up() {
    let (mut kept, mut gone) = (0, 0);
    for screen in SCREENS {
        for feed in FEEDS {
            for count in 1..=12 {
                for row in 0..ROWS {
                    for col in 0..2 {
                        let mut e = screen.filled();
                        e.start_selection(row, col);
                        let mut all = first_lines();
                        all.extend((0..count).map(|i| format!("n{i}")));
                        let output: String = all[ROWS..]
                            .iter()
                            .fold(String::new(), |out, line| out + "\r\n" + line);
                        feed.send(&mut e, &output);
                        assert_eq!(e.snapshot(true).lines, all[count..]);
                        let alive = count <= row + screen.history();
                        let want = alive.then(|| all[row..].join("\n")[col..].to_string());
                        let case = format!("{screen:?} {feed:?}, {count} up, at {row}:{col}");
                        *(if alive { &mut kept } else { &mut gone }) += 1;
                        check(&mut e, want, &case);
                    }
                }
            }
        }
    }
    assert_eq!(kept + gone, 4 * 3 * 12 * ROWS * 2);
    assert!(kept > 300 && gone > 300, "{kept} kept, {gone} gone");
}

#[test]
fn a_drag_goes_on_from_the_pressed_text_or_selects_nothing_when_output_scrolls_down() {
    let (mut kept, mut gone) = (0, 0);
    for screen in SCREENS {
        for feed in FEEDS {
            for count in 1..=ROWS {
                for output in [
                    format!("\x1b[{count}T"),
                    format!("\x1b[H{}", "\x1bM".repeat(count)),
                    format!("\x1b[H\x1b[{count}L"),
                ] {
                    for row in 0..ROWS {
                        for col in 0..2 {
                            let mut e = screen.filled();
                            e.start_selection(row, col);
                            feed.send(&mut e, &output);
                            let left = first_lines()[..ROWS - count].to_vec();
                            let mut now = vec![String::new(); count];
                            now.extend(left.clone());
                            assert_eq!(e.snapshot(true).lines, now, "{output:?}");
                            let alive = row < left.len();
                            let want = alive.then(|| left[row..].join("\n")[col..].to_string());
                            let case = format!("{screen:?} {feed:?} {output:?}, at {row}:{col}");
                            *(if alive { &mut kept } else { &mut gone }) += 1;
                            check(&mut e, want, &case);
                        }
                    }
                }
            }
        }
    }
    assert_eq!(kept + gone, 4 * 3 * ROWS * 3 * ROWS * 2);
    assert!(kept > 300 && gone > 300, "{kept} kept, {gone} gone");
}

#[test]
fn keeps_a_drag_going_when_the_pressed_row_is_redrawn_in_place() {
    let mut ran = 0;
    for screen in SCREENS {
        for feed in FEEDS {
            for row in 0..ROWS {
                let mut e = screen.filled();
                e.start_selection(row, 0);
                feed.send(&mut e, &format!("\x1b[{};1Hz{row}", row + 1));
                e.extend_selection(row, 9);
                let case = format!("{screen:?} {feed:?} row {row}");
                assert_eq!(e.selection_text(), Some(format!("z{row}")), "{case}");
                ran += 1;
            }
        }
    }
    assert_eq!(ran, 4 * 3 * ROWS);
}
