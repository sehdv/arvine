//! A session knows where each shell prompt began (OSC 133;A), through scrolling, resizing and
//! clearing, fed with bytes through the real emulator.
// The sources are compiled into this test, which does not use all of them.
#![allow(dead_code)]

use std::time::{Duration, Instant};

use arvine_pty::{CellColor, Found, Match, Piece, ScreenSnapshot, StyledSpan};

#[path = "../src/emulator.rs"]
mod emulator;
#[path = "../src/find.rs"]
mod find;
use emulator::Emulator;

fn xterm256_to_rgb(idx: u8) -> (u8, u8, u8) {
    match arvine_pty::render_ansi_spans(format!("\x1b[38;5;{idx}mx").as_bytes(), 2, 1)[0][0].fg {
        CellColor::Rgb(r, g, b) => (r, g, b),
        _ => (0, 0, 0),
    }
}

const A: &str = "\x1b]133;A\x07";

fn emu(cols: u16, rows: u16, history: usize, output: &str) -> Emulator {
    let mut e = Emulator::new(cols, rows, history);
    feed(&mut e, output);
    e
}

fn feed(e: &mut Emulator, output: &str) {
    let _ = e.advance(output.as_bytes());
}

/// A prompt "P<n>>" with its mark, and its line end.
fn prompt(n: usize) -> String {
    format!("{A}P{n}>\r\n")
}

fn top(e: &Emulator) -> String {
    e.snapshot(true).lines[0].clone()
}

/// The first row of every marked prompt, oldest first. Pushes the whole screen into the history
/// first, where "previous" walks all of it.
fn marked(e: &mut Emulator) -> Vec<String> {
    let rows = e.snapshot(true).rows.max(2);
    feed(
        e,
        &format!("\x1b[?1049l\x1b[r\x1b[999;1H{}", "\n".repeat(rows.into())),
    );
    e.scroll_to_bottom();
    let mut out = Vec::new();
    while e.previous_prompt() {
        out.push(top(e));
    }
    out.reverse();
    out
}

fn prompts(numbers: impl IntoIterator<Item = usize>) -> Vec<String> {
    numbers.into_iter().map(|n| format!("P{n}>")).collect()
}

#[test]
fn jumps_put_each_prompt_in_the_first_row() {
    let out: String = (0..6).map(|n| prompt(n) + "a\r\nb\r\nc\r\n").collect();
    let mut e = emu(20, 4, 100, &out);
    for n in (0..6).rev() {
        assert!(e.previous_prompt(), "{n}");
        assert_eq!(top(&e), format!("P{n}>"));
    }
    let oldest = e.scrollback_offset();
    assert!(!e.previous_prompt());
    assert_eq!(e.scrollback_offset(), oldest);
    for n in 1..6 {
        assert!(e.next_prompt(), "{n}");
        assert_eq!(top(&e), format!("P{n}>"));
    }
    assert!(!e.next_prompt());
    assert_eq!(e.scrollback_offset(), 0);
    // From between two prompts.
    e.scroll_up(10);
    let middle = e.scrollback_offset();
    assert!(e.previous_prompt() && e.scrollback_offset() > middle);
    e.scroll_to_bottom();
    e.scroll_up(10);
    assert!(e.next_prompt() && e.scrollback_offset() < middle);
}

#[test]
fn a_prompt_on_the_screen_is_reached_at_the_bottom() {
    let mut e = emu(20, 6, 100, &format!("{}x\r\ny\r\n", prompt(0)));
    assert!(!e.previous_prompt());
    assert!(!e.next_prompt(), "it is the top row already");
    feed(&mut e, &format!("{}{}", "z\r\n".repeat(8), prompt(1)));
    assert!(e.previous_prompt());
    assert_eq!(top(&e), "P0>");
    assert!(e.next_prompt());
    assert_eq!(e.scrollback_offset(), 0);
    assert!(!emu(20, 3, 0, &prompt(0).repeat(9)).previous_prompt());
    let mut none = emu(20, 3, 100, &"x\r\n".repeat(20));
    none.scroll_up(5);
    assert!(!none.previous_prompt());
    assert_eq!(none.scrollback_offset(), 5);
    assert!(!none.next_prompt());
    assert_eq!(none.scrollback_offset(), 0);
}

