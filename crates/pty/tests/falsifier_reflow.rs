//! Regression tests: resizing and scrolling back must not lose, overwrite or misread text.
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

fn emu(cols: u16, rows: u16, output: &str) -> Emulator {
    let mut e = Emulator::new(cols, rows, 1000);
    let _ = e.advance(output.as_bytes());
    e
}

/// All text of history and screen, without row breaks and spaces: a cursor past the end of a row makes
/// the blanks before it part of the text.
fn text(e: &Emulator) -> String {
    e.tail(usize::MAX).concat().replace(' ', "")
}

const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

fn numbered(n: usize) -> String {
    let rows: Vec<String> = (0..n).map(|i| format!("L{i}")).collect();
    rows.join("\r\n")
}

#[test]
fn scrolled_back_view_survives_a_region_scroll() {
    // 3 rows of screen, 5 of history; the view is at the top of the history.
    let mut e = emu(8, 3, &numbered(8));
    e.scroll_up(usize::MAX);
    let _ = e.advance(b"\x1b[2;3r\x1b[1S");
    assert_eq!(e.snapshot(true).lines, ["L0", "L1", "L2"]);
}

#[test]
fn scrolled_back_view_stays_put_for_every_scroll_below_the_top_row() {
    let mut failed = Vec::new();
    for (name, seq) in [
        ("scroll up in a region", "\x1b[2;4r\x1b[2S"),
        ("line feed at a region's end", "\x1b[2;4r\x1b[4;1H\n\n"),
        ("wrap at a region's end", "\x1b[2;4r\x1b[4;1Habcdefghi"),
        ("delete lines", "\x1b[2;1H\x1b[2M"),
        ("delete lines in a region", "\x1b[2;4r\x1b[2;1H\x1b[1M"),
    ] {
        // 15 lines of history: from offset 5 on, the whole view is history.
        for offset in 5..=15 {
            let same = std::panic::catch_unwind(|| {
                let mut e = emu(8, 5, &numbered(20));
                e.scroll_up(offset);
                let before = e.snapshot(true);
                let _ = e.advance(seq.as_bytes());
                let after = e.snapshot(true);
                (before.lines, before.scrollback_offset) == (after.lines, after.scrollback_offset)
            });
            if !same.unwrap_or(false) {
                failed.push((name, offset));
            }
        }
    }
    assert!(failed.is_empty(), "view moved or panicked: {failed:?}");
}

#[test]
fn widening_keeps_the_lines_below_the_cursor() {
    let out = "abcdefghijklmnopqrst\r\nu\r\nvwxyzABCDEFGHIJKLMNOPQR\x1b[4A\x1b[1G";
    let mut e = emu(4, 6, out);
    let before = text(&e);
    e.resize(6, 6);
    assert_eq!(text(&e), before);
}

#[test]
fn width_changes_keep_all_text_wherever_the_cursor_is() {
    let mut failed = Vec::new();
    for (first, last) in [(0, 0), (9, 1), (20, 24), (7, 33), (31, 16)] {
        for (cols, up, col) in (2..12u16)
            .flat_map(|c| (0..6u16).flat_map(move |u| [1, c / 2 + 1, c].map(|x| (c, u, x))))
        {
            let out = format!(
                "{}\r\nmid\r\n{}\x1b[{up}A\x1b[{col}G",
                &LETTERS[..first],
                &LETTERS[..last]
            );
            // `CSI 0 A` still moves one row, so the plain case is spelled out.
            let out = out.replace("\x1b[0A", "");
            for to in 2..16 {
                let mut e = emu(cols, 6, &out);
                let before = text(&e);
                e.resize(to, 6);
                if text(&e) != before {
                    failed.push((first, last, cols, up, col, to));
                }
            }
        }
    }
    let shown = &failed[..failed.len().min(5)];
    assert!(failed.is_empty(), "{} lost text: {shown:?}", failed.len());
}

