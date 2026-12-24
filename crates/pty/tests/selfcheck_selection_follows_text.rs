//! The terminal keeps a selection on its text.
#![allow(dead_code)]

use std::time::{Duration, Instant};

use arvine_pty::{render_ansi_spans, CellColor, PtyConfig, PtySession, ScreenSnapshot, StyledSpan};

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

type Cells = ((usize, usize), (usize, usize));
/// Press and release cell, the selected text and its cells.
type Selected = ((usize, usize), (usize, usize), &'static str, Cells);

fn emu(cols: u16, rows: u16, history: usize, output: &str) -> Emulator {
    let mut e = Emulator::new(cols, rows, history);
    feed(&mut e, output);
    e
}

fn feed(e: &mut Emulator, output: &str) {
    let _ = e.advance(output.as_bytes());
}

fn numbered(from: usize, to: usize) -> String {
    (from..to).map(|i| format!("\r\nL{i}")).collect()
}

fn select(e: &mut Emulator, from: (usize, usize), to: (usize, usize)) {
    e.start_selection(from.0, from.1);
    e.extend_selection(to.0, to.1);
}

/// The text of the snapshot's selected cells, read from its printed rows.
fn spelled(e: &Emulator) -> Option<String> {
    let snap = e.snapshot(true);
    let (start, end) = snap.selection?;
    let mut out = String::new();
    for row in start.0..=end.0 {
        let from = if row == start.0 { start.1 } else { 0 };
        let to = if row == end.0 { end.1 } else { usize::MAX };
        let (mut col, mut part) = (0, String::new());
        for ch in snap.lines[row].chars() {
            // The test texts hold only these wide chars.
            let width = if "中文界".contains(ch) { 2 } else { 1 };
            if col + width > from && col <= to {
                part.push(ch);
            }
            col += width;
        }
        if row == end.0 || snap.wrapped[row] {
            out += &part;
        } else {
            out += part.trim_end();
            out.push('\n');
        }
    }
    Some(out)
}

#[test]
fn selected_cells_and_their_text() {
    // 10 columns: rows "hello  ", "", "中ab文", "0123456789"+"abc" (soft wrapped), "end".
    let screen = "hello  \r\n\r\n中ab文\r\n0123456789abc\r\nend";
    let cases: [Selected; 12] = [
        ((0, 1), (0, 3), "ell", ((0, 1), (0, 3))),
        ((0, 3), (0, 1), "ell", ((0, 1), (0, 3))),
        ((0, 2), (0, 2), "l", ((0, 2), (0, 2))),
        ((0, 3), (0, 2), "ll", ((0, 2), (0, 3))),
        ((0, 0), (0, 9), "hello", ((0, 0), (0, 9))),
        ((0, 3), (2, 0), "lo\n\n中", ((0, 3), (2, 1))),
        // Either half of a wide char selects all of it.
        ((2, 1), (2, 4), "中ab文", ((2, 0), (2, 5))),
        ((2, 5), (2, 0), "中ab文", ((2, 0), (2, 5))),
        ((3, 8), (4, 1), "89ab", ((3, 8), (4, 1))),
        ((4, 1), (3, 8), "89ab", ((3, 8), (4, 1))),
        ((3, 0), (5, 2), "0123456789abc\nend", ((3, 0), (5, 2))),
        // Outside the grid is clamped to it.
        ((5, 0), (99, 99), "end", ((5, 0), (5, 9))),
    ];
    let mut e = emu(10, 6, 100, screen);
    for (from, to, text, cells) in cases {
        select(&mut e, from, to);
        let case = format!("{from:?}..{to:?}");
        assert_eq!(e.selection_text().as_deref(), Some(text), "{case}");
        assert_eq!(e.snapshot(true).selection, Some(cells), "{case}");
        assert_eq!(spelled(&e).as_deref(), Some(text), "{case}");
    }
}

#[test]
fn nothing_is_selected_without_a_start_and_an_extend() {
    let mut e = emu(10, 3, 10, "abc");
    let none = |e: &Emulator| (e.selection_text(), e.snapshot(true).selection) == (None, None);
    assert!(none(&e));
    e.extend_selection(0, 2);
    assert!(none(&e));
    e.start_selection(0, 1);
    assert!(none(&e));
    e.extend_selection(0, 2);
    assert_eq!(e.selection_text().as_deref(), Some("bc"));
    e.start_selection(0, 0);
    assert!(none(&e), "a new start drops the old selection");
    e.extend_selection(0, 0);
    e.clear_selection();
    assert!(none(&e));
    e.extend_selection(0, 2);
    assert!(none(&e), "the start went with the clear");
}

#[test]
fn selection_stays_on_its_text_while_output_scrolls() {
    // (history limit, lines before, lines scrolled back)
    for (history, before, back) in [(100, 5, 0), (100, 30, 10), (8, 30, 0), (8, 30, 4)] {
        let case = format!("history {history}, {before} lines, back {back}");
        let mut e = emu(10, 4, history, &format!("top{}", numbered(0, before)));
        e.scroll_up(back);
        let line = e.snapshot(true).lines[2].clone();
        select(&mut e, (2, 0), (2, 9));
        feed(&mut e, &numbered(before, before + 1));
        assert_eq!(e.selection_text(), Some(line.clone()), "{case}");
        // A view at the bottom moves up a row; a scrolled back one keeps its lines.
        let row = if back == 0 { 1 } else { 2 };
        assert_eq!(spelled(&e), Some(line.clone()), "{case}");
        assert_eq!(
            e.snapshot(true).selection.map(|s| s.0 .0),
            Some(row),
            "{case}"
        );
    }
}

#[test]
fn start_stays_on_its_text_when_output_arrives_before_the_extend() {
    let mut e = emu(10, 4, 100, &format!("top{}", numbered(0, 3)));
    e.start_selection(2, 0); // on "L1"
    feed(&mut e, &numbered(3, 5));
    e.extend_selection(1, 9); // on "L2" now
    assert_eq!(e.selection_text().as_deref(), Some("L1\nL2"));
}

#[test]
fn view_scrolling_only_moves_the_visible_cells() {
    let mut e = emu(10, 3, 100, &format!("top{}", numbered(0, 9)));
    e.scroll_up(3); // L3 L4 L5
    select(&mut e, (1, 0), (2, 9));
    let text = Some("L4\nL5".to_string());
    for (up, down, cells) in [
        (0, 0, Some(((1, 0), (2, 9)))),
        (1, 0, Some(((2, 0), (2, 9)))),
        (1, 0, None),
        (0, 4, Some(((0, 0), (0, 9)))),
        (0, 9, None),
    ] {
        e.scroll_up(up);
        e.scroll_down(down);
        assert_eq!(e.selection_text(), text);
        assert_eq!(e.snapshot(true).selection, cells, "up {up} down {down}");
    }
}

#[test]
fn text_that_left_the_history_is_gone() {
    for back in [0, 3] {
        let mut e = emu(10, 3, 5, &format!("top{}", numbered(0, 7)));
        e.scroll_up(back);
        select(&mut e, (0, 0), (0, 9));
        for i in 7..30 {
            let before = e.selection_text();
            feed(&mut e, &numbered(i, i + 1));
            let now = e.selection_text();
            assert!(now.is_none() || now == before, "{now:?} after {before:?}");
        }
        assert_eq!(e.selection_text(), None);
        assert_eq!(e.snapshot(true).selection, None);
    }
}

#[test]
fn any_amount_of_output_leaves_the_selected_line_or_nothing() {
    let (rows, history) = (5, 40);
    let mut seed = 7u64;
    let mut random = |limit: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % limit
    };
    for round in 0..300 {
        let mut e = emu(12, rows, history, &numbered(0, 60));
        e.scroll_up(random(2) * random(history));
        let row = random(usize::from(rows));
        let line = e.snapshot(true).lines[row].clone();
        select(&mut e, (row, 0), (row, 11));
        let mut next = 60;
        let end = next + random(3 * history);
        while next < end {
            let lines = 1 + random(if round % 2 == 0 { 3 } else { 50 });
            let chunk = numbered(next, next + lines);
            // Cut anywhere: the output is ASCII.
            let (a, b) = chunk.split_at(random(chunk.len()));
            feed(&mut e, a);
            feed(&mut e, b);
            next += lines;
            let text = e.selection_text();
            assert!(
                text.is_none() || text == Some(line.clone()),
                "{text:?} for {line}"
            );
            assert!(
                spelled(&e).is_none() || spelled(&e) == text,
                "round {round}"
            );
        }
    }
}