#[test]
fn a_mark_stays_on_its_prompt_or_goes_with_it() {
    let three = prompt(1) + "out\r\n" + &prompt(2) + &prompt(3);
    let all = prompts([1, 2, 3]);
    // (name, what follows the three prompts on a 20x8 screen, the prompts left)
    let table: &[(&str, &str, &[usize])] = &[
        ("scroll", "a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng\r\nh", &[1, 2, 3]),
        ("scroll up", "\x1b[2S", &[1, 2, 3]),
        ("scroll down", "\x1b[2T", &[1, 2, 3]),
        ("region", "\x1b[3;6r\x1b[2S\x1b[r", &[1]),
        ("insert line", "\x1b[1;1H\x1b[L", &[1, 2, 3]),
        // Deleting the top row moves it into the history.
        ("delete line", "\x1b[1;1H\x1b[M", &[1, 2, 3]),
        ("erase line", "\x1b[1;1H\x1b[2K", &[2, 3]),
        ("erase char", "\x1b[1;1H\x1b[X", &[2, 3]),
        ("overwritten", "\x1b[1;1Hzz", &[2, 3]),
        ("rest of the row", "\x1b[1;4H\x1b[K", &[1, 2, 3]),
        ("erase below", "\x1b[3;1H\x1b[J", &[1]),
        ("clear screen", "\x1b[H\x1b[2J", &[1, 2, 3]),
        ("clear history too", "\x1b[H\x1b[2J\x1b[3J", &[]),
        ("reset", "\x1bc", &[]),
        (
            "alternate and back",
            "\x1b[?1049h\x1b[2Jfull\x1b[?1049l",
            &[1, 2, 3],
        ),
    ];
    for (name, after, left) in table {
        let mut e = emu(20, 8, 100, &three);
        feed(&mut e, after);
        assert_eq!(marked(&mut e), prompts(left.iter().copied()), "{name}");
    }
    // Cleared history takes its marks, the screen keeps them.
    let mut e = emu(20, 3, 100, &(three.clone() + "x\r\n" + &prompt(4)));
    feed(&mut e, "\x1b[3J");
    assert_eq!(marked(&mut e), prompts([4]));
    assert_eq!(marked(&mut emu(20, 8, 100, &three)), all);
}

#[test]
fn marks_leave_with_the_lines_that_fall_out_of_the_history() {
    for limit in [0, 1, 2, 10, 100] {
        let out: String = (0..30).map(prompt).collect();
        let mut e = emu(20, 3, limit, &out);
        // Filling the screen with blank rows leaves "limit" lines of history.
        let got = marked(&mut e);
        let first = 30 - got.len();
        assert_eq!(got, prompts(first..30), "{limit}");
        assert!(got.len() <= limit, "{limit}: {got:?}");
    }
}

#[test]
fn marks_follow_a_new_width() {
    let long = "w".repeat(33);
    let out = format!(
        "{}{long}\r\n{A}P1> {long}\r\n中文中\r\n{A}中>\r\n{A}P2>\r\n",
        prompt(0)
    );
    for cols in [2, 3, 5, 7, 11, 40, 80] {
        let mut e = emu(20, 5, 1000, &out);
        e.resize(cols, 5);
        for back in [20, cols] {
            e.resize(back, 5);
        }
        let got = marked(&mut e);
        assert_eq!(got.len(), 4, "{cols}: {got:?}");
        for (row, start) in got.iter().zip(["P0", "P1", "中", "P2"]) {
            assert!(
                start.starts_with(row) || row.starts_with(start),
                "{cols}: {got:?}"
            );
        }
    }
    // A wide first char that does not fit moves down; the row it left is not a prompt.
    let mut e = emu(5, 3, 100, &format!("abcd{A}中>\r\n"));
    assert_eq!(marked(&mut e), ["中>"]);
}

