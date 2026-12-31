//! Search through a terminal's history and screen, fed with bytes through the real emulator.
// The sources are compiled into this test, which does not use all of them.
#![allow(dead_code)]

use std::time::{Duration, Instant};

use arvine_pty::{
    CellColor, Found, Match, Piece, PtyConfig, PtySession, ScreenSnapshot, StyledSpan,
};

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

fn emu(cols: u16, rows: u16, history: usize, output: &str) -> Emulator {
    let mut e = Emulator::new(cols, rows, history);
    let _ = e.advance(output.as_bytes());
    e
}

fn numbered(n: usize) -> String {
    let rows: Vec<String> = (0..n).map(|i| format!("L{i};")).collect();
    rows.join("\r\n")
}

/// Each match as its (row, start, end) pieces.
type Places = Vec<Vec<(usize, u16, u16)>>;

fn places(found: &Found) -> Places {
    let piece = |p: &Piece| (p.row, p.start, p.end);
    let one = |m: &Match| m.pieces.iter().map(piece).collect();
    found.matches.iter().map(one).collect()
}

fn search(e: &Emulator, text: &str) -> Found {
    find::search(&find::rows(e), text)
}

/// The widths of the chars these tests use, as the window computes them.
fn width(ch: char) -> usize {
    match ch {
        '\u{301}' => 0,
        '中' | '文' | '\u{3000}' => 2,
        _ => 1,
    }
}

#[test]
fn matches_are_given_in_cells() {
    // (output, needle, matches). 10 columns, 3 rows: row 2 is the top of the screen.
    type Pieces<'a> = &'a [(usize, u16, u16)];
    let table: &[(&str, &str, &[Pieces])] = &[
        // Case.
        (
            "abc ABC Abc",
            "abc",
            &[&[(2, 0, 3)], &[(2, 4, 7)], &[(2, 8, 10), (1, 0, 1)]],
        ),
        ("abc ABC\r\nAbc", "Abc", &[&[(1, 0, 3)]]),
        ("abc ABC", "ABC", &[&[(2, 4, 7)]]),
        ("ÄÖ äö", "äö", &[&[(2, 0, 2)], &[(2, 3, 5)]]),
        ("ÄÖ äö", "Äö", &[]),
        // Nothing and literal text.
        ("abc", "", &[]),
        ("a.*[b axxb", ".*[", &[&[(2, 1, 4)]]),
        ("abc", "a.c", &[]),
        ("aaaaa", "aa", &[&[(2, 0, 2)], &[(2, 2, 4)]]),
        // Wraps and line breaks.
        ("0123456789abc", "89ab", &[&[(2, 8, 10), (1, 0, 2)]]),
        ("ab\r\ncd", "abcd", &[]),
        ("ab\r\ncd", "bc", &[]),
        ("123456789 x", "9 x", &[&[(2, 8, 10), (1, 0, 1)]]),
        // Wide chars, their filler at a wrap, and marks.
        ("a中文b", "中文", &[&[(2, 1, 5)]]),
        ("a中文b", "文b", &[&[(2, 3, 6)]]),
        ("123456789中x", "9中x", &[&[(2, 8, 9), (1, 0, 3)]]),
        ("a\u{3000}b", "\u{3000}b", &[&[(2, 1, 4)]]),
        ("xe\u{301}y", "e", &[&[(2, 1, 2)]]),
        ("xe\u{301}y", "e\u{301}y", &[&[(2, 1, 3)]]),
        ("xe\u{301}y", "\u{301}", &[&[(2, 1, 2)]]),
        ("xe\u{301}y", "ey", &[]),
        ("中\u{301}z", "z", &[&[(2, 2, 3)]]),
        // Blanks and tabs.
        ("a  b   ", "a  b", &[&[(2, 0, 4)]]),
        ("a  b   ", "b ", &[]),
        ("a\tb", "a       b", &[&[(2, 0, 9)]]),
    ];
    for &(output, needle, want) in table {
        let e = emu(10, 3, 100, output);
        let found = search(&e, needle);
        let want: Places = want.iter().map(|m| m.to_vec()).collect();
        assert_eq!(places(&found), want, "{output:?} {needle:?}");
        assert!(!found.more);
    }
}

