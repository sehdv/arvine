//! Showing a match found while the view was held, after more output has arrived.
// The sources are compiled into this test, which does not use all of them.
#![allow(dead_code)]

use std::time::{Duration, Instant};

use arvine_pty::{
    find_in_snapshot, render_ansi_spans, CellColor, Found, Match, Piece, PtyConfig, PtySession,
    ScreenSnapshot, StyledSpan,
};

#[path = "../src/emulator.rs"]
mod emulator;
#[path = "../src/find.rs"]
mod find;
use emulator::Emulator;

fn xterm256_to_rgb(idx: u8) -> (u8, u8, u8) {
    match render_ansi_spans(format!("\x1b[38;5;{idx}mx").as_bytes(), 2, 1)[0][0].fg {
        CellColor::Rgb(r, g, b) => (r, g, b),
        _ => (0, 0, 0),
    }
}

const ROWS: usize = 6;

fn lines(range: std::ops::Range<usize>) -> String {
    range.map(|i| format!("\r\nL{i};")).collect()
}

/// 12 columns, held, with the lines L1; to L`n`; behind the first one.
fn held(limit: usize, n: usize) -> Emulator {
    let mut e = Emulator::new(12, ROWS as u16, limit);
    let _ = e.advance(format!("L0;{}", lines(1..n + 1)).as_bytes());
    e.hold_view(true);
    e
}

/// The row of `tag` counted from the last one, and the `pushed` it was found at.
fn found(e: &Emulator, tag: &str) -> (usize, u64) {
    let found = find::search(&find::rows(e), tag);
    assert_eq!(found.matches.len(), 1, "{tag}");
    (found.matches[0].pieces[0].row, e.pushed())
}

fn state(e: &Emulator) -> (Vec<String>, usize, u64) {
    (e.snapshot(true).lines, e.scrollback_offset(), e.pushed())
}

#[test]
fn the_hit_is_shown_however_many_lines_came_since() {
    let mut shown = 0;
    let mut gone = 0;
    // Part full, full, and a history that holds all of it.
    for (limit, before) in [(5000_usize, 100_usize), (100, 400), (40, 25), (3500, 3500)] {
        // A line at the bottom, on the screen, just above it, and the oldest one.
        let oldest = before.saturating_sub(limit + ROWS - 1);
        for target in [before, before - 3, before - ROWS, oldest] {
            for more in [0, 1, 30, 3000] {
                let mut e = held(limit, before);
                let tag = format!("L{target};");
                let (row, pushed) = found(&e, &tag);
                let _ = e.advance(lines(before + 1..before + 1 + more).as_bytes());
                let name = format!("limit {limit} before {before} target {target} more {more}");
                let was = state(&e);
                // Rows are counted from the last one, so the oldest row kept is this far up.
                let there = before + more - target < ROWS + (before + more + 1 - ROWS).min(limit);
                assert_eq!(find::show_found(&mut e, row, pushed), there, "{name}");
                if !there {
                    assert_eq!(state(&e), was, "{name}");
                    gone += 1;
                    continue;
                }
                assert!(e.snapshot(true).lines.contains(&tag), "{name}");
                assert_eq!(e.pushed(), was.2, "{name}: the hold stays on");
                // Still held, and the same search result still places the row.
                let view = e.snapshot(true).lines;
                let _ = e.advance(lines(0..1).as_bytes());
                if e.scrollback_offset() < limit {
                    assert_eq!(e.snapshot(true).lines, view, "{name}");
                    assert!(find::show_found(&mut e, row, pushed), "{name}");
                    assert_eq!(e.snapshot(true).lines, view, "{name}");
                }
                shown += 1;
            }
        }
    }
    assert_eq!(shown + gone, 4 * 4 * 4);
    assert!(shown >= 30 && gone >= 8, "{shown} {gone}");
}

type Act = fn(&mut Emulator);

#[test]
fn a_hit_that_cannot_be_placed_changes_nothing() {
    let table: [(&str, Act); 8] = [
        ("clear history", |e| drop(e.advance(b"\x1b[3J"))),
        ("clear and redraw", |e| {
            let redraw = format!("\x1b[3J{}", lines(0..90));
            drop(e.advance(redraw.as_bytes()));
        }),
        ("reset", |e| drop(e.advance(b"\x1bc"))),
        ("resize", |e| e.resize(20, ROWS as u16)),
        ("alternate screen", |e| drop(e.advance(b"\x1b[?1049hL50;"))),
        ("user scroll", |e| e.scroll_up(3)),
        ("hold off", |e| e.hold_view(false)),
        ("hold off and on", |e| {
            e.hold_view(false);
            e.hold_view(true);
        }),
    ];
    for (name, act) in table {
        let mut e = held(200, 100);
        let (row, pushed) = found(&e, "L50;");
        act(&mut e);
        let was = state(&e);
        assert!(!find::show_found(&mut e, row, pushed), "{name}");
        assert_eq!(state(&e), was, "{name}");
    }
}

#[test]
fn a_result_from_before_the_hold_is_not_placed() {
    let mut e = held(200, 100);
    e.hold_view(false);
    let (row, pushed) = found(&e, "L50;");
    assert!(!find::show_found(&mut e, row, pushed), "not held");
    e.hold_view(true);
    assert!(!find::show_found(&mut e, row, pushed), "held later");
    let now = e.pushed();
    assert!(!find::show_found(&mut e, usize::MAX, now));
    assert_eq!(e.scrollback_offset(), 0);
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < end, "no {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_session_shows_a_hit_while_its_program_never_pauses() {
    // The child waits for a line, so the hold starts before the needle, then prints without end.
    let (program, args): (_, &[&str]) = if cfg!(windows) {
        let script = "set /p x= & echo needle42; & for /L %i in (1,0,2) do @echo spam";
        ("cmd.exe", &["/d", "/k", script])
    } else {
        let script = "read x; echo 'needle42;'; while :; do echo spam; done";
        ("sh", &["-c", script])
    };
    let s = PtySession::spawn(PtyConfig {
        program: Some(program.to_string()),
        args: args.iter().map(|a| a.to_string()).collect(),
        rows: 10,
        scrollback_lines: 100_000,
        ..Default::default()
    })
    .unwrap();
    s.hold_view(true);
    s.write_input(b"\r").unwrap();
    let mut hit = Found::default();
    wait("needle", || {
        hit = s.find("needle42;");
        !hit.matches.is_empty()
    });
    let row = hit.matches[0].pieces[0].row;
    wait("more output", || {
        s.find("needle42;").pushed > hit.pushed + 30
    });

    let still = s.generation();
    assert!(s.show_found(row, hit.pushed));
    assert!(s.generation() > still);
    let snap: ScreenSnapshot = s.snapshot();
    let shown = find_in_snapshot(&snap, "needle42;", |_| 1);
    assert_eq!(shown.matches.len(), 1, "{:?}", snap.lines);
    // Still held: more output leaves the needle in view, and the offset is read with the rows.
    let later = s.find("needle42;");
    wait("more output", || {
        s.find("needle42;").pushed > later.pushed + 30
    });
    let after = s.find("needle42;");
    assert_eq!(
        after.scrollback_offset - later.scrollback_offset,
        (after.pushed - later.pushed) as usize
    );
    assert_eq!(s.snapshot().lines, snap.lines);

    s.scroll_to_bottom();
    assert!(!s.show_found(row, hit.pushed));
    assert_eq!(s.scrollback_offset(), 0);
}