#[test]
fn the_sequence_is_read_whole_cut_anywhere() {
    let marks = [
        "\x1b]133;A\x07",
        "\x1b]133;A\x1b\\",
        "\x1b]133;A;k=v;cl=m\x07",
        "\x1b]133;A;\x1b\\",
        "\x1b]0;title\x1b]133;A\x07",
        "\x1b\x1b]133;A\x07",
        "\x1b]133;A\x1b]133;A\x07",
    ];
    for mark in marks {
        let out = format!("x\r\n{mark}\x1b[1;32mP1>\x1b[0m\r\ny\r\n");
        for cut in 0..=out.len() {
            let mut e = Emulator::new(20, 6, 100);
            let _ = e.advance(&out.as_bytes()[..cut]);
            let _ = e.advance(&out.as_bytes()[cut..]);
            assert_eq!(marked(&mut e), ["P1>"], "{mark:?} cut at {cut}");
        }
        let mut e = Emulator::new(20, 6, 100);
        for byte in out.bytes() {
            let _ = e.advance(&[byte]);
        }
        assert_eq!(marked(&mut e), ["P1>"], "{mark:?} byte by byte");
    }
}

#[test]
fn other_sequences_set_no_mark() {
    for other in [
        "\x1b]133;B\x07",
        "\x1b]133;C\x07",
        "\x1b]133;D;0\x07",
        "\x1b]1337;A\x07",
        "\x1b]133;AB\x07",
        "\x1b]13;A\x07",
        "\x1b]9;133;A\x07",
        "]133;A\x07",
        "\x1b]133;A",
        "\x1b]133;A\x18",
        "\x1b]133;A;x\x1a",
        "\x1b]133;A\x1b[0m",
    ] {
        let mut e = emu(40, 6, 100, &format!("{other}text\r\nmore\r\n"));
        assert!(marked(&mut e).is_empty(), "{other:?}");
    }
}

#[test]
fn the_mark_goes_on_the_first_char_printed() {
    for between in [
        "\x1b[0m",
        "\r\n",
        "\r\n\r\n",
        "\x1b[31;1m",
        "\x1b[59m\x1b[m",
        "\x1b]9;9;C:\\x\x1b\\",
        "\x1b]133;B\x07\t",
        "\x1b7\x1b8",
    ] {
        let mut e = emu(20, 8, 100, &format!("x\r\n{A}{between}P1>\r\nP9>\r\n"));
        let rows = marked(&mut e);
        let got: Vec<&str> = rows.iter().map(|row| row.trim_start()).collect();
        assert_eq!(got, ["P1>"], "{between:?}");
    }
    // Two marks before any text are one prompt, and so is a redrawn one.
    let mut e = emu(20, 8, 100, &format!("{A}{A}P1>\r{A}P1>\r\n"));
    assert_eq!(marked(&mut e), ["P1>"]);
    // Redrawn over itself from the second column: the cell before the cursor is an old mark.
    let mut e = emu(20, 8, 100, &format!("{A}$ \r\x1b[1C\x1b[1D{A}P2>\r\n"));
    assert_eq!(marked(&mut e), ["P2>"]);
}

#[test]
fn the_program_keeps_its_underline_colour() {
    let red = "\x1b[4;58;5;9m";
    let mut e = emu(20, 4, 100, &format!("{red}{A}P1>"));
    let grid = e.term.grid();
    let own = grid.cursor.template.underline_color();
    assert!(own.is_some());
    let row = &grid[alacritty_terminal::index::Line(0)];
    for col in 1..3 {
        assert_eq!(
            row[alacritty_terminal::index::Column(col)].underline_color(),
            own
        );
    }
    feed(&mut e, "\r\n");
    assert_eq!(marked(&mut e), ["P1>"]);
}

