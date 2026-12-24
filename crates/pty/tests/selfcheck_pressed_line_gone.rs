//! A pressed start follows its line, or is dropped with it.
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

/// Output, the pressed row, and the row that holds the pressed line afterwards.
type Case = (&'static str, usize, Option<usize>);

/// The alternate screen with the lines s0 to s3, the cursor on the last one.
fn filled() -> Emulator {
    let mut e = Emulator::new(10, 4, 100);
    let _ = e.advance(b"\x1b[?1049h\x1b[Hs0\r\ns1\r\ns2\r\ns3");
    e
}

#[test]
fn the_pressed_line_is_followed_or_nothing_is_selected() {
    let cases: [Case; 20] = [
        // A scroll region without the pressed row.
        ("\x1b[1;2r\x1b[2;1H\n", 3, Some(3)),
        ("\x1b[1;3r\x1b[H\x1bM", 3, Some(3)),
        // The top row of a region leaves it, also by deleting lines.
        ("\x1b[2;4r\x1b[4;1H\n", 1, None),
        ("\x1b[2;1H\x1b[M", 1, None),
        ("\x1b[2;4r\x1b[4;1H\n", 2, Some(1)),
        // Inserted lines and scrolls down, in full and partial regions.
        ("\x1b[2;1H\x1b[L", 1, Some(2)),
        ("\x1b[3;1H\x1b[2L", 2, None),
        ("\x1b[2;3r\x1b[2T", 1, None),
        ("\x1b[2;4r\x1b[T", 1, Some(2)),
        ("\x1b[T", 2, Some(3)),
        ("\x1b[T", 3, None),
        ("\x1b[4T", 0, None),
        // A region that ends above the pressed row.
        ("\x1b[1;2r\x1b[2T", 2, Some(2)),
        ("\x1b[1;3r\x1b[2T", 3, Some(3)),
        // Out and back, or back after moving.
        ("\x1b[4;1H\n\x1b[H\x1bM", 0, None),
        ("\x1b[H\x1bM\x1b[4;1H\n", 0, Some(0)),
        // Another row is erased.
        ("\x1b[1;1H\x1b[2Kx", 1, Some(1)),
        // The last row is redrawn with the letters that also end a scroll.
        ("\x1b[4;1Hs3LMTl", 3, Some(3)),
        // To the other screen and back.
        ("\x1b[?1049l", 0, None),
        ("\x1b[?1049l\x1b[?1049h", 2, None),
    ];
    for (output, pressed, now) in cases {
        for (sync, col) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
            // The two limits of a synchronized update, see `Emulator::advance`.
            let unseen = ["\x1b[4;1H\n\x1b[H\x1bM", "\x1b[1;1H\x1b[2Kx"];
            if sync && unseen.contains(&output) {
                continue;
            }
            let mut e = filled();
            e.start_selection(pressed, col);
            if sync {
                let _ = e.advance(format!("\x1b[?2026h{output}\x1b[?2026l").as_bytes());
            } else {
                let _ = e.advance(output.as_bytes());
            }
            let row = now.unwrap_or(pressed);
            let want = now.map(|row| e.snapshot(true).lines[row][col..].to_string());
            e.extend_selection(row, 9);
            let case = format!("{output:?} at {pressed}:{col}, sync {sync}");
            assert_eq!(e.selection_text(), want, "{case}");
            assert_eq!(
                e.snapshot(true).selection.is_some(),
                now.is_some(),
                "{case}"
            );
        }
    }
}

#[test]
fn a_press_in_the_history_keeps_its_line_or_is_dropped() {
    for (output, kept) in [
        ("\r\nmore\r\nmore", true),
        ("\x1b[H\x1bM", true),
        ("\x1b[3J", false),
    ] {
        let mut e = Emulator::new(10, 3, 100);
        let _ = e.advance(b"h0\r\nh1\r\nh2\r\nh3\r\nh4\r\nh5");
        e.scroll_up(2);
        e.start_selection(0, 0);
        let line = e.snapshot(true).lines[0].clone();
        let _ = e.advance(output.as_bytes());
        e.extend_selection(0, 9);
        assert_eq!(e.selection_text(), kept.then(|| line.clone()), "{output:?}");
    }
}
