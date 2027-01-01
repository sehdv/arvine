//! Holding the view on its lines while output arrives, fed through the real emulator.
// The sources are compiled into this test, which does not use all of them.
#![allow(dead_code)]

use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::Cell;
use arvine_pty::{render_ansi_spans, CellColor, PtyConfig, PtySession, ScreenSnapshot, StyledSpan};

#[path = "../src/emulator.rs"]
mod emulator;
use emulator::Emulator;

fn xterm256_to_rgb(idx: u8) -> (u8, u8, u8) {
    match render_ansi_spans(format!("\x1b[38;5;{idx}mx").as_bytes(), 2, 1)[0][0].fg {
        CellColor::Rgb(r, g, b) => (r, g, b),
        _ => (0, 0, 0),
    }
}

/// From here on a change of `pushed` says nothing about rows.
const LOST: u64 = 1 << 32;

fn lines(range: std::ops::Range<usize>) -> String {
    range.map(|i| format!("\r\nL{i}")).collect()
}

/// 10 columns, 4 rows, with `n` numbered lines behind the first one.
fn emu(history: usize, n: usize) -> Emulator {
    let mut e = Emulator::new(10, 4, history);
    let _ = e.advance(format!("top{}", lines(0..n)).as_bytes());
    e
}

fn shown(e: &Emulator) -> Vec<String> {
    e.snapshot(true).lines
}

#[derive(Clone, Copy, Debug)]
enum Feed {
    ByLine,
    Chunk,
    Sync,
}

fn feed(e: &mut Emulator, how: Feed, range: std::ops::Range<usize>) {
    match how {
        Feed::ByLine => {
            for i in range {
                let _ = e.advance(lines(i..i + 1).as_bytes());
            }
        }
        Feed::Chunk => {
            let _ = e.advance(lines(range).as_bytes());
        }
        Feed::Sync => {
            let _ = e.advance(b"\x1b[?2026h");
            let _ = e.advance(lines(range).as_bytes());
            let _ = e.advance(b"\x1b[?2026l");
        }
    }
}

const FEEDS: [Feed; 3] = [Feed::ByLine, Feed::Chunk, Feed::Sync];

#[test]
fn a_held_view_keeps_its_lines_from_the_bottom_too() {
    // (history limit, lines before, lines after): empty, part full and full history, and more
    // output than one slice or the screen takes.
    for (limit, before, after) in [
        (2000, 0, 30),
        (2000, 3, 1000),
        (2000, 50, 700),
        (20, 100, 15),
        (600, 2000, 500),
    ] {
        for how in FEEDS {
            let mut e = emu(limit, before);
            e.hold_view(true);
            let was = shown(&e);
            let start = e.pushed();
            feed(&mut e, how, before..before + after);
            let name = format!("{limit} {before} {after} {how:?}");
            // A screen that is not full yet fills first: those lines are pushed nowhere.
            let pushed = (before + after + 1).saturating_sub(4) - (before + 1).saturating_sub(4);
            assert_eq!(e.pushed() - start, pushed as u64, "{name}");
            assert_eq!(e.scrollback_offset(), pushed.min(limit), "{name}");
            if pushed <= limit && before >= 3 {
                assert_eq!(shown(&e), was, "{name}");
            }
        }
    }
}

#[test]
fn at_the_limit_the_view_stops_at_the_oldest_line() {
    for how in FEEDS {
        let mut e = emu(10, 100);
        e.hold_view(true);
        let start = e.pushed();
        feed(&mut e, how, 100..400);
        assert_eq!(e.scrollback_offset(), 10, "{how:?}");
        assert_eq!(shown(&e), ["L386", "L387", "L388", "L389"], "{how:?}");
        // Still held. One update longer than the whole history cannot be counted.
        let moved = e.pushed() - start;
        match how {
            Feed::Sync => assert!(moved >= LOST),
            _ => assert_eq!(moved, 300, "{how:?}"),
        }
        feed(&mut e, how, 400..405);
        assert_eq!(shown(&e)[0], "L391", "{how:?}");
    }
}