#[test]
fn no_marks_on_the_alternate_screen() {
    for out in [
        format!("\x1b[?1049h{A}app\r\n\x1b[?1049l"),
        format!("{A}\x1b[?1049happ\r\n\x1b[?1049l"),
        format!("\x1b[?1049h{A}\x1b[?1049l"),
        format!("{A}\x1b[?1049h\x1b[?1049l"),
    ] {
        let mut e = emu(20, 4, 100, &out);
        feed(&mut e, "after\r\n\x1b[?1049happ\x1b[?1049l\r\nlast\r\n");
        assert!(marked(&mut e).is_empty(), "{out:?}");
    }
    let mut e = emu(20, 4, 100, &(prompt(1).repeat(9) + "\x1b[?1049h"));
    assert!(!e.previous_prompt() && !e.next_prompt());
}

#[test]
fn a_mark_inside_a_synchronized_update_is_dropped() {
    for out in [
        format!("\x1b[?2026h{A}held\r\n\x1b[?2026l"),
        format!("{A}\x1b[?2026hheld\r\n\x1b[?2026l"),
    ] {
        let mut e = emu(20, 4, 100, &out);
        feed(&mut e, "after\r\n");
        assert!(marked(&mut e).is_empty(), "{out:?}");
    }
}

#[test]
fn a_flood_stays_cheap_and_bounded() {
    let start = Instant::now();
    let mut e = emu(80, 24, 100, &A.repeat(100_000));
    feed(&mut e, &format!("{A}{}text", "\x1b[0m".repeat(200_000)));
    assert!(marked(&mut e).is_empty(), "text far after its mark");
    feed(&mut e, &format!("{A}x\r\n").repeat(100_000));
    assert!(marked(&mut e).len() <= 100);
    feed(&mut e, "\x1b[2J\x1b[3J");
    assert!(marked(&mut e).is_empty());
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn drawn_and_copied_text_is_the_same_with_and_without_marks() {
    let out = |mark: &str| {
        let mut out = String::new();
        for n in 0..20 {
            out += &format!("{mark}\x1b[32mP{n}>\x1b[0m cmd 中e\u{301}\r\nout {n}\r\n");
            out += &format!("{mark}\x1b[4;58;5;1m \x1b[7mx\x1b[0m\r\n{mark}\r\n\r\n");
        }
        out + mark + "$ "
    };
    let mut with = emu(30, 6, 100, &out(A));
    let mut without = emu(30, 6, 100, &out(""));
    for cols in [30, 4, 50] {
        with.resize(cols, 6);
        without.resize(cols, 6);
        assert_eq!(with.tail(usize::MAX), without.tail(usize::MAX));
        for text in ["P1", "cmd", "x"] {
            let search = |e: &Emulator| find::search(&find::rows(e), text);
            assert_eq!(search(&with), search(&without), "{cols} {text}");
        }
        for up in [0, 3, 20, 1000] {
            with.scroll_to_bottom();
            without.scroll_to_bottom();
            with.scroll_up(up);
            without.scroll_up(up);
            assert_eq!(with.snapshot(true), without.snapshot(true), "{cols} {up}");
        }
    }
}

/// Next pseudo-random number below "n".
fn pick(seed: &mut u64, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 16) as usize % n
}

