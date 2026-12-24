#![allow(warnings, clippy::all)]
//! Regression tests: a pressed start stays on the very row that was pressed or is dropped, also
//! when rows repeat, in the last column and in a long synchronized update.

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
/// Rows written before the screen's own; they are in the history when there is one.
const ABOVE: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Screen {
    Alternate,
    /// The primary screen with this history limit.
    Primary(usize),
}

const SCREENS: [Screen; 3] = [Screen::Alternate, Screen::Primary(0), Screen::Primary(100)];

/// What the rows hold. The place of every row is read from a terminal with `Unique` rows, which
/// got the same output, so it does not depend on the text.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Rows {
    Unique,
    Same,
    Blank,
    Alternating,
}

const REPEATED: [Rows; 3] = [Rows::Same, Rows::Blank, Rows::Alternating];

fn label(row: usize) -> String {
    format!("line-{row}")
}

fn filled(screen: Screen, rows: Rows) -> Emulator {
    let (limit, enter) = match screen {
        Screen::Alternate => (100, "\x1b[?1049h\x1b[H"),
        Screen::Primary(limit) => (limit, ""),
    };
    let text: Vec<String> = (0..ABOVE + ROWS)
        .map(|row| match rows {
            Rows::Unique => label(row),
            Rows::Same => "======".to_string(),
            Rows::Blank => String::new(),
            Rows::Alternating => ["{    }", "[    ]"][row % 2].to_string(),
        })
        .collect();
    let mut e = Emulator::new(COLS as u16, ROWS as u16, limit);
    let _ = e.advance(format!("{enter}{}", text.join("\r\n")).as_bytes());
    assert_eq!(e.snapshot(true).lines, text[ABOVE..], "{screen:?} {rows:?}");
    e
}

/// Where a row of `Unique` is after `output`: lines to scroll back, and the row in that view.
fn place(screen: Screen, output: &str, row: usize) -> Option<(usize, usize)> {
    let mut e = filled(screen, Rows::Unique);
    let _ = e.advance(output.as_bytes());
    let find = |e: &Emulator| {
        let lines = e.snapshot(true).lines;
        lines.iter().position(|line| *line == label(row))
    };
    for back in 0..=20 {
        e.scroll_to_bottom();
        e.scroll_up(back);
        if e.scrollback_offset() != back {
            break;
        }
        if let Some(at) = find(&e) {
            return Some((back, at));
        }
    }
    None
}

/// One scroll, in every region, by every distance, from every row it can start in.
fn scrolls() -> Vec<String> {
    let mut out = Vec::new();
    for top in 1..=ROWS {
        for bottom in top + 1..=ROWS {
            let region = format!("\x1b[{top};{bottom}r");
            for n in 1..=ROWS {
                out.push(format!("{region}\x1b[{n}T"));
                out.push(format!("{region}\x1b[{n}S"));
                out.push(format!("{region}\x1b[{top}H{}", "\x1bM".repeat(n)));
                out.push(format!("{region}\x1b[{bottom}H{}", "\n".repeat(n)));
                for at in top..=bottom {
                    out.push(format!("{region}\x1b[{at}H\x1b[{n}L"));
                    out.push(format!("{region}\x1b[{at}H\x1b[{n}M"));
                }
            }
        }
    }
    out
}

/// Presses at a row (counted with the ones above the screen), sends the output, drags to the
/// last cell of the view and compares the first highlighted cell with the row's true place.
/// Returns the fault, and whether the pressed row still exists and is still selected.
fn press(
    screen: Screen,
    rows: Rows,
    output: &str,
    sync: bool,
    (row, col): (usize, usize),
    place: Option<(usize, usize)>,
) -> (Option<String>, bool, bool) {
    let mut e = filled(screen, rows);
    if row < ABOVE {
        e.scroll_up(ABOVE - row);
        e.start_selection(0, col);
    } else {
        e.start_selection(row - ABOVE, col);
    }
    let _ = if sync {
        e.advance(format!("\x1b[?2026h{output}\x1b[?2026l").as_bytes())
    } else {
        e.advance(output.as_bytes())
    };
    e.scroll_to_bottom();
    let (back, at) = place.unwrap_or((0, 0));
    e.scroll_up(back);
    assert_eq!(e.scrollback_offset(), back);
    e.extend_selection(ROWS - 1, COLS - 1);
    let got = e.snapshot(true).selection;
    let want = place.map(|_| ((at, col), (ROWS - 1, COLS - 1)));
    let fault = (got.is_some() && got != want).then(|| {
        format!("{screen:?} {rows:?} {output:?} sync {sync}, pressed {row}:{col}: got {got:?}, the row is at {want:?}")
    });
    (fault, place.is_some(), got.is_some())
}