#[test]
fn output_that_changes_or_drops_the_text_clears_the_selection() {
    for output in [
        "\x1b[1;1Hzz",            // overwritten
        "\x1b[1;1H\x1b[2K",       // line erased
        "\x1b[2J",                // screen erased
        "\x1b[1;1H\x1b[J",        // erased below
        "\x1b[3;1H\x1b[1J",       // erased above
        "\x1b[3J",                // history erased
        "\x1b[1;1H\x1bM",         // reverse index moves history rows of a selection
        "\x1b[1;1H\x1b[2L",       // insert lines
        "\x1b[2T",                // scroll down
        "\x1bc",                  // reset
        "\x1b[?1049h",            // to the alternate screen
        "\x1b[?1049h\x1b[?1049l", // and back
    ] {
        let mut e = emu(10, 3, 100, &format!("top{}", numbered(0, 8)));
        e.scroll_up(2);
        // From the history into the screen.
        select(&mut e, (0, 0), (2, 9));
        let text = e.selection_text();
        assert!(text.is_some());
        e.scroll_to_bottom();
        if output == "\x1b[3J" {
            select(&mut e, (0, 0), (0, 9));
            e.scroll_up(2);
            select(&mut e, (0, 0), (0, 9));
        }
        feed(&mut e, output);
        assert_eq!(e.selection_text(), None, "{output:?}");
        assert_eq!(e.snapshot(true).selection, None, "{output:?}");
    }
    // Leaving the alternate screen, too.
    let mut e = emu(10, 3, 100, "\x1b[?1049habc");
    select(&mut e, (0, 0), (0, 2));
    feed(&mut e, "\x1b[?1049l");
    assert_eq!(e.selection_text(), None);
}