#[test]
fn history_and_screen_are_searched_oldest_first_from_the_bottom_row() {
    let e = emu(10, 3, 100, &numbered(8));
    let found = search(&e, "l");
    let want: Places = (0..8).rev().map(|row| vec![(row, 0, 1)]).collect();
    assert_eq!(places(&found), want);
    // A match over the edge between history and screen.
    let e = emu(4, 2, 100, "abcdefghij");
    assert_eq!(places(&search(&e, "defg")), [[(2, 3, 4), (1, 0, 3)]]);
    // Rows the full history dropped are not found.
    let e = emu(10, 3, 5, &numbered(50));
    assert!(search(&e, "L41;").matches.is_empty());
    assert_eq!(places(&search(&e, "L42;")), [[(7, 0, 4)]]);
}

#[test]
fn only_the_screen_is_searched_on_the_alternate_screen() {
    let mut e = emu(10, 3, 100, &(numbered(8) + "\x1b[?1049h\x1b[Happ L1;"));
    assert_eq!(places(&search(&e, "l")), [[(2, 4, 5)]]);
    assert!(!find::show_row(&mut e, 3));
    assert!(find::show_row(&mut e, 0));
    assert_eq!(e.scrollback_offset(), 0);
    let _ = e.advance(b"\x1b[?1049l");
    assert_eq!(search(&e, "l").matches.len(), 8);
}

#[test]
fn the_newest_ten_thousand_matches_are_kept() {
    for (lines, more) in [(10_000, false), (10_001, true), (12_000, true)] {
        let e = emu(4, 3, 20_000, &vec!["x"; lines].join("\r\n"));
        let found = search(&e, "x");
        assert_eq!(found.more, more, "{lines}");
        assert_eq!(found.matches.len(), 10_000);
        assert_eq!(found.matches[0].pieces[0].row, 9_999);
        assert_eq!(found.matches[9_999].pieces[0].row, 0);
    }
}

#[test]
fn show_row_moves_the_view_only_for_a_hidden_row() {
    // 50 lines, 10 rows: 40 rows of history; row 0 is L49.
    let mut e = emu(10, 10, 100, &numbered(50));
    // (row, offset before, answer, offset after)
    for (row, before, answer, after) in [
        (0, 0, true, 0),
        (9, 0, true, 0),
        (10, 0, true, 6),
        (25, 0, true, 21),
        (25, 18, true, 18),
        (49, 0, true, 40),
        (0, 40, true, 0),
        (2, 40, true, 0),
        (12, 40, true, 8),
        (50, 7, false, 7),
        (usize::MAX, 7, false, 7),
    ] {
        e.scroll_to_bottom();
        e.scroll_up(before);
        assert_eq!(
            find::show_row(&mut e, row),
            answer,
            "row {row} from {before}"
        );
        assert_eq!(e.scrollback_offset(), after, "row {row} from {before}");
        if answer {
            let line = format!("L{};", 49 - row);
            assert!(e.snapshot(true).lines.contains(&line), "row {row}");
        }
    }
    // A resize between find and show_row: the call works on the state it finds.
    e.resize(20, 4);
    assert!(find::show_row(&mut e, 30));
    assert!(e.snapshot(true).lines.contains(&"L19;".to_string()));
    let _ = e.advance(b"\x1b[3J");
    assert!(!find::show_row(&mut e, 30));
}

