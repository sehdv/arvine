//! Prompt marks and a held view in one emulator: held output goes through the marks, a jump or a
//! resize ends the hold, and the hold leaves no trace on a marked cell.
// The sources are compiled into this test, which does not use all of them.
#![allow(dead_code)]

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Cell;
use arvine_pty::{render_ansi_spans, CellColor, ScreenSnapshot, StyledSpan};

#[path = "../src/emulator.rs"]
mod emulator;
use emulator::Emulator;

fn xterm256_to_rgb(idx: u8) -> (u8, u8, u8) {
    match render_ansi_spans(format!("\x1b[38;5;{idx}mx").as_bytes(), 2, 1)[0][0].fg {
        CellColor::Rgb(r, g, b) => (r, g, b),
        _ => (0, 0, 0),
    }
}

const A: &str = "\x1b]133;A\x07";
/// What a console sends again after a resize, without the shell's mark.
const REPAINT: &str = "\x1b[?25l\x1b[H$ \x1b[K\x1b[?25h";

fn feed(e: &mut Emulator, output: &str) {
    let _ = e.advance(output.as_bytes());
}

fn emu(cols: u16, rows: u16, history: usize, output: &str) -> Emulator {
    let mut e = Emulator::new(cols, rows, history);
    feed(&mut e, output);
    e
}

/// A prompt "P<n>>" with its mark, and its line end.
fn prompt(n: usize) -> String {
    format!("{A}P{n}>\r\n")
}

fn lines(n: usize) -> String {
    (0..n).map(|i| format!("L{i}\r\n")).collect()
}

/// The first row of every marked prompt, oldest first. Pushes the whole screen into the history
/// first, where "previous" walks all of it.
fn marked(e: &mut Emulator) -> Vec<String> {
    let rows = e.snapshot(true).rows.into();
    feed(
        e,
        &format!("\x1b[?1049l\x1b[r\x1b[999;1H{}", "\n".repeat(rows)),
    );
    e.scroll_to_bottom();
    let mut out = Vec::new();
    while e.previous_prompt() {
        out.push(e.snapshot(true).lines[0].clone());
    }
    out.reverse();
    out
}

fn assert_no_nul(e: &Emulator, name: &str) {
    let grid = e.term.grid();
    for line in grid.topmost_line().0..=grid.bottommost_line().0 {
        for column in 0..grid.columns() {
            let cell = &grid[Line(line)][Column(column)];
            let nul = cell.c == '\0' || cell.zerowidth().is_some_and(|z| z.contains(&'\0'));
            assert!(!nul, "{name}: NUL at {line}/{column}");
        }
    }
}

/// The mark and the first char of its prompt, as written and as the row then reads.
type Cut = (&'static str, &'static str);

#[test]
fn held_output_marks_a_prompt_cut_at_any_byte_by_a_slice_border() {
    const CUTS: [Cut; 4] = [
        ("\x1b]133;A\x07", "P"),
        ("\x1b]133;A\x1b\\", "P"),
        ("\x1b]133;A;cl=m;aid=7\x07", "P"),
        ("\x1b]133;A\x07", "漢"),
    ];
    let before = format!("{}{}", prompt(0), lines(6));
    for (mark, first) in CUTS {
        let cut = format!("{mark}{first}");
        // The emulator feeds held output 1000 bytes at a time.
        for border in [1000, 3000] {
            for at in 0..=cut.len() {
                let name = format!("{cut:?} border {border} cut {at}");
                let mut held = prompt(1);
                let room = border - at - held.len();
                held += &"f\r\n".repeat(room / 3);
                held += &"\r".repeat(room % 3);
                assert_eq!(held.len() + at, border, "{name}");
                held += &format!("{cut}2>\x1b[6n\r\n{}{}", lines(3), prompt(3));
                held += &lines(400);

                let mut plain = emu(20, 4, 5000, &before);
                let mut e = emu(20, 4, 5000, &before);
                e.hold_view(true);
                let start = e.pushed();
                let replies = e.advance(held.as_bytes());
                assert_eq!(replies, plain.advance(held.as_bytes()), "{name}");
                assert!(e.pushed_since(start).is_some(), "{name}: hold ended");
                assert_no_nul(&e, &name);
                assert_eq!(e.tail(usize::MAX), plain.tail(usize::MAX), "{name}");
                let cut_prompt = format!("{first}2>");
                let want = ["P0>", "P1>", cut_prompt.as_str(), "P3>"];
                assert_eq!(marked(&mut plain), want, "{name}: unheld");
                assert_eq!(marked(&mut e), want, "{name}");
            }
        }
    }
}