#[test]
fn history_selection_is_never_moved_onto_other_text_by_a_reverse_scroll() {
    for output in [
        "\x1b[H\x1bM",
        "\x1b[H\x1b[L",
        "\x1b[T",
        "\x1b[1;2r\x1b[H\x1bM",
    ] {
        let mut e = emu(10, 3, 100, &format!("top{}", numbered(0, 8)));
        e.scroll_up(4);
        select(&mut e, (0, 0), (0, 9));
        let text = e.selection_text();
        feed(&mut e, output);
        let now = e.selection_text();
        assert!(
            now.is_none() || now == text,
            "{output:?}: {now:?} was {text:?}"
        );
    }
}

#[test]
fn a_resize_clears_the_selection() {
    for (screen, cols, rows) in [
        ("abc", 8, 3),
        ("abc", 10, 2),
        ("abc", 1, 3),
        ("\x1b[?1049habc", 8, 2),
    ] {
        let mut e = emu(10, 3, 10, screen);
        select(&mut e, (0, 0), (0, 2));
        e.resize(10, 3);
        assert!(e.selection_text().is_some(), "the same size is no resize");
        e.resize(cols, rows);
        assert_eq!(e.selection_text(), None, "{cols}x{rows}");
        assert_eq!(e.snapshot(true).selection, None, "{cols}x{rows}");
    }
}