#[test]
fn a_snapshot_finds_what_find_finds_in_the_view() {
    let text = "ab中文 e\u{301}AB\tab\u{3000}ab 0123456789ab\r\n".repeat(9) + "中ab文";
    for cols in [5, 7, 12, 40] {
        let mut e = emu(cols, 6, 500, &text);
        for offset in 0..40 {
            e.scroll_to_bottom();
            e.scroll_up(offset);
            let snap = e.snapshot(true);
            for needle in ["ab", "Ab", "中", "b中", "e", "89ab", " a", "\u{3000}a"] {
                let shown = places(&find::find_in_snapshot(&snap, needle, width));
                let visible: Places = places(&search(&e, needle))
                    .into_iter()
                    .filter_map(|m| {
                        let in_view = |(row, start, end): (usize, u16, u16)| {
                            let row = (e.scrollback_offset() + 5).checked_sub(row)?;
                            (row < 6).then_some((row, start, end))
                        };
                        m.into_iter().map(in_view).collect()
                    })
                    .collect();
                assert_eq!(shown, visible, "{cols} {offset} {needle:?}");
            }
        }
    }
}

#[test]
fn a_match_cut_by_the_edge_of_the_view_is_not_in_the_snapshot() {
    let mut e = emu(4, 2, 100, "abcdefgh\r\nx\r\ny");
    e.scroll_up(1);
    let snap = e.snapshot(true);
    assert!(find::find_in_snapshot(&snap, "cdef", width)
        .matches
        .is_empty());
    assert_eq!(search(&e, "cdef").matches.len(), 1);
}

#[test]
fn a_full_history_is_searched_quickly() {
    // One wrapped line over the whole history, so that nothing per line can hide.
    let e = emu(200, 50, 4000, &"a".repeat(200 * 4100));
    let start = Instant::now();
    assert!(search(&e, "a").more);
    assert!(search(&e, "nothing").matches.is_empty());
    assert_eq!(search(&e, &"a".repeat(500)).matches.len(), 200 * 4050 / 500);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(20), "{took:?}");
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
fn a_session_finds_and_shows_a_row() {
    let (program, args): (_, &[&str]) = if cfg!(windows) {
        (
            "cmd.exe",
            &["/d", "/k", "for /L %i in (100,1,300) do @echo row%i;"],
        )
    } else {
        let script = "i=100; while [ $i -le 300 ]; do echo \"row$i;\"; i=$((i+1)); done; sleep 30";
        ("sh", &["-c", script])
    };
    let s = PtySession::spawn(PtyConfig {
        program: Some(program.to_string()),
        args: args.iter().map(|a| a.to_string()).collect(),
        rows: 10,
        ..Default::default()
    })
    .unwrap();
    settle(&s, "row300;");

    let found: Found = s.find("ROW142;");
    assert!(found.matches.is_empty(), "upper case is exact");
    let found = s.find("row142;");
    assert_eq!(found.matches.len(), 1);
    let row = found.matches[0].pieces[0].row;
    let still = s.generation();
    assert!(!s.show_row(100_000));
    assert!(s.show_row(0));
    assert_eq!(s.generation(), still);
    assert!(s.show_row(row));
    assert!(s.generation() > still);
    let snap: ScreenSnapshot = s.snapshot();
    let shown = arvine_pty::find_in_snapshot(&snap, "row142;", width);
    assert_eq!(shown.matches.len(), 1, "{:?}", snap.lines);
    let moved = s.generation();
    assert!(s.show_row(row));
    assert_eq!(s.generation(), moved);
    let _spans: Vec<StyledSpan> = snap.styled_lines.into_iter().flatten().collect();
}

/// Next pseudo-random number below `n`.
fn pick(seed: &mut u64, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 16) as usize % n
}

const TOKENS: [&str; 11] = [
    "a", "B", "b", " ", ".", "中", "é", "e\u{301}", "Σ", "σ", "ς",
];