#[test]
fn a_held_view_can_start_scrolled_back() {
    let mut e = emu(500, 100);
    e.scroll_up(7);
    e.hold_view(true);
    let was = shown(&e);
    feed(&mut e, Feed::Chunk, 100..400);
    assert_eq!(shown(&e), was);
    assert_eq!(e.scrollback_offset(), 307);
}

type Act = fn(&mut Emulator);

#[test]
fn these_turn_the_hold_off() {
    let table: [(&str, Act); 12] = [
        ("hold_view(false)", |e| e.hold_view(false)),
        ("scroll_up", |e| e.scroll_up(1)),
        ("scroll_down", |e| e.scroll_down(1)),
        ("scroll_to_bottom", |e| e.scroll_to_bottom()),
        ("resize", |e| e.resize(12, 4)),
        ("clear history", |e| drop(e.advance(b"\x1b[3J"))),
        ("reset", |e| drop(e.advance(b"\x1bc"))),
        ("clear and redraw longer", |e| {
            let redraw = format!("\x1b[3J{}", lines(0..900));
            drop(e.advance(redraw.as_bytes()));
        }),
        ("reset and redraw longer", |e| {
            let redraw = format!("\x1bc{}", lines(0..90));
            drop(e.advance(redraw.as_bytes()));
        }),
        ("redraw in one synchronized update", |e| {
            let redraw = format!("\x1b[?2026h\x1b[3J{}\x1b[?2026l", lines(0..90));
            drop(e.advance(redraw.as_bytes()));
        }),
        ("enter the alternate screen", |e| {
            drop(e.advance(format!("{}\x1b[?1049happ", lines(0..9)).as_bytes()));
        }),
        ("flushed update that clears", |e| {
            drop(e.advance(b"\x1b[?2026h\x1b[3J"));
            drop(e.flush_sync());
        }),
    ];
    for (name, act) in table {
        let mut e = emu(2000, 60);
        e.hold_view(true);
        let start = e.pushed();
        act(&mut e);
        assert!(e.pushed() - start >= LOST, "{name}");
        // Off: the bottom is followed again and nothing is counted.
        let _ = e.advance(b"\x1b[?1049l");
        e.scroll_to_bottom();
        let (start, offset) = (e.pushed(), e.scrollback_offset());
        feed(&mut e, Feed::Chunk, 0..30);
        assert_eq!(
            (e.pushed(), e.scrollback_offset()),
            (start, offset),
            "{name}"
        );
        assert_clean(&e);
    }
}

#[test]
fn leaving_the_alternate_screen_turns_the_hold_off() {
    let mut e = emu(100, 20);
    let _ = e.advance(b"\x1b[?1049h");
    e.hold_view(true);
    let start = e.pushed();
    let _ = e.advance(b"a\r\nb\r\nc\r\nd\r\ne\r\nf");
    assert_eq!((e.pushed(), e.scrollback_offset()), (start, 0));
    let _ = e.advance(b"\x1b[?1049l");
    assert!(e.pushed() - start >= LOST);
    assert_eq!(e.term.grid().history_size(), 17);
}

#[test]
fn a_held_output_that_leaves_the_alternate_screen_trims_the_history() {
    let mut e = emu(5, 20);
    // A scrolled view gives the history spare room, which stays while the other screen is shown.
    e.scroll_up(2);
    let _ = e.advance(format!("{}\x1b[?1049h", lines(0..20)).as_bytes());
    e.hold_view(true);
    let _ = e.advance(b"\x1b[?1049l");
    assert_eq!(e.term.grid().history_size(), 5);
}