#[test]
fn every_selection_change_makes_a_new_generation() {
    let session = PtySession::spawn(PtyConfig::default()).expect("shell");
    // Waits for the shell's prompt, so that only the selection changes the counter.
    let (mut seen, mut since) = (0, Instant::now());
    let deadline = Instant::now() + Duration::from_secs(30);
    while since.elapsed() < Duration::from_secs(2) && Instant::now() < deadline {
        if session.generation() != seen {
            (seen, since) = (session.generation(), Instant::now());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let changed = |act: &dyn Fn()| {
        let before = session.generation();
        act();
        session.generation() > before
    };
    assert!(changed(&|| session.start_selection(0, 0)));
    assert!(changed(&|| session.extend_selection(0, 3)));
    assert!(session.selection_text().is_some());
    assert!(session.snapshot().selection.is_some());
    assert!(changed(&|| session.clear_selection()));
    assert_eq!(session.selection_text(), None);
    assert_eq!(session.snapshot().selection, None);
}

/// The selected cells' text as the screen prints it, for any chars.
fn printed(snap: &ScreenSnapshot, start: (usize, usize), end: (usize, usize)) -> String {
    let mut out = String::new();
    for row in start.0..=end.0 {
        let from = if row == start.0 { start.1 } else { 0 };
        let to = if row == end.0 { end.1 } else { usize::MAX };
        let (mut col, mut taken) = (0, false);
        for ch in snap.lines[row].chars() {
            let width = match ch {
                '\u{301}' => 0,
                '中' | '文' | '界' => 2,
                _ => 1,
            };
            if width > 0 {
                taken = col + width > from && col <= to;
                col += width;
            }
            if taken {
                out.push(ch);
            }
        }
        if row != end.0 && !snap.wrapped[row] {
            out.push('\n');
        }
    }
    out
}

#[test]
fn every_pair_of_cells_of_odd_grids_reads_as_it_is_printed() {
    let (cols, rows) = (6usize, 4usize);
    let screens = [
        "",
        "ab",
        "ab cd \r\n\r\n  x\r\ny",
        "abcde中fg\r\n中文界中文",       // a wide char that did not fit
        "xy\r\nabcde中\x1b[2;1H\x1b[2K", // ... and was erased again
        "xy\r\n\r\n\r\nabcde中\x1b[1;1H\x1bM", // ... or pushed off the bottom
        "中x\r\n中y\x1b[1;1H\x1b[P\x1b[2;1H\x1b[P", // second half of a wide char in column 0
        "中x中\x1b[1;1H\x1b[X\x1b[1;5H\x1b[X", // one half erased
        "abcd中\x1b[1;1H\x1b[2@",        // pushed over the right edge
        "a\tb\r\n\tc\r\nd\t",            // tabs
        "e\u{301}f 中\u{301}\r\nabcdee\u{301}gh", // combining marks
        "one\r\ntwo\r\nsix\r\nabcdefghij\r\nten\r\n中中中中",
    ];
    let mut checked = 0;
    for screen in screens {
        for back in [0, 2] {
            let mut e = emu(cols as u16, rows as u16, 50, screen);
            e.scroll_up(back);
            let snap = e.snapshot(true);
            for from in 0..rows * cols {
                for to in from..rows * cols {
                    let (a, b) = ((from / cols, from % cols), (to / cols, to % cols));
                    select(&mut e, a, b);
                    let case = format!("{screen:?} back {back} {a:?}..{b:?}");
                    let text = e.selection_text().unwrap_or_else(|| panic!("{case}"));
                    let (start, end) = e.snapshot(true).selection.expect(&case);
                    assert!(start <= a && end >= b, "{case}: {start:?}..{end:?}");
                    assert_eq!(text, printed(&snap, start, end), "{case}");
                    select(&mut e, b, a);
                    assert_eq!(e.selection_text(), Some(text), "{case}, backwards");
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, screens.len() * 2 * 300);
}

#[test]
fn random_output_never_changes_the_selected_text() {
    let pieces = [
        "a",
        "word ",
        "中",
        "e\u{301}",
        "\t",
        "\r",
        "\n",
        "\r\n",
        "\x1bM",
        "\x1b[H",
        "\x1b[2;3r",
        "\x1b[r",
        "\x1b[L",
        "\x1b[2M",
        "\x1b[S",
        "\x1b[2T",
        "\x1b[K",
        "\x1b[1K",
        "\x1b[J",
        "\x1b[1J",
        "\x1b[2J",
        "\x1b[3J",
        "\x1b[P",
        "\x1b[2@",
        "\x1b[X",
        "\x1b[?1049h",
        "\x1b[?1049l",
        "\x1b[?2026h",
        "\x1b[?2026l",
        "\x1bc",
        "\x1b[9;9H",
        "\x1b[1;2H",
    ];
    let mut seed = 99u64;
    let mut random = |limit: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % limit
    };
    let mut held = 0;
    for round in 0..4000 {
        let (cols, rows) = (2 + random(7) as u16, 1 + random(4) as u16);
        let mut e = emu(cols, rows, random(3) * 4, "");
        let mut log = String::new();
        for _ in 0..40 {
            // Plain text more often than not, so that there is something to lose.
            let span = if random(3) == 0 { pieces.len() } else { 8 };
            let piece = pieces[random(span)];
            log += piece;
            feed(&mut e, piece);
        }
        e.scroll_up(random(6));
        let at = |random: &mut dyn FnMut(usize) -> usize| (random(5), random(10));
        let (a, b) = (at(&mut random), at(&mut random));
        select(&mut e, a, b);
        let text = e.selection_text();
        for _ in 0..12 {
            let piece = pieces[random(pieces.len())];
            log += piece;
            feed(&mut e, piece);
            if random(5) == 0 {
                e.scroll_up(random(3));
                e.scroll_down(random(3));
            }
            let case = format!("round {round}, {cols}x{rows}, {a:?}..{b:?}, {log:?}");
            let now = e.selection_text();
            assert!(now.is_none() || now == text, "{case}: {now:?} was {text:?}");
            let snap = e.snapshot(true);
            if let Some((start, end)) = snap.selection {
                let seen = printed(&snap, start, end);
                let all = now.expect(&case);
                assert!(all.contains(&seen), "{case}: {seen:?} not in {all:?}");
                held += 1;
            }
        }
    }
    assert!(held > 2000, "{held}");
}

#[test]
fn a_pending_start_never_moves_onto_other_text() {
    for output in ["\x1b[H\x1bM", "\x1b[H\x1b[2L", "\x1b[2T"] {
        let mut e = emu(10, 3, 100, &format!("top{}", numbered(0, 8)));
        e.scroll_up(4);
        e.start_selection(1, 0);
        let line = e.snapshot(true).lines[1].clone();
        feed(&mut e, output);
        e.extend_selection(1, 9);
        let text = e.selection_text();
        assert!(
            text.as_ref().is_none_or(|t| t.starts_with(&line)),
            "{output:?}: {text:?} for {line}"
        );
    }
    // Text that left the history before the extend is not replaced by the oldest line.
    let mut e = emu(10, 3, 5, &format!("top{}", numbered(0, 7)));
    e.start_selection(0, 0);
    for i in 7..30 {
        feed(&mut e, &numbered(i, i + 1));
    }
    e.extend_selection(2, 9);
    assert_eq!(e.selection_text(), None);
    // A redraw under a pending start on the screen keeps it: the drag goes on.
    let mut e = emu(10, 3, 100, "spin |");
    e.start_selection(0, 0);
    feed(&mut e, "\rspin /");
    e.extend_selection(0, 5);
    assert_eq!(e.selection_text().as_deref(), Some("spin /"));
}

#[test]
fn tiny_grids_and_far_points_do_not_panic() {
    for (cols, rows) in [(1, 1), (2, 1), (1, 9), (9, 1)] {
        for output in ["", "中文", "abc\r\n\r\nd"] {
            let mut e = emu(cols, rows, 0, output);
            select(&mut e, (usize::MAX, usize::MAX), (0, 0));
            assert!(e.selection_text().is_some(), "{cols}x{rows} {output:?}");
            assert!(e.snapshot(true).selection.is_some());
        }
    }
}