/// Case rule for the letters in `TOKENS`, spelled out.
fn same(typed: char, shown: char, exact: bool) -> bool {
    let group = |c| match c {
        'A' => 'a',
        'B' => 'b',
        'Σ' | 'ς' => 'σ',
        'É' => 'é',
        c => c,
    };
    typed == shown || !exact && group(typed) == group(shown)
}

/// Lays the lines out as a terminal of `cols` columns does and searches them the slow way.
fn expected(lines: &[Vec<&str>], cols: u16, screen: usize, needle: &str) -> Places {
    let needle: Vec<char> = needle.chars().collect();
    let exact = needle.iter().any(|c| c.is_uppercase());
    let mut row = 0;
    let mut hits: Vec<Vec<(usize, u16, u16)>> = Vec::new();
    for line in lines {
        // Each char with the row and columns of its cell.
        let mut chars: Vec<(char, usize, u16, u16)> = Vec::new();
        let mut used = 0;
        let mut last_row_at = 0;
        for token in line {
            let cells = width(token.chars().next().unwrap()) as u16;
            if used + cells > cols {
                (row, used, last_row_at) = (row + 1, 0, chars.len());
            }
            chars.extend(token.chars().map(|c| (c, row, used, used + cells)));
            used += cells;
        }
        // Only the last row of a line loses its trailing blanks.
        while chars.len() > last_row_at && chars.last().unwrap().0 == ' ' {
            chars.pop();
        }
        row += 1;
        let mut at = 0;
        while at + needle.len() <= chars.len() {
            let part = &chars[at..at + needle.len()];
            if !needle.iter().zip(part).all(|(&n, c)| same(n, c.0, exact)) {
                at += 1;
                continue;
            }
            let mut pieces: Vec<(usize, u16, u16)> = Vec::new();
            for &(_, row, start, end) in part {
                match pieces.last_mut() {
                    Some(piece) if piece.0 == row => piece.2 = end,
                    _ => pieces.push((row, start, end)),
                }
            }
            hits.push(pieces);
            at += needle.len();
        }
    }
    let total = row.max(screen);
    for piece in hits.iter_mut().flatten() {
        piece.0 = total - 1 - piece.0;
    }
    hits
}

/// The matches that lie fully in the view, with rows as the snapshot counts them.
fn in_view(all: Places, offset: usize, screen: usize) -> Places {
    let place = |(row, start, end): (usize, u16, u16)| {
        let row = (offset + screen - 1).checked_sub(row)?;
        (row < screen).then_some((row, start, end))
    };
    all.into_iter()
        .filter_map(|m| m.into_iter().map(place).collect())
        .collect()
}

/// None of these can overlap itself, so a cut line cannot pair them up differently.
const NEEDLES: [&str; 8] = ["ab", "aB", "b中", "é", "a.", "e\u{301}", "σb", "中a"];

fn check_views(e: &mut Emulator, screen: usize, needle: &str, name: &str) {
    let all = places(&search(e, needle));
    e.scroll_to_bottom();
    loop {
        let offset = e.scrollback_offset();
        let shown = places(&find::find_in_snapshot(&e.snapshot(true), needle, width));
        assert_eq!(
            shown,
            in_view(all.clone(), offset, screen),
            "{name} at {offset}"
        );
        e.scroll_up(1);
        if e.scrollback_offset() == offset {
            break;
        }
    }
}