/// The model is the list of prompts written. Output, resizes and clears of the screen keep all of
/// them; with overwrites and erasing, what is left is a part of the list, in order, each on a row
/// that starts with its own text.
#[test]
fn random_output_resizes_and_clears_agree_with_the_model() {
    for case in 1..=400u64 {
        let seed = &mut case.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let destructive = case % 2 == 0;
        let limit = if destructive { 40 } else { 5000 };
        let mut e = Emulator::new(20, 6, limit);
        let mut written = 0;
        for _ in 0..60 {
            let n = pick(seed, 8) + 1;
            let out = match pick(seed, if destructive { 12 } else { 6 }) {
                0 => {
                    let rows = pick(seed, 12) as u16 + 1;
                    e.resize(pick(seed, 60) as u16 + 8, rows);
                    continue;
                }
                1 | 2 => {
                    written += 1;
                    format!("\r\n{A}P{}> {}\r\n", written - 1, "c".repeat(n * 5))
                }
                3 => "o中 ".repeat(n * 4),
                4 => "\r\n".repeat(n),
                5 => "\x1b[?1049h\x1b[2Jfull\x1b[?1049l".to_string(),
                6 => format!("\x1b[{n};{n}Hzz"),
                7 => format!("\x1b[{}J", n % 4),
                8 => format!("\x1b[{n};{}r\x1b[{}S\x1b[r", n + 3, n % 3 + 1),
                9 => format!("\x1b[{n}{}", ["L", "M", "T", "X"][n % 4]),
                10 => "\x1bc".to_string(),
                _ => "\x1b[H\x1b[K".to_string(),
            };
            // In two reads, cut anywhere.
            let cut = pick(seed, out.len() + 1);
            let _ = e.advance(&out.as_bytes()[..cut]);
            let _ = e.advance(&out.as_bytes()[cut..]);
        }
        e.resize(40, 6);
        let got = marked(&mut e);
        if destructive {
            // The mark is on the prompt's first char; the rest of its row may be overwritten.
            assert!(got.len() <= written, "case {case}: {got:?}");
            // Cursor moves can put a newer prompt above an older one, so only no repeats.
            let mut seen = std::collections::HashSet::new();
            for row in &got {
                // Not at the start of the row where a new width joins it to a row that wraps into it.
                let at = row
                    .find('P')
                    .unwrap_or_else(|| panic!("case {case}: {row:?}"));
                let whole = row[at + 1..].split_once('>');
                if let Some(number) = whole.and_then(|(n, _)| n.parse::<usize>().ok()) {
                    assert!(
                        number < written && seen.insert(number),
                        "case {case}: {got:?}"
                    );
                }
            }
        } else {
            let starts: Vec<&str> = got
                .iter()
                .filter_map(|r| r[r.find('P')?..].split('>').next())
                .collect();
            let want: Vec<String> = (0..written).map(|n| format!("P{n}")).collect();
            assert_eq!(starts, want, "case {case}");
        }
    }
}