/// Every scroll with every pressed row; returns the faults and how many cases ran.
fn sweep(contents: &[Rows], cols: &[usize]) -> (Vec<String>, usize, usize) {
    let (mut faults, mut ran, mut lost) = (Vec::new(), 0, 0);
    for screen in SCREENS {
        let first = if screen == Screen::Primary(100) {
            0
        } else {
            ABOVE
        };
        for output in scrolls() {
            for row in first..ABOVE + ROWS {
                let place = place(screen, &output, row);
                for &rows in contents {
                    for &col in cols {
                        for sync in [false, true] {
                            let (fault, alive, kept) =
                                press(screen, rows, &output, sync, (row, col), place);
                            ran += 1;
                            lost += usize::from(alive && !kept);
                            faults.extend(fault);
                        }
                    }
                }
            }
        }
    }
    (faults, ran, lost)
}

/// No fault; with `Unique` rows a start that could stay is not simply dropped either.
fn check((faults, ran, lost): (Vec<String>, usize, usize), cases: usize) {
    assert_eq!(ran, cases);
    let some: Vec<&String> = faults.iter().step_by(faults.len() / 8 + 1).collect();
    let count = faults.len();
    assert!(faults.is_empty(), "{count} of {ran} wrong: {some:#?}");
    assert!(lost * 50 < ran, "{lost} of {ran} starts dropped needlessly");
}

/// Outputs times pressable rows, both with and without a synchronized update.
fn cases() -> usize {
    scrolls().len() * (ROWS + ROWS + ABOVE + ROWS) * 2
}

#[test]
fn a_press_in_the_last_column_does_not_move_to_the_line_that_replaced_it() {
    // A status line below a scroll region, as pagers and editors have it.
    let mut e = filled(Screen::Alternate, Rows::Unique);
    e.start_selection(2, COLS - 1); // the end of "line-5"
    let _ = e.advance(b"\x1b[1;3r\x1b[H\x1bM");
    assert_eq!(e.snapshot(true).lines, ["", "line-3", "line-4", "line-6"]);
    e.extend_selection(2, 0);
    assert_eq!(e.selection_text(), None, "line-5 was pressed and is gone");
}

#[test]
fn a_pressed_last_row_that_an_inserted_line_pushed_off_is_not_replaced() {
    let mut e = filled(Screen::Alternate, Rows::Unique);
    e.start_selection(3, 0); // on "line-6"
    let _ = e.advance(b"\x1b[4;1H\x1b[Lother");
    let lines = e.snapshot(true).lines;
    assert_eq!(lines, ["line-3", "line-4", "line-5", "other"]);
    e.extend_selection(3, COLS - 1);
    assert_eq!(e.selection_text(), None, "line-6 was pressed and is gone");
}

#[test]
fn a_pressed_row_is_followed_or_dropped_in_every_scroll_and_column() {
    check(sweep(&[Rows::Unique], &[0, 3, COLS - 1]), cases() * 3);
}