/// History limit, what is fed while held, and whether the prompt's row outlives it.
type Newest = (usize, Vec<String>, bool);

#[test]
fn a_prompt_on_the_newest_history_row_keeps_its_mark() {
    let cases: [Newest; 7] = [
        (100, vec![format!("\r\n{}", lines(10))], true),
        (100, vec!["x".into(), "\r\ny".into(), "\r\nz".into()], true),
        (100, vec![lines(1500)], false),
        (3, vec![lines(20)], false),
        (100, vec!["\x1b[3J".into()], false),
        (100, vec!["\x1bc".into()], false),
        (100, vec!["\x1b[?1049happ\r\n\r\n".into()], true),
    ];
    for first in ["P", "漢"] {
        let text = format!("{first}0>");
        for (history, output, stays) in &cases {
            // Over 100 lines of output push the row out of a history of 100.
            let name = format!("{first} {history} {:?}", output.first().map(|o| o.len()));
            let before = format!("a\r\n{A}{text}\r\nb\r\nc\r\nd\r\ne");
            let mut plain = emu(20, 4, *history, &before);
            let mut e = emu(20, 4, *history, &before);
            e.scroll_up(1);
            assert_eq!(e.snapshot(true).lines[0], text, "{name}: setup");
            e.scroll_to_bottom();
            e.hold_view(true);
            for chunk in output {
                feed(&mut e, chunk);
                feed(&mut plain, chunk);
                assert_no_nul(&e, &name);
            }
            assert_eq!(e.tail(usize::MAX), plain.tail(usize::MAX), "{name}");
            let want = if *stays {
                vec![text.clone()]
            } else {
                Vec::new()
            };
            assert_eq!(marked(&mut plain), want, "{name}: unheld");
            assert_eq!(marked(&mut e), want, "{name}");
        }
    }
}

/// Output before, lines scrolled back, whether to go to the next prompt, and whether one is there.
type Jump = (String, usize, bool, bool);

#[test]
fn a_jump_ends_the_hold_found_or_not() {
    let with = format!("{}{}{}{}", prompt(0), lines(10), prompt(1), lines(10));
    let cases: [Jump; 4] = [
        (with.clone(), 0, false, true),
        (lines(20), 0, false, false),
        (with, usize::MAX, true, true),
        (lines(20), 2, true, false),
    ];
    for (before, back, next, found) in cases {
        let name = format!("back {back} next {next} found {found}");
        let mut e = emu(20, 4, 100, &before);
        e.scroll_up(back);
        e.hold_view(true);
        let start = e.pushed();
        let got = if next {
            e.next_prompt()
        } else {
            e.previous_prompt()
        };
        assert_eq!(got, found, "{name}");
        assert_eq!(e.pushed_since(start), None, "{name}");
        let (offset, shown) = (e.scrollback_offset(), e.snapshot(true).lines);
        feed(&mut e, &lines(3));
        if offset == 0 {
            // A hold would have kept the old lines in view.
            assert_eq!(e.scrollback_offset(), 0, "{name}");
        } else {
            assert_eq!(e.snapshot(true).lines, shown, "{name}");
        }
    }
}

/// Resized on the alternate screen, the new width, and the prompts left after a repaint.
type Resize = (bool, u16, &'static [&'static str]);