/// History lines plus screen, so that every view has a model: the prompts' line numbers.
#[test]
fn jumps_agree_with_a_model_from_every_view() {
    let mut cases = 0;
    for rows in 2..=6u16 {
        for case in 1..=20u64 {
            let seed = &mut case.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut lines = Vec::new();
            let mut at = Vec::new();
            for n in 0..30 {
                if pick(seed, 3) == 0 {
                    at.push(lines.len() as i64);
                    lines.push(format!("{A}P{n}>"));
                } else {
                    lines.push(format!("o{n}"));
                }
            }
            let history = 30 - i64::from(rows);
            let mut e = emu(20, rows, 1000, &lines.join("\r\n"));
            let text = |line: i64| lines[line as usize].replace(A, "");
            for up in 0..=history {
                let view = |e: &mut Emulator| {
                    e.scroll_to_bottom();
                    e.scroll_up(up as usize);
                };
                let first = history - up;
                let name = format!("rows {rows} case {case} up {up}");
                view(&mut e);
                let above = at.iter().rev().find(|&&line| line < first);
                assert_eq!(e.previous_prompt(), above.is_some(), "{name}");
                assert_eq!(top(&e), text(above.map_or(first, |&line| line)), "{name}");
                view(&mut e);
                let below = at.iter().find(|&&line| line > first);
                assert_eq!(e.next_prompt(), below.is_some(), "{name}");
                let shown = below.map_or(history, |&line| line.min(history));
                assert_eq!(e.scrollback_offset() as i64, history - shown, "{name}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, (2..=6).map(|rows| 20 * (31 - rows)).sum::<i32>());
}

#[test]
fn a_view_at_a_prompt_stays_on_it_while_output_arrives() {
    for limit in [20, 100] {
        let mut e = emu(
            20,
            4,
            limit,
            &("x\r\n".repeat(30) + &prompt(1) + &"y\r\n".repeat(8)),
        );
        assert!(e.previous_prompt());
        for _ in 0..5 {
            feed(&mut e, "more\r\n");
            assert_eq!(top(&e), "P1>", "{limit}");
        }
    }
}

/// Output as programs send it, broken pieces included. "M" stands for where a mark goes.
const PIECES: &[&[u8]] = &[
    b"M",
    b"M",
    b"M",
    b"text ",
    b"\r\n",
    b"\r",
    b"\n",
    b"\t",
    b"\x08",
    "中".as_bytes(),
    "e\u{301}".as_bytes(),
    "\u{feff}".as_bytes(),
    "\u{200b}".as_bytes(),
    b"\xe4",
    b"\xb8",
    b"\xff",
    b"\x7f",
    b"\x1b",
    b"[",
    b"]",
    b"\\",
    b";",
    b"\x07",
    b"\x18",
    b"\x1b[",
    b"3",
    b"h",
    b"\x1b[1;4;58;5;9m",
    b"\x1b[0m",
    b"\x1b[59m",
    b"\x1b7",
    b"\x1b8",
    b"\x1b[?1049h",
    b"\x1b[?1049l",
    b"\x1b[?2026h",
    b"\x1b[?2026l",
    b"\x1b[6n",
    b"\x1b[5b",
    b"\x1b[4h",
    b"\x1b[4l",
    b"\x1b[?7l",
    b"\x1b[?7h",
    b"\x1b(0",
    b"\x1b(B",
    b"\x1b#8",
    b"\x1b[2J",
    b"\x1b[K",
    b"\x1b[H",
    b"\x1b[3;3H",
    b"\x1b[2@",
    b"\x1b[2P",
    b"\x1bP1$r",
    b"\x1b_x",
    b"\x1b]8;;u\x07",
    b"\x1b]8;;\x07",
    b"\x1bc",
];

/// A mark must show, answer and copy exactly what "133;B" does, which parses the same way.
#[test]
fn marks_change_nothing_a_program_shows_or_is_told() {
    let mut marks = 0;
    for case in 1..=1500u64 {
        let seed = &mut case.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let cols = pick(seed, 12) as u16 + 2;
        let mut with = Emulator::new(cols, 4, 30);
        let mut without = Emulator::new(cols, 4, 30);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for _ in 0..80 {
            match PIECES[pick(seed, PIECES.len())] {
                b"M" => {
                    marks += 1;
                    let end = ["\x07", "\x1b\\"][pick(seed, 2)];
                    a.extend_from_slice(format!("\x1b]133;A{end}").as_bytes());
                    b.extend_from_slice(format!("\x1b]133;B{end}").as_bytes());
                }
                piece => {
                    a.extend_from_slice(piece);
                    b.extend_from_slice(piece);
                }
            }
        }
        let mut done = 0;
        while done < a.len() {
            let next = a.len().min(done + 1 + pick(seed, 30));
            let told = with.advance(&a[done..next]);
            assert_eq!(
                told,
                without.advance(&b[done..next]),
                "case {case} at {done}"
            );
            done = next;
            assert_eq!(
                with.snapshot(true),
                without.snapshot(true),
                "case {case} at {done}"
            );
        }
        assert_eq!(
            with.tail(usize::MAX),
            without.tail(usize::MAX),
            "case {case}"
        );
        // Not one mark left behind in the program's own cursor.
        assert_eq!(
            with.term.grid().cursor.template.underline_color(),
            without.term.grid().cursor.template.underline_color(),
            "case {case}"
        );
        let found = marked(&mut with);
        assert!(found.len() <= 80, "case {case}: {found:?}");
        assert!(marked(&mut without).is_empty(), "case {case}");
    }
    assert!(marks > 1000, "{marks}");
}

#[test]
fn what_takes_no_cell_is_not_the_prompts_first_char() {
    let unseen = [
        "\u{feff}", "\u{200b}", "\u{200d}", "\u{301}", "\u{fe0f}", "\x7f",
    ];
    for first in unseen {
        for before in ["x\r\n", "x "] {
            let mut e = emu(20, 4, 100, &format!("{before}{A}{first}P1>\r\n"));
            let got = marked(&mut e);
            assert_eq!(got.len(), 1, "{first:?} after {before:?}: {got:?}");
            assert!(got[0].ends_with("P1>"), "{first:?}: {got:?}");
        }
    }
}

#[test]
fn a_wide_first_char_takes_its_mark_with_it() {
    // (what is done to the screen, whether the wide first char is still there)
    let table = [
        ("\x1b[1;1Hz", false),
        ("\x1b[1;2Hz", false),
        ("\x1b[1;1H\x1b[X", false),
        ("\x1b[1;1Hzz", false),
        ("\x1b[1;3Hz", true),
        ("\x1b[1;3H\x1b[K", true),
        ("\x1b[2;1Hz", true),
    ];
    // At the start of a row, and filling a row's last two columns.
    for cols in [20, 2] {
        for (after, there) in table {
            if cols == 2 && after.contains(";3H") {
                continue;
            }
            let mut e = emu(cols, 4, 100, &format!("{A}中>\r\nnext"));
            if cols == 2 {
                e = emu(cols, 4, 100, &format!("{A}中\r\n\r\nn"));
            }
            feed(&mut e, after);
            assert_eq!(marked(&mut e).len(), usize::from(there), "{cols} {after:?}");
        }
    }
}

/// The filler such a char leaves on the row above loses its flag when the char is written over.
#[test]
fn the_row_a_wide_first_char_did_not_fit_in_is_never_a_prompt() {
    for after in [
        "",
        "\x1b[2;1Hz",
        "\x1b[2;2Hz",
        "\x1b[2;1Hzz",
        "\x1b[2;1H\x1b[2K",
    ] {
        for (cols, before) in [(5, "abcd"), (2, "a")] {
            let mut e = emu(cols, 4, 100, &format!("{before}{A}中"));
            feed(&mut e, after);
            let got = marked(&mut e);
            let want: &[&str] = if after.is_empty() { &["中"] } else { &[] };
            assert_eq!(got, want, "{cols} {after:?}");
        }
    }
}

#[test]
fn a_mark_on_any_first_char_survives_new_widths_or_is_dropped_in_place() {
    for first in [
        "$", " $", "   >", "\t>", "中", "e\u{301}", "❯", "\x1b[7m ", "-",
    ] {
        let out = format!("{}\r\n{A}{first}P1\x1b[0m\r\nend", "w".repeat(45));
        for cols in [2, 3, 4, 9, 22, 23, 45, 46, 90] {
            let mut e = emu(20, 3, 1000, &out);
            e.resize(cols, 3);
            e.resize(20, 3);
            let got = marked(&mut e);
            // A narrow view holds only part of the prompt in a row, and a line cut at the top of the
            // screen stays cut: the mark is on the part that holds the first char.
            let whole = marked(&mut emu(90, 3, 1000, &out));
            assert_eq!(got.len(), 1, "{first:?} {cols}: {got:?}");
            let part = got[0].trim_start();
            assert!(
                whole[0].contains(part),
                "{first:?} {cols}: {got:?} {whole:?}"
            );
            assert!(cols < 9 || part.contains("P1"), "{first:?} {cols}: {got:?}");
        }
    }
}

#[cfg(windows)]
mod live {
    use std::time::{Duration, Instant};

    use arvine_pty::{PtyConfig, PtySession};

    fn wait(s: &PtySession, what: &str, done: impl Fn(&[String]) -> bool) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let tail = s.tail(usize::MAX);
            if done(&tail) {
                std::thread::sleep(Duration::from_millis(300));
                return s.tail(usize::MAX);
            }
            assert!(Instant::now() < deadline, "no {what}: {tail:#?}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// "C:\...>" and maybe a command.
    fn is_prompt(line: &str) -> bool {
        line.get(1..3) == Some(":\\") && line.contains('>')
    }

    /// Runs a command and waits for the prompt after its output, which holds "mark".
    fn run(s: &PtySession, command: &str, mark: &str) -> Vec<String> {
        s.write_input(format!("{command}\r").as_bytes()).unwrap();
        wait(s, mark, |tail| {
            let at = tail.iter().rposition(|l| l.contains(mark) && !is_prompt(l));
            at.is_some()
                && tail
                    .last()
                    .is_some_and(|l| is_prompt(l) && l.ends_with('>'))
        })
    }

    fn marked(s: &PtySession) -> Vec<String> {
        s.scroll_to_bottom();
        let mut out = Vec::new();
        while s.previous_prompt() {
            out.push(s.snapshot().lines[0].trim_end().to_string());
        }
        out.reverse();
        out
    }

    #[test]
    fn every_jump_in_a_cmd_pane_lands_on_a_prompt() {
        std::env::remove_var("PROMPT");
        let dir = tempfile::tempdir().unwrap();
        let s = PtySession::spawn(PtyConfig {
            program: Some("cmd.exe".to_string()),
            cwd: dir.path().to_path_buf(),
            // Wide enough that no prompt wraps.
            cols: 200,
            rows: 10,
            ..Default::default()
        })
        .unwrap();
        wait(&s, "prompt", |t| t.last().is_some_and(|l| is_prompt(l)));
        run(&s, "echo one", "one");
        run(&s, "echo two", "two");
        run(&s, "for /L %i in (1,1,60) do @echo row%i", "row60");
        run(&s, "echo three", "three");
        run(&s, "for /L %i in (1,1,5) do @echo quick%i", "quick5");
        run(&s, "ver", "Windows");
        let tail = run(&s, "for /L %i in (1,1,30) do @echo last%i", "last30");
        let mut want: Vec<String> = tail.iter().filter(|l| is_prompt(l)).cloned().collect();
        want.pop();
        assert_eq!(marked(&s), want, "{tail:#?}");

        // A new width: marks may be dropped, none may move off its prompt.
        for cols in [150, 220] {
            s.resize(cols, 10).unwrap();
            let mark = format!("size{cols}");
            run(&s, &format!("echo {mark}"), &mark);
            // A mark no earlier output holds, or the wait ends before the command has run.
            let pad = format!("for /L %i in (1,1,30) do @echo pad{cols}_%i");
            run(&s, &pad, &format!("pad{cols}_30"));
            let got = marked(&s);
            assert!(got.iter().all(|l| is_prompt(l)), "{cols}: {got:#?}");
            assert!(got.iter().any(|l| l.ends_with(&mark)), "{cols}: {got:#?}");
        }

        s.write_input(b"cls\r").unwrap();
        std::thread::sleep(Duration::from_secs(1));
        run(&s, "echo clean", "clean");
        run(&s, "for /L %i in (1,1,30) do @echo end%i", "end30");
        let got = marked(&s);
        assert!(got.iter().all(|l| is_prompt(l)), "{got:#?}");
        assert!(got.iter().any(|l| l.ends_with("echo clean")), "{got:#?}");
    }

    #[test]
    fn a_chosen_prompt_has_no_marks_and_a_jump_repaints_only_when_it_moves() {
        for (prompt, marks) in [(Some("mine$G"), false), (Some("$p$g"), true)] {
            let env = prompt.map(|p| ("Prompt".to_string(), p.to_string()));
            let s = PtySession::spawn(PtyConfig {
                program: Some("cmd.exe".to_string()),
                cols: 200,
                rows: 6,
                env: env.into_iter().collect(),
                ..Default::default()
            })
            .unwrap();
            wait(&s, "prompt", |t| t.last().is_some_and(|l| l.ends_with('>')));
            s.write_input(b"for /L %i in (1,1,30) do @echo n%i\r")
                .unwrap();
            wait(&s, "n30", |t| {
                let at = t.iter().position(|l| l == "n30");
                at.is_some_and(|at| t[at..].iter().any(|l| l.ends_with('>')))
            });
            let before = s.generation();
            assert!(!s.next_prompt() || marks, "{prompt:?}");
            assert_eq!(s.generation(), before, "{prompt:?}: the view did not move");
            assert_eq!(s.previous_prompt(), marks, "{prompt:?}");
            assert_eq!(s.generation() > before, marks, "{prompt:?}");
        }
    }
}