#[test]
fn entering_the_alternate_screen_keeps_it_and_the_primary_whole() {
    let out = format!("{}\x1b[?1049h\x1b[Hfull screen\x1b[2;3Hx", lines(60..70));
    let (mut held, mut plain) = (emu(30, 60), emu(30, 60));
    held.hold_view(true);
    for e in [&mut held, &mut plain] {
        let _ = e.advance(out.as_bytes());
    }
    assert_eq!(shown(&held), shown(&plain));
    for e in [&mut held, &mut plain] {
        assert_eq!(e.term.grid().history_size(), 0);
        let _ = e.advance(b"\x1b[?1049lZ");
    }
    assert_same(&held, &plain);
}

#[test]
fn what_keeps_the_hold() {
    let table: [(&str, Act); 4] = [
        ("same size", |e| e.resize(10, 4)),
        ("hold_view(true) again", |e| e.hold_view(true)),
        ("erase the screen", |e| {
            drop(e.advance(b"\x1b[H\x1b[J\x1b[4H"))
        }),
        ("scroll a region", |e| {
            drop(e.advance(b"\x1b[2;3r\x1b[3H\n\n\x1b[r\x1b[4H"))
        }),
    ];
    for (name, act) in table {
        let mut e = emu(2000, 60);
        e.hold_view(true);
        let start = e.pushed();
        act(&mut e);
        assert!(e.pushed() - start < LOST, "{name}");
        let offset = e.scrollback_offset();
        feed(&mut e, Feed::Chunk, 0..30);
        assert_eq!(e.scrollback_offset(), offset + 30, "{name}");
    }
}

#[test]
fn turning_the_hold_off_keeps_the_offset_and_any_new_hold_jumps() {
    let mut e = emu(100, 20);
    e.hold_view(true);
    let first = e.pushed();
    feed(&mut e, Feed::Chunk, 0..5);
    e.hold_view(false);
    assert_eq!(e.scrollback_offset(), 5);
    let off = e.pushed();
    assert!(off - first >= LOST);
    e.hold_view(false);
    assert_eq!(e.pushed(), off);
    // Read while off, then held: the lines in between were not counted.
    feed(&mut e, Feed::Chunk, 0..5);
    e.hold_view(true);
    assert!(e.pushed() - off >= LOST);
}

#[test]
fn without_a_history_there_is_nothing_to_hold() {
    let mut e = emu(0, 20);
    e.hold_view(true);
    feed(&mut e, Feed::Chunk, 0..2000);
    assert_eq!((e.pushed(), e.scrollback_offset()), (0, 0));
    assert_eq!(e.term.grid().history_size(), 0);
}

#[test]
fn replies_come_once_and_in_order_across_slices() {
    let mut e = emu(100, 0);
    e.hold_view(true);
    let out = format!("\x1b[H\x1b[6n{}\x1b[H\x1b[2;1H\x1b[6n", "x".repeat(3000));
    assert_eq!(e.advance(out.as_bytes()), "\x1b[1;1R\x1b[2;1R");
}

/// History and screen, oldest first, one entry per row.
fn all_rows(e: &Emulator) -> Vec<String> {
    let grid = e.term.grid();
    (grid.topmost_line().0..=grid.bottommost_line().0)
        .map(|line| {
            let row = &grid[alacritty_terminal::index::Line(line)];
            row.into_iter()
                .map(|cell| {
                    let marks: String = cell.zerowidth().into_iter().flatten().collect();
                    format!("{}{marks}", cell.c)
                })
                .collect()
        })
        .collect()
}

fn assert_clean(e: &Emulator) {
    let nul = all_rows(e).iter().any(|row| row.contains('\0'));
    assert!(!nul, "a mark stayed in the text");
}

fn assert_same(a: &Emulator, b: &Emulator) {
    let (x, y) = (all_rows(a), all_rows(b));
    let at = x.iter().zip(&y).position(|(l, r)| l != r);
    assert!(
        x == y,
        "rows {} {} first differ at {at:?}: {:?} {:?}",
        x.len(),
        y.len(),
        at.map(|i| &x[i]),
        at.map(|i| &y[i])
    );
    assert_eq!(a.term.grid().history_size(), b.term.grid().history_size());
    assert_eq!(a.term.grid().cursor, b.term.grid().cursor);
}