#[test]
fn a_resize_ends_the_hold_and_the_marks_hear_of_the_primary_screen_only() {
    let cases: [Resize; 3] = [
        (false, 30, &["P0>", "$"]),
        (true, 30, &["P0>"]),
        // No new size: nothing was resized, so the hold stays and no repaint is expected.
        (false, 20, &["P0>"]),
    ];
    for (alternate, cols, want) in cases {
        let name = format!("alternate {alternate} cols {cols}");
        // "P0>" is in the history, the second prompt in the first screen row.
        let before = format!("{}{A}$ \r\n\r\n\x1b[H", prompt(0) + "\r\n\r\n");
        let mut e = emu(20, 3, 100, &before);
        e.scroll_up(usize::MAX);
        assert_eq!(e.snapshot(true).lines[0], "P0>", "{name}: setup");
        e.scroll_to_bottom();
        assert_eq!(e.snapshot(true).lines[0], "$", "{name}: setup");
        if alternate {
            feed(&mut e, "\x1b[?1049h");
        }
        e.hold_view(true);
        let start = e.pushed();
        e.resize(cols, 3);
        assert_eq!(e.pushed_since(start).is_some(), cols == 20, "{name}");
        assert_no_nul(&e, &name);
        if alternate {
            feed(&mut e, "\x1b[?1049l");
        }
        feed(&mut e, REPAINT);
        assert_eq!(marked(&mut e), want, "{name}");
    }
}

#[test]
fn a_synchronized_update_held_over_slices_reads_and_marks_as_unheld() {
    let before = format!("{}{}", prompt(0), lines(6));
    let update = format!(
        "{}\x1b[?2026h{}{}{}",
        lines(400),
        lines(200),
        prompt(1),
        lines(200)
    );
    for flush in [false, true] {
        let run = |held: bool| {
            let mut e = emu(20, 4, 5000, &before);
            e.hold_view(held);
            let start = e.pushed();
            feed(&mut e, &update);
            assert!(e.sync_deadline().is_some(), "{flush} {held}");
            if flush {
                let _ = e.flush_sync();
            } else {
                feed(&mut e, "\x1b[?2026l");
            }
            feed(&mut e, &(prompt(2) + &lines(5)));
            assert_eq!(e.pushed_since(start).is_some(), held, "{flush} {held}");
            assert_no_nul(&e, "sync");
            (e.tail(usize::MAX), marked(&mut e))
        };
        let (text, marks) = run(true);
        assert_eq!((&text, &marks), (&run(false).0, &run(false).1), "{flush}");
        // The mark inside the update is dropped, held or not.
        assert_eq!(marks, ["P0>", "P2>"], "{flush}");
    }
}

/// Every cell of history and screen: text, wrapping and the tags of the marks.
fn cells(e: &Emulator) -> Vec<Vec<Cell>> {
    let grid = e.term.grid();
    (grid.topmost_line().0..=grid.bottommost_line().0)
        .map(|line| {
            (0..grid.columns())
                .map(|column| grid[Line(line)][Column(column)].clone())
                .collect()
        })
        .collect()
}

/// Feeds both, the second one held, and demands the same replies and cells. True when the chunk
/// was long enough to be sliced and the hold lived through it.
fn feed_alike(plain: &mut Emulator, held: &mut Emulator, chunk: &[u8], name: &str) -> bool {
    held.hold_view(true);
    let start = held.pushed();
    assert_eq!(held.advance(chunk), plain.advance(chunk), "{name}: replies");
    assert_no_nul(held, name);
    assert_eq!(held.alternate_screen(), plain.alternate_screen(), "{name}");
    let (got, want) = (cells(held), cells(plain));
    assert_eq!(got.len(), want.len(), "{name}: rows");
    for (row, (got, want)) in got.iter().zip(&want).enumerate() {
        assert_eq!(got, want, "{name}: row {row}");
    }
    chunk.len() > 1000 && held.pushed_since(start).is_some()
}

/// Next pseudo-random number below `n`.
fn pick(seed: &mut u64, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 16) as usize % n
}