#[test]
fn random_text_is_found_where_a_terminal_puts_it() {
    let mut checked = 0;
    let mut hits = 0;
    for case in 1..=400u64 {
        let seed = &mut case.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let cols = pick(seed, 11) as u16 + 2;
        let screen = pick(seed, 6) + 1;
        let lines: Vec<Vec<&str>> = (0..pick(seed, 12) + 1)
            .map(|_| {
                (0..pick(seed, 30))
                    .map(|_| TOKENS[pick(seed, 11)])
                    .collect()
            })
            .collect();
        let text: Vec<String> = lines.iter().map(|line| line.concat()).collect();
        let mut e = emu(cols, screen as u16, 10_000, &text.join("\r\n"));
        for needle in NEEDLES.into_iter().chain([" ", "aa", "  ", "中 ", ".*"]) {
            let name = format!("case {case} {needle:?} {cols}x{screen} {text:?}");
            let want = expected(&lines, cols, screen, needle);
            assert_eq!(places(&search(&e, needle)), want, "{name}");
            checked += 1;
            hits += want.len();
        }
        let needle = NEEDLES[pick(seed, 8)];
        check_views(&mut e, screen, needle, &format!("case {case} {needle:?}"));
        // A re-wrap moves matches but neither loses nor adds one.
        let count = |e: &Emulator| NEEDLES.map(|n| search(e, n).matches.len());
        let before = count(&e);
        let (cols, screen) = (pick(seed, 30) + 2, pick(seed, 8) + 1);
        e.resize(cols as u16, screen as u16);
        assert_eq!(count(&e), before, "case {case} to {cols}x{screen}");
        check_views(&mut e, screen, needle, &format!("case {case} resized"));
    }
    assert_eq!(checked, 400 * 13);
    assert!(hits > 5_000, "{hits}");
}

#[test]
fn every_letter_with_two_cases_is_found_by_its_lower_case() {
    let mut letters = 0;
    for lower in ('\u{41}'..'\u{2000}').chain(['ς']) {
        let mut upper = lower.to_uppercase();
        let (Some(upper), None) = (upper.next(), upper.next()) else {
            continue;
        };
        let pair = upper != lower && (lower == 'ς' || upper.to_lowercase().eq([lower]));
        if !pair {
            continue;
        }
        let e = emu(10, 1, 0, &format!("{upper}|{lower}"));
        let found = search(&e, &lower.to_string());
        assert_eq!(found.matches.len(), 2, "{lower:?} {upper:?}");
        assert_eq!(search(&e, &upper.to_string()).matches.len(), 1, "{upper:?}");
        letters += 1;
    }
    assert!(letters > 500, "{letters}");
}

#[test]
fn odd_texts_and_views_find_nothing_and_do_not_crash() {
    let e = emu(10, 3, 100, "ab\r\ncd");
    for needle in [
        "\n",
        "\r\n",
        "b\nc",
        "b\rc",
        "\u{1b}[",
        "\0",
        &"ab".repeat(100_000),
    ] {
        assert!(
            search(&e, needle).matches.is_empty(),
            "{:?}",
            &needle[..2.min(needle.len())]
        );
    }
    let mut snap = e.snapshot(true);
    (snap.lines, snap.wrapped) = (Vec::new(), Vec::new());
    assert!(find::find_in_snapshot(&snap, "a", width).matches.is_empty());
    let empty = emu(1, 1, 0, "");
    assert!(search(&empty, " ").matches.is_empty());
}

#[test]
fn every_row_of_every_small_view_can_be_shown() {
    let mut checked = 0;
    for screen in 1..=6usize {
        for history in 0..=12usize {
            let mut e = emu(10, screen as u16, 100, &numbered(screen + history));
            for before in 0..=history {
                for row in 0..screen + history + 3 {
                    e.scroll_to_bottom();
                    e.scroll_up(before);
                    let name = format!("screen {screen} history {history} {before} row {row}");
                    let visible = |offset: usize| (offset..offset + screen).contains(&row);
                    let there = row < screen + history;
                    assert_eq!(find::show_row(&mut e, row), there, "{name}");
                    let after = e.scrollback_offset();
                    if !there || visible(before) {
                        assert_eq!(after, before, "{name}");
                    } else {
                        assert!(visible(after) && after <= history, "{name}");
                        // Mid-screen, unless an end of the history stops the view.
                        let from_top = after + screen - 1 - row;
                        let middle = from_top.abs_diff(screen / 2) <= 1;
                        assert!(middle || after == 0 || after == history, "{name}");
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 5_000, "{checked}");
}