/// Every cell of history and screen with all it carries.
fn cells(e: &Emulator) -> Vec<Vec<Cell>> {
    let grid = e.term.grid();
    (grid.topmost_line().0..=grid.bottommost_line().0)
        .map(|line| grid[Line(line)].into_iter().cloned().collect())
        .collect()
}

#[test]
fn slices_that_cut_anywhere_change_nothing_but_the_view() {
    let script = concat!(
        "\x1b7\x1b[31;44mred\x1b[0m 中e\u{301}文\r\n\x1b]8;;http://a\x07link\x1b]8;;\x07\x1b[6n",
        "\x1b[2;3r\x1b[3H\n\n\x1b[r\x1b[4H\x1b[?2026hsync\r\n\r\nupdate\x1b[?2026l\x1b[?2026h+",
        "\x1b[?2026l\x1b[2J\x1b[4H中\r\n\x1b[?1049h\x1b[Halt\x1b7\x1b[2;2H\x1b[6n\x1b[?1049l",
        "back\r\n\x1b[?1049h\x1b[2;5Hstay\x1b7\x1b[4;4H\x1b[c",
    );
    let after = "\x1b8A\x1b[?1049l\x1b8B\r\n\x1b[6n";
    let mut ran = 0;
    for before in [0, 30] {
        // The end of the first slice falls on every byte of the script.
        for at in 0..=script.len() {
            let out = format!("{}{script}", "p".repeat(1000 - at));
            let (mut held, mut plain) = (emu(100, before), emu(100, before));
            held.hold_view(true);
            for part in [out.as_str(), after] {
                let replies = held.advance(part.as_bytes());
                assert_eq!(replies, plain.advance(part.as_bytes()), "{before} {at}");
                assert_eq!(held.alternate_screen(), plain.alternate_screen());
                assert!(cells(&held) == cells(&plain), "cells differ: {before} {at}");
                assert_eq!(held.term.grid().cursor, plain.term.grid().cursor);
                assert_eq!(
                    held.term.grid().saved_cursor,
                    plain.term.grid().saved_cursor
                );
                assert_clean(&held);
            }
            ran += 1;
        }
    }
    assert_eq!(ran, 2 * (script.len() + 1));
    assert!(script.len() > 200 && script.len() < 1000);
}

#[test]
fn appended_lines_are_counted_and_the_view_follows_for_every_size() {
    let mut ran = 0;
    for limit in [1, 2, 5, 999, 1000, 1001, 1002, 4000, usize::MAX] {
        for history in [0, 1, 700, 4007] {
            for burst in [1, 999, 1000, 1001, 2100] {
                for back in [0, 1] {
                    let mut e = emu(limit, history + 3);
                    e.scroll_up(back);
                    let back = e.scrollback_offset();
                    e.hold_view(true);
                    let was = shown(&e);
                    let start = e.pushed();
                    feed(&mut e, Feed::Chunk, 0..burst);
                    let name = format!("limit {limit} history {history} burst {burst} back {back}");
                    assert_eq!(e.pushed() - start, burst as u64, "{name}");
                    let want = back.saturating_add(burst).min(limit);
                    assert_eq!(e.scrollback_offset(), want, "{name}");
                    if back + burst <= limit {
                        assert_eq!(shown(&e), was, "{name}");
                    }
                    assert_clean(&e);
                    ran += 1;
                }
            }
        }
    }
    assert_eq!(ran, 9 * 4 * 5 * 2);
}