/// Output of a shell and its programs: marks whole and broken, text, moves, scrolls, clears,
/// screen switches, synchronized updates and queries.
fn program(seed: &mut u64, tokens: usize, rare: bool) -> String {
    const COMMON: [&str; 16] = [
        A,
        "\x1b]133;A\x1b\\",
        "\x1b]133;A;k=i\x07",
        "\x1b]133;B\x07",
        "\x1b]133;A",
        "P>",
        "漢",
        "e\u{301}",
        "text ",
        "\r\n",
        "\n",
        "\r",
        "\x1b[31m",
        "\x1b[6n",
        "\x1b[2;3H",
        "\x1b[K",
    ];
    const RARE: [&str; 12] = [
        "\x1b[2J",
        "\x1b[3J",
        "\x1bc",
        "\x1b[?1049h",
        "\x1b[?1049l",
        "\x1b[?2026h",
        "\x1b[?2026l",
        "\x1b[3S",
        "\x1b[2T",
        "\x1b[2;4r",
        "\x1b[r",
        "\x1b[9b",
    ];
    (0..tokens)
        .map(|_| match pick(seed, 40) {
            0 if rare => RARE[pick(seed, RARE.len())].to_string(),
            1 => "\r\n".repeat(pick(seed, 60)),
            _ => COMMON[pick(seed, COMMON.len())].to_string(),
        })
        .collect()
}

#[test]
fn random_output_in_slices_leaves_the_same_cells_and_marks_as_unheld() {
    let (mut sliced, mut prompts) = (0, 0);
    for number in 1..=600u64 {
        let seed = &mut number.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let history = [1, 7, 300, 5000][pick(seed, 4)];
        let cols = [2, 7, 20][pick(seed, 3)];
        let rows = [1, 4, 9][pick(seed, 3)];
        let mut plain = Emulator::new(cols, rows, history);
        let mut held = Emulator::new(cols, rows, history);
        // Without rare tokens the hold lives through long chunks.
        let output = program(seed, 900, number % 2 == 0).into_bytes();
        let mut rest = &output[..];
        let mut step = 0;
        while !rest.is_empty() {
            let (chunk, next) = rest.split_at((1 + pick(seed, 3500)).min(rest.len()));
            let name = format!("program {number} step {step}");
            sliced += usize::from(feed_alike(&mut plain, &mut held, chunk, &name));
            (rest, step) = (next, step + 1);
        }
        let want = marked(&mut plain);
        assert_eq!(marked(&mut held), want, "program {number}");
        prompts += want.len();
    }
    assert!(sliced > 300 && prompts > 1000, "{sliced} {prompts}");
}

#[test]
fn random_resizes_and_repaints_while_held_mark_as_unheld() {
    let mut prompts = 0;
    for number in 1..=600u64 {
        let seed = &mut number.wrapping_mul(0xD6E8_FEB8_6659_FD93);
        let history = [1, 7, 300][pick(seed, 3)];
        let mut plain = Emulator::new(12, 4, history);
        let mut held = Emulator::new(12, 4, history);
        for step in 0..60 {
            let name = format!("program {number} step {step}");
            let chunk = match pick(seed, 8) {
                0 => {
                    let size = (1 + pick(seed, 20) as u16, 1 + pick(seed, 8) as u16);
                    held.hold_view(true);
                    plain.resize(size.0, size.1);
                    held.resize(size.0, size.1);
                    continue;
                }
                1 => {
                    plain.typed();
                    held.typed();
                    continue;
                }
                // A console writes its screen again, without the marks.
                2 => {
                    let screen = plain.snapshot(true).lines.join("\x1b[K\r\n");
                    format!("\x1b[?25l\x1b[H{screen}\x1b[K\x1b[?25h")
                }
                _ => {
                    let tokens = 1 + pick(seed, 12);
                    program(seed, tokens, true)
                }
            };
            // No longer than a slice: see the shortcut at the slice loop.
            let chunk = &chunk.as_bytes()[..chunk.len().min(1000)];
            feed_alike(&mut plain, &mut held, chunk, &name);
        }
        let want = marked(&mut plain);
        assert_eq!(marked(&mut held), want, "program {number}");
        prompts += want.len();
    }
    assert!(prompts > 300, "{prompts}");
}