#[test]
fn a_press_in_the_history_among_equal_rows_does_not_move_to_the_next_one() {
    let mut e = Emulator::new(10, 3, 100);
    let _ = e.advance(b"first\r\n}\r\n}\r\n}\r\nend\r\ns0\r\ns1\r\ns2");
    e.scroll_up(4);
    assert_eq!(e.snapshot(true).lines, ["}", "}", "}"]);
    e.start_selection(0, 0);
    // A reverse scroll changes the screen; the history stays as it is.
    let _ = e.advance(b"\x1b[H\x1bM");
    assert_eq!(e.snapshot(true).lines, ["}", "}", "}"]);
    e.extend_selection(2, 0);
    let got = e.selection_text();
    assert!(
        got.is_none() || got.as_deref() == Some("}\n}\n}"),
        "three rows were dragged over: {got:?}"
    );
}

#[test]
fn a_pressed_row_among_equal_rows_is_followed_or_dropped() {
    let (faults, ran, _) = sweep(&REPEATED, &[0, COLS - 1]);
    check((faults, ran, 0), cases() * 6);
}

/// Output whose synchronized update grows past the 2 MiB the library holds, which shows it in
/// the middle of whatever comes next. The press comes shortly before that.
fn overflow(output: &str, filler: &str, row: usize) -> Emulator {
    const HELD: usize = 0x20_0000;
    let mut e = filled(Screen::Alternate, Rows::Unique);
    let before = e.snapshot(true).lines;
    let start = format!("\x1b[?2026h{output}");
    let fill = filler.repeat((HELD - 500 - start.len()) / filler.len());
    let _ = e.advance((start + &fill).as_bytes());
    assert_eq!(e.snapshot(true).lines, before, "still held");
    e.start_selection(row, 0);
    let _ = e.advance(filler.repeat(1000 / filler.len() + 1).as_bytes());
    assert_ne!(e.snapshot(true).lines, before, "shown");
    e
}

#[test]
fn a_line_pushed_off_by_an_overlong_synchronized_update_is_not_replaced() {
    let mut e = overflow("\x1b[T", "\x1b[m", 3);
    assert_eq!(e.snapshot(true).lines, ["", "line-3", "line-4", "line-5"]);
    e.extend_selection(3, COLS - 1);
    assert_eq!(e.selection_text(), None, "line-6 was pressed and is gone");
}

#[test]
fn a_pressed_row_is_followed_or_dropped_in_an_overlong_synchronized_update() {
    let (mut ran, mut kept, mut faults) = (0, 0, Vec::new());
    for output in [
        "\x1b[T",
        "\x1b[2T",
        "\x1b[H\x1bM",
        "\x1b[2H\x1b[L",
        "\x1b[S",
    ] {
        for filler in ["\x1b[m", "\x07", "\x1b]0;title\x07"] {
            for row in 0..ROWS {
                let mut e = overflow(output, filler, row);
                e.extend_selection(ROWS - 1, COLS - 1);
                let got = e.snapshot(true).selection;
                let want = place(Screen::Alternate, output, ABOVE + row)
                    .map(|(_, at)| ((at, 0), (ROWS - 1, COLS - 1)));
                if got.is_some() && got != want {
                    faults.push(format!(
                        "{output:?} {filler:?} row {row}: {got:?}, not {want:?}"
                    ));
                }
                kept += usize::from(got.is_some());
                ran += 1;
            }
        }
    }
    assert_eq!(ran, 5 * 3 * ROWS);
    assert!(faults.is_empty(), "{faults:#?}");
    assert!(kept >= 30, "only {kept} starts kept");
}

#[test]
fn keeps_a_press_among_equal_rows_while_output_scrolls_up() {
    let mut ran = 0;
    for rows in [Rows::Unique, Rows::Same, Rows::Blank, Rows::Alternating] {
        for row in 0..ABOVE + ROWS {
            for n in 1..=6 {
                for col in [0, COLS - 1] {
                    let output = format!("\x1b[4H{}", "\n".repeat(n));
                    let screen = Screen::Primary(100);
                    let at = place(screen, &output, row);
                    let (fault, alive, kept) = press(screen, rows, &output, false, (row, col), at);
                    assert_eq!(fault, None);
                    assert!(alive && kept, "{rows:?} row {row}, {n} up, column {col}");
                    ran += 1;
                }
            }
        }
    }
    assert_eq!(ran, 4 * 7 * 6 * 2);
}