#[test]
fn one_line_per_byte_is_still_counted() {
    for history in [0, 1, 50, 3999] {
        for n in [999, 1000, 1001, 2000, 2500] {
            let mut e = emu(4000, history + 3);
            e.hold_view(true);
            let start = e.pushed();
            let _ = e.advance("\n".repeat(n).as_bytes());
            assert_eq!(e.pushed() - start, n as u64, "{history} {n}");
            assert_eq!(e.scrollback_offset(), n.min(4000), "{history} {n}");
        }
    }
    // A long line without a break wraps into many rows.
    let mut e = emu(4000, 30);
    e.hold_view(true);
    let start = e.pushed();
    let _ = e.advance(format!("\r\n{}", "y".repeat(30_000)).as_bytes());
    assert_eq!(e.pushed() - start, 3000);
    assert_eq!(e.scrollback_offset(), 3000);
}

#[test]
fn after_a_burst_past_the_count_the_view_is_at_the_oldest_line_and_held() {
    // 65535 repeats on 10 columns are over 6000 rows from 9 bytes: more than any limit here.
    let burst = "\r\nx\x1b[65535b";
    for limit in [20, 500, 4000] {
        for history in [0, 1, 100, 3500, 5000] {
            for sync in [false, true] {
                let mut e = emu(limit, history + 3);
                e.hold_view(true);
                let start = e.pushed();
                if sync {
                    let _ = e.advance(b"\x1b[?2026h");
                    let _ = e.advance(burst.as_bytes());
                    let _ = e.flush_sync();
                } else {
                    let _ = e.advance(burst.as_bytes());
                }
                let name = format!("{limit} {history} {sync}");
                assert!(e.pushed() - start >= LOST, "{name}");
                assert_eq!(e.term.grid().history_size(), limit, "{name}");
                assert_eq!(e.scrollback_offset(), limit, "{name}");
                let next = e.pushed();
                feed(&mut e, Feed::Chunk, 0..7);
                assert_eq!(e.pushed() - next, 7, "{name}: still held");
                assert_clean(&e);
            }
        }
    }
}

#[test]
fn no_mark_is_left_after_clears_and_resizes() {
    let clears = [
        "\x1b[3J",
        "\x1bc",
        "\x1b[2J",
        "\x1b[?1049h\x1bc",
        "\x1b[?1049h",
    ];
    for clear in clears {
        for limit in [3, 50, 2000] {
            let mut e = emu(limit, 40);
            for round in 0..4 {
                e.hold_view(true);
                let _ = e.advance(format!("{}{clear}", lines(0..5 * round)).as_bytes());
                let _ = e.advance(b"\x1b[?1049l");
                e.hold_view(true);
                feed(&mut e, Feed::Chunk, 0..3 + round);
                e.resize(if round % 2 == 0 { 3 } else { 10 }, 4 + round as u16);
                feed(&mut e, Feed::ByLine, 0..60);
                assert_clean(&e);
            }
        }
    }
}

/// Next pseudo-random number below `n`.
fn pick(seed: &mut u64, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 16) as usize % n
}

fn random_output(seed: &mut u64, tag: &mut usize) -> String {
    let (a, b) = (pick(seed, 12) + 1, pick(seed, 30) + 1);
    match pick(seed, 14) {
        0 => format!("\x1b[{a};{b}H"),
        1 => format!("\x1b[{}{}", a % 4, ["J", "K"][b % 2]),
        2 => format!("\x1b[{a};{}r", a + b),
        3 => format!("\x1b[{a}{}", ["S", "T", "L", "M"][b % 4]),
        4 => ["\x1b[?1049h", "\x1b[?1049l", "\x1b[?1049l"][b % 3].to_string(),
        5 => ["\x1b7", "\x1b8", "\x1b[r", "\x1bc"][b % 4].to_string(),
        6 => ["\x1b[?2026h", "\x1b[?2026l"][b % 2].to_string(),
        7 => "\r\n".repeat(b * a * a),
        8 => format!("x\x1b[{}b", b * a * 40),
        9 => "中e\u{301}文".repeat(b),
        _ => (0..b * a)
            .map(|_| {
                *tag += 1;
                format!("t{tag}\r\n")
            })
            .collect(),
    }
}