#[test]
fn output_after_narrowing_a_line_with_wide_chars_continues_at_its_end() {
    // The wide char does not fit in column 40, so the cells after it move one further.
    let line = format!("a{}end", "中".repeat(25));
    let mut e = emu(80, 5, &line);
    e.resize(40, 5);
    let _ = e.advance(b"Z");
    assert_eq!(text(&e), format!("{line}Z"));
}

#[test]
fn output_after_any_width_change_continues_at_the_end_of_the_line() {
    let mut failed = Vec::new();
    for line in [
        "a中bcde",
        "界文ab",
        "中文界中文界",
        "a中b文c界d中e文f界g",
        "abcdefghijklmno",
        "ab中文cdefgh界界i",
    ] {
        for from in 2..20u16 {
            for to in 2..20u16 {
                for back in [to, from, 7] {
                    let mut e = emu(from, 4, &format!("top\r\n{line}"));
                    e.resize(to, 4);
                    e.resize(back, 4);
                    let _ = e.advance(b"Z");
                    if text(&e) != format!("top{line}Z") {
                        failed.push((line, from, to, back));
                    }
                }
            }
        }
    }
    let shown = &failed[..failed.len().min(5)];
    assert!(
        failed.is_empty(),
        "{} overwrote text: {shown:?}",
        failed.len()
    );
}

/// ConPTY keeps its own screen and does not take lines back from the history, so output after a
/// resize must not land on lines the emulator did take back.
#[cfg(windows)]
mod conpty {
    use arvine_pty::{PtyConfig, PtySession};
    use std::time::{Duration, Instant};

    const BATCH: usize = 15;

    fn wait_for(s: &PtySession, needle: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !s.tail(usize::MAX).concat().contains(needle) {
            assert!(Instant::now() < end, "never saw {needle}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn line(i: usize) -> String {
        format!("<{i:03}{}{i:03}>", "x".repeat(50))
    }

    /// Prints a batch of lines at the first size and after each resize; returns the lines that
    /// are not in the history exactly once.
    fn broken_lines(sizes: &[(u16, u16)]) -> Vec<usize> {
        let js = format!(
            "let k=0;const n=()=>String(k).padStart(3,'0');\
             const p=()=>{{for(let i=0;i<{BATCH};i++){{\
             console.log('<'+n()+'x'.repeat(50)+n()+'>');k++}}process.stdout.write('E'+k+'E')}};\
             process.stdin.setRawMode(true);\
             process.stdin.on('data',()=>{{process.stdout.write('\\r\\n');p()}});p();\
             setTimeout(()=>process.exit(),60000)"
        );
        let session = PtySession::spawn(PtyConfig {
            program: Some("node".to_string()),
            args: vec!["-e".to_string(), js],
            cols: sizes[0].0,
            rows: sizes[0].1,
            ..Default::default()
        })
        .unwrap();
        wait_for(&session, &format!("E{BATCH}E"));
        for (i, (cols, rows)) in sizes.iter().enumerate().skip(1) {
            session.resize(*cols, *rows).unwrap();
            session.write_input(b"g").unwrap();
            wait_for(&session, &format!("E{}E", BATCH * (i + 1)));
        }
        let all = session.tail(usize::MAX).concat();
        (0..BATCH * sizes.len())
            .filter(|i| all.matches(&line(*i)).count() != 1)
            .collect()
    }

    #[test]
    fn output_after_widening_keeps_the_history() {
        assert_eq!(broken_lines(&[(40, 10), (80, 10)]), [0usize; 0]);
    }

    #[test]
    fn output_after_any_resize_keeps_the_history() {
        let failed: Vec<_> = [
            &[(80, 10), (40, 10)][..],
            &[(80, 10), (40, 10), (80, 10)],
            &[(80, 10), (80, 20)],
            &[(40, 10), (80, 20)],
            &[(80, 12), (80, 6)],
            &[(80, 12), (80, 6), (80, 12)],
        ]
        .into_iter()
        .map(|sizes| (sizes, broken_lines(sizes)))
        .filter(|(_, broken)| !broken.is_empty())
        .collect();
        assert!(failed.is_empty(), "lost or doubled lines: {failed:?}");
    }
}