#[test]
fn sequences_around_a_mark_cut_by_a_slice_border_read_as_unheld() {
    let sequences = [
        format!("{A}\x1b[31;1m\x1b]0;title\x07P"),
        format!("\x1b[?2026h{A}P>\x1b[?2026l{A}Q"),
        format!("\x1b[?2026h\r\n\x1b[?2026l{A}P"),
        format!("{A}\x1b[?2026hP\x1b[?2026l"),
        format!("{A}\x1b[?1049happ\x1b[?1049lP"),
        format!("\x1b]133;A\x1b{A}P"),
        format!("{A}e\u{301}"),
        format!("abcdefghijklmnopqrs{A}漢"),
    ];
    let mut cases = 0;
    for sequence in &sequences {
        for at in 0..=sequence.len() {
            let name = format!("{sequence:?} cut {at}");
            let mut plain = emu(20, 4, 5000, &lines(6));
            let mut held = emu(20, 4, 5000, &lines(6));
            let pad = 1000 - at;
            let output = format!(
                "{}{}{sequence}>\r\n{}",
                "f\r\n".repeat(pad / 3),
                "\r".repeat(pad % 3),
                lines(300)
            );
            feed_alike(&mut plain, &mut held, output.as_bytes(), &name);
            assert_eq!(marked(&mut held), marked(&mut plain), "{name}");
            cases += 1;
        }
    }
    let bytes: usize = sequences.iter().map(String::len).sum();
    assert_eq!(cases, bytes + sequences.len());
}

/// What is shown when the jump is made: output fed after the hold began.
type Screen = (&'static str, &'static str);

#[test]
fn a_jump_on_any_screen_ends_the_hold_once_and_no_other_time() {
    let screens: [Screen; 3] = [
        ("primary", ""),
        ("alternate", "\x1b[?1049h"),
        ("synchronized", "\x1b[?2026hlater"),
    ];
    for (screen, output) in screens {
        for next in [false, true] {
            let name = format!("{screen} next {next}");
            let mut e = emu(20, 4, 100, &format!("{}{}", prompt(0), lines(10)));
            // The screen switch ends a hold, so the hold starts after it.
            feed(&mut e, output);
            let jump = |e: &mut Emulator| {
                if next {
                    e.next_prompt()
                } else {
                    e.previous_prompt()
                }
            };
            // Without a hold a jump says nothing about rows.
            let start = e.pushed();
            jump(&mut e);
            assert_eq!(e.pushed(), start, "{name}");
            e.scroll_to_bottom();
            e.hold_view(true);
            let start = e.pushed();
            jump(&mut e);
            assert_eq!(e.pushed_since(start), None, "{name}");
            let ended = e.pushed();
            jump(&mut e);
            assert_eq!(e.pushed(), ended, "{name}");
        }
    }
}

/// History limit and lines that arrive at once while held, more than one slice can count.
type Long = (usize, usize);

#[test]
fn held_output_longer_than_a_slice_counts_every_line_and_keeps_its_marks() {
    let cases: [Long; 3] = [(3000, 4000), (100, 1500), (1, 2500)];
    for (history, n) in cases {
        let name = format!("{history} {n}");
        let before = prompt(0) + &lines(10);
        let held = lines(n - 3) + &prompt(1) + &lines(2);
        let mut plain = emu(20, 4, history, &before);
        let mut e = emu(20, 4, history, &before);
        e.hold_view(true);
        let start = e.pushed();
        feed(&mut e, &held);
        feed(&mut plain, &held);
        // Each line end below a full screen moves one line into the history.
        assert_eq!(e.pushed_since(start), Some(n), "{name}");
        assert_eq!(
            e.scrollback_offset(),
            history.min(e.tail(usize::MAX).len() - 3),
            "{name}"
        );
        assert_eq!(cells(&e), cells(&plain), "{name}");
        assert_eq!(marked(&mut e), marked(&mut plain), "{name}");
    }
}