#[test]
fn keeps_a_press_while_its_row_is_redrawn_with_letters_that_also_end_a_scroll() {
    let mut ran = 0;
    for screen in SCREENS {
        for rows in [Rows::Unique, Rows::Same, Rows::Blank] {
            for row in 0..ROWS {
                for col in [0, COLS - 1] {
                    for text in ["LMTl", "lTML", "MMMMM"] {
                        let mut e = filled(screen, rows);
                        e.start_selection(row, col);
                        let _ = e.advance(format!("\x1b[{}H{text}\x1b[?25l", row + 1).as_bytes());
                        e.extend_selection(row, col);
                        let case = format!("{screen:?} {rows:?} {row}:{col} {text}");
                        let want = Some(((row, col), (row, col)));
                        assert_eq!(e.snapshot(true).selection, want, "{case}");
                        ran += 1;
                    }
                }
            }
        }
    }
    assert_eq!(ran, 3 * 3 * ROWS * 2 * 3);
}

/// What the program and the user see of the terminal, without the selection and the view.
fn seen(e: &mut Emulator) -> String {
    e.scroll_to_bottom();
    let s = e.snapshot(true);
    let cursor = (s.cursor_row, s.cursor_col, s.cursor_visible);
    format!(
        "{:?} {:?} {cursor:?} {:?}",
        s.styled_lines,
        s.wrapped,
        e.tail(500)
    )
}

#[test]
fn keeps_the_output_the_same_with_and_without_a_press() {
    let parts: [&[u8]; 33] = [
        b"\r\n",
        b"abc",
        "\u{e9}\u{4e2d}e\u{301}\u{1f600}".as_bytes(),
        b"\xff\xe4",
        b"\xf0\x9f",
        b"\x1b]0;tiMTle\x07",
        b"\x1b]8;;http://aL\x1b\\k\x1b]8;;\x1b\\",
        b"\x1bPq#0MTLl\x1b\\",
        b"\x1b[6n",
        b"\x1b[c",
        b"\x1b[?2026h",
        b"\x1b[?2026l",
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b"\x1bM",
        b"\x1b[H",
        b"\x1b[2J",
        b"\x1b[3J",
        b"\x1b[2;3r",
        b"\x1b[r",
        b"\x1b[T",
        b"\x1b[2L",
        b"\x1b[M",
        b"\x1b[31;1m",
        b"\x1b[0m",
        b"\x1b[4;1H\n\n\n",
        b"all MTL llll",
        b"\x1bc",
        b"\x1b7",
        b"\x1b8",
        b"\x1b[K",
        b"\x1b[1",
        b"\x1b",
    ];
    let mut seed = 7u64;
    let mut random = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for case in 0..3000 {
        let limit = [0, 3, 100][random(3)];
        let count = 1 + random(8);
        let out: Vec<u8> = (0..count)
            .flat_map(|_| parts[random(parts.len())].to_vec())
            .collect();
        let (back, row) = (random(5), random(ROWS));
        let mut run = |press: bool, step: usize| {
            let mut e = Emulator::new(COLS as u16, ROWS as u16, limit);
            let _ = e.advance(b"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh");
            e.scroll_up(back);
            if press {
                e.start_selection(row, 1);
            }
            let mut replies = String::new();
            for chunk in out.chunks(step) {
                replies += &e.advance(chunk);
            }
            replies += &e.flush_sync();
            let view = (e.scrollback_offset(), e.snapshot(true).lines);
            (replies, seen(&mut e), view)
        };
        let (pressed, whole, bytes) = (run(true, 4096), run(false, 4096), run(false, 1));
        let shown = String::from_utf8_lossy(&out);
        assert_eq!(
            (&pressed.0, &pressed.1),
            (&whole.0, &whole.1),
            "case {case} {shown:?}"
        );
        // The view may depend on where a read ends, so it is compared with single bytes.
        assert_eq!(pressed, bytes, "case {case} {shown:?}");
    }
}