#[test]
fn random_output_is_the_same_held_or_not_and_rows_are_never_misplaced() {
    for program in 1..=60u64 {
        let seed = &mut program.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let limit = [5, 40, 1200][pick(seed, 3)];
        let mut held = Emulator::new(20, 6, limit);
        let mut plain = Emulator::new(20, 6, limit);
        let mut tag = 0;
        held.hold_view(true);
        for step in 0..40 {
            if pick(seed, 12) == 0 {
                let (cols, rows) = (pick(seed, 30) as u16 + 2, pick(seed, 9) as u16 + 1);
                held.resize(cols, rows);
                plain.resize(cols, rows);
            }
            // Held most of the time; a jump of `pushed` needs no tracking.
            let on = pick(seed, 8) != 0;
            held.hold_view(on);
            let out: String = (0..=pick(seed, 4))
                .map(|_| random_output(seed, &mut tag))
                .collect();
            let (before, start) = (all_rows(&held), held.pushed());
            let history = held.term.grid().history_size();
            // Read cuts fall anywhere, also inside a sequence or a char.
            let cut = pick(seed, out.len() + 1);
            let mut replies = held.advance(&out.as_bytes()[..cut]);
            replies += &held.advance(&out.as_bytes()[cut..]);
            assert_eq!(
                replies,
                plain.advance(out.as_bytes()),
                "program {program} step {step}"
            );
            let name = format!("program {program} step {step}");
            assert_same(&held, &plain);
            assert_clean(&held);
            assert!(
                held.scrollback_offset() <= held.term.grid().history_size(),
                "{name}"
            );
            assert!(held.term.grid().history_size() <= limit, "{name}");
            let moved = held.pushed() - start;
            if !on {
                assert_eq!(moved, 0, "{name}");
            } else if moved < LOST {
                // A history row does not change: it is `moved` rows further up, or dropped.
                let now = all_rows(&held);
                for (index, row) in before.iter().take(history).enumerate() {
                    let up = before.len() - 1 - index + moved as usize;
                    if up < now.len() {
                        assert_eq!(&now[now.len() - 1 - up], row, "{name}");
                    }
                }
            }
        }
    }
}

/// Waits until the output has arrived and nothing has changed for a while.
fn settle(s: &PtySession, last: &str) {
    let end = Instant::now() + Duration::from_secs(30);
    let mut seen = (s.generation(), Instant::now());
    while Instant::now() < end {
        if s.generation() != seen.0 {
            seen = (s.generation(), Instant::now());
        }
        let arrived = s.tail(10).iter().any(|line| line.contains(last));
        if arrived && seen.1.elapsed() > Duration::from_secs(1) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("no {last:?} in {:?}", s.tail(10));
}

#[test]
fn a_session_holds_its_view_and_counts_pushed_lines() {
    // The child waits for a line, so the hold starts before any row arrives.
    let (program, args): (_, &[&str]) = if cfg!(windows) {
        let script = "set /p x= & for /L %i in (100,1,300) do @echo row%i;";
        ("cmd.exe", &["/d", "/k", script])
    } else {
        let script =
            "read x; i=100; while [ $i -le 300 ]; do echo \"row$i;\"; i=$((i+1)); done; sleep 30";
        ("sh", &["-c", script])
    };
    let s = PtySession::spawn(PtyConfig {
        program: Some(program.to_string()),
        args: args.iter().map(|a| a.to_string()).collect(),
        rows: 10,
        ..Default::default()
    })
    .unwrap();
    s.hold_view(true);
    let start = s.find("row").pushed;
    s.write_input(b"\r").unwrap();
    settle(&s, "row300;");

    let held = s.find("row").pushed;
    assert!(held - start >= 190 && held - start < LOST, "{start} {held}");
    assert!(s.scrollback_offset() >= 190);
    s.scroll_to_bottom();
    assert!(s.find("row").pushed - held >= LOST);

    // At the bottom already, the call still ends the hold.
    s.hold_view(true);
    let again = s.find("row").pushed;
    s.scroll_to_bottom();
    assert!(s.find("row").pushed - again >= LOST);
}
