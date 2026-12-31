//! A console that repaints the screen after a resize writes the prompt again without its mark
//! (seen on Windows Server 2025). The pane gives that mark back, and never makes a new one. The
//! console is replayed from its bytes, so these run on every system.
// The sources are compiled into this test, which does not use all of them.
#![allow(dead_code)]

use arvine_pty::{CellColor, ScreenSnapshot, StyledSpan};

#[path = "../src/emulator.rs"]
mod emulator;
use emulator::Emulator;

fn xterm256_to_rgb(idx: u8) -> (u8, u8, u8) {
    match arvine_pty::render_ansi_spans(format!("\x1b[38;5;{idx}mx").as_bytes(), 2, 1)[0][0].fg {
        CellColor::Rgb(r, g, b) => (r, g, b),
        _ => (0, 0, 0),
    }
}

const A: &str = "\x1b]133;A\x1b\\";
const PROMPT: &str = r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmpV5NkE8>";

/// The recorded repaint for 150 columns, in one read.
fn recorded() -> String {
    let rows: String = (23..=30).map(|n| format!("last{n}\x1b[K\r\n")).collect();
    format!("\x1b[?25l\x1b[8;10;150t\x1b[H{rows}\x1b[K\r\n{PROMPT}\x1b[K\x1b[?25h")
}

fn feed(e: &mut Emulator, output: &str) {
    let _ = e.advance(output.as_bytes());
}

fn emu(cols: u16, rows: u16, output: &str) -> Emulator {
    let mut e = Emulator::new(cols, rows, 1000);
    feed(&mut e, output);
    e
}

/// The pane of the recording: thirty lines, a blank one and the prompt.
fn pane() -> Emulator {
    let lines: String = (1..=30).map(|n| format!("last{n}\r\n")).collect();
    emu(200, 10, &format!("{lines}\r\n{A}{PROMPT}"))
}

/// A repaint of rows, as the console sends it.
fn repaint(rows: &[String]) -> String {
    format!("\x1b[?25l\x1b[H{}\x1b[K\x1b[?25h", rows.join("\x1b[K\r\n"))
}

/// The repaint of what the pane shows.
fn same(e: &Emulator) -> String {
    repaint(&e.snapshot(true).lines)
}

/// A marked row and the row under it.
type Marked = (String, String);

/// Every marked row, oldest first. Pushes the screen into the history to reach it, so this ends a
/// test's use of the pane.
fn marked(e: &mut Emulator) -> Vec<Marked> {
    let rows = e.snapshot(true).rows;
    feed(
        e,
        &format!("\x1b[?1049l\x1b[r\x1b[999;1H{}", "\n".repeat(rows.into())),
    );
    e.scroll_to_bottom();
    let mut out = Vec::new();
    while e.previous_prompt() {
        let lines = e.snapshot(true).lines;
        out.push((lines[0].clone(), lines.get(1).cloned().unwrap_or_default()));
    }
    out.reverse();
    out
}

fn texts(e: &mut Emulator) -> Vec<String> {
    marked(e).into_iter().map(|(row, _)| row).collect()
}

/// The recording: resize, repaint, a command, resize, repaint.
fn replay(mut read: impl FnMut(&mut Emulator, &str)) -> Vec<String> {
    let mut e = pane();
    e.resize(150, 10);
    read(&mut e, &recorded());
    e.typed();
    for chunk in [
        "echo size0\r",
        "\n",
        "size0\r\x1b]0;cmd.exe - echo  size0\x07",
        "\n\x1b]0;cmd.exe\x07",
        &format!("\n{A}\x1b]9;9;C:\\x\x1b\\"),
        PROMPT,
    ] {
        read(&mut e, chunk);
    }
    e.resize(220, 10);
    let second = same(&e);
    read(&mut e, &second);
    texts(&mut e)
}

#[test]
fn the_recorded_repaint_keeps_the_marks_however_it_is_read() {
    let want = [format!("{PROMPT}echo size0"), PROMPT.to_string()];
    assert_eq!(replay(feed), want);
    let longest = recorded().len() + 60;
    for cut in 0..=longest {
        let got = replay(|e, chunk| {
            let at = cut.min(chunk.len());
            let _ = e.advance(&chunk.as_bytes()[..at]);
            let _ = e.advance(&chunk.as_bytes()[at..]);
        });
        assert_eq!(got, want, "cut at {cut}");
    }
    let got = replay(|e, chunk| {
        for byte in chunk.bytes() {
            let _ = e.advance(&[byte]);
        }
    });
    assert_eq!(got, want, "byte by byte");
}

#[test]
fn several_resizes_keep_the_mark() {
    let mut e = pane();
    for cols in [190, 170, 150] {
        e.resize(cols, 10);
    }
    for _ in 0..3 {
        feed(&mut e, &recorded());
    }
    for cols in [120, 200, 90] {
        e.resize(cols, 10);
        let out = same(&e);
        feed(&mut e, &out);
    }
    // A resize in the middle of a repaint.
    e.resize(100, 10);
    let out = same(&e);
    feed(&mut e, &out[..out.len() / 2]);
    e.resize(110, 10);
    feed(&mut e, &out[out.len() / 2..]);
    assert_eq!(texts(&mut e), [PROMPT]);
}

/// What happens to the pane between its resize and the end.
type Case = (&'static str, fn(&mut Emulator));

#[test]
fn nothing_else_gives_a_mark_back() {
    fn resized() -> Emulator {
        let mut e = pane();
        e.resize(150, 10);
        e
    }
    let table: &[Case] = &[
        ("a line after input", |e| {
            e.typed();
            feed(e, "\n");
            feed(e, &recorded());
        }),
        ("a line after input, in one read", |e| {
            e.typed();
            feed(e, &format!("\n{}", recorded()));
        }),
        ("a line after input, cursor just hidden", |e| {
            e.typed();
            feed(e, &recorded().replace("\x1b[H", "\n\x1b[H"));
        }),
        ("echo on a console without a repaint", |e| {
            e.typed();
            feed(e, "\x1b[10;49Hecho after\x1b[10;59H\r\nafter\r\n");
            let out = same(e);
            feed(e, &out);
        }),
        ("not hidden first", |e| feed(e, &recorded()[6..])),
        ("not from home", |e| {
            feed(e, &recorded().replace("\x1b[H", "\x1b[1;1H"))
        }),
        ("text before home", |e| {
            feed(e, &recorded().replace("\x1b[H", "x\x1b[H"))
        }),
        ("colour before home", |e| {
            feed(e, &recorded().replace("\x1b[H", "\x1b[m\x1b[H"))
        }),
        ("never shown", |e| {
            feed(e, &recorded().replace("\x1b[?25h", ""))
        }),
        ("first letter changed", |e| {
            feed(e, &recorded().replace("C:\\Users", "D:\\Users"))
        }),
        ("last letter changed", |e| {
            feed(e, &recorded().replace("NkE8>", "NkE8$"))
        }),
        ("alternate screen between", |e| {
            feed(e, "\x1b[?1049h");
            feed(e, "\x1b[?1049l");
            feed(e, &recorded());
        }),
        ("synchronized update", |e| {
            feed(e, "\x1b[?2026h");
            feed(e, &recorded());
            feed(e, "\x1b[?2026l");
        }),
    ];
    for (name, case) in table {
        let mut e = resized();
        case(&mut e);
        assert_eq!(texts(&mut e), [""; 0], "{name}");
    }

    // The same size is no resize.
    let mut e = pane();
    e.resize(200, 10);
    feed(&mut e, &recorded());
    assert_eq!(texts(&mut e), [""; 0], "no resize");

    let mut e = pane();
    feed(&mut e, "\x1b[?1049h");
    e.resize(150, 10);
    feed(&mut e, "\x1b[?1049l");
    feed(&mut e, &recorded());
    assert_eq!(texts(&mut e), [""; 0], "resized on the alternate screen");

    // The next prompt ends the memory: only it is marked after a later redraw of the old one.
    let mut e = resized();
    feed(&mut e, &format!("\r\n{A}next>"));
    let out = same(&e).replace("next>", "text>");
    feed(&mut e, &out);
    assert_eq!(texts(&mut e), [""; 0], "after the next prompt");
}

/// Ten rows with these two in the middle.
fn screen(first: &str, second: &str) -> Vec<String> {
    let mut rows: Vec<String> = (0..10).map(|n| format!("row{n}")).collect();
    rows[3] = first.to_string();
    rows[6] = second.to_string();
    rows
}

#[test]
fn a_line_with_the_prompts_text_gets_no_mark() {
    let start = format!("\x1b[H{}", screen("x", "x").join("\r\n"));
    // The prompt below an output line with its text, then above it.
    for (row, other) in [(7, 4), (4, 7)] {
        let mut e = emu(40, 10, &format!("{start}\x1b[{row};1H{A}x"));
        e.resize(50, 10);
        let out = same(&e);
        feed(&mut e, &out);
        let under = format!("row{row}");
        assert_eq!(marked(&mut e), [("x".to_string(), under)], "{other}");
    }
    // Two marked rows with the same text get theirs back, each.
    let two = format!("{start}\x1b[4;1H{A}x\x1b[7;1H{A}x");
    let mut e = emu(40, 10, &two);
    e.resize(50, 10);
    let out = same(&e);
    feed(&mut e, &out);
    let got = marked(&mut e);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!((got[0].1.as_str(), got[1].1.as_str()), ("row4", "row7"));
    // Another number of such rows: which one is which is unknown.
    for rows in [screen("x", "y"), {
        let mut more = screen("x", "x");
        more[8] = "x".to_string();
        more
    }] {
        let mut e = emu(40, 10, &two);
        e.resize(50, 10);
        feed(&mut e, &repaint(&rows));
        assert_eq!(texts(&mut e), [""; 0], "{rows:?}");
    }
}

#[test]
fn rows_that_move_or_wrap_in_the_repaint() {
    // The console shows older lines above, so the prompt lands further down.
    let mut e = pane();
    e.resize(200, 14);
    let mut rows: Vec<String> = (19..=30).map(|n| format!("last{n}")).collect();
    rows.extend([String::new(), PROMPT.to_string()]);
    feed(&mut e, &repaint(&rows));
    assert_eq!(texts(&mut e), [PROMPT]);
    // And one that moves it up.
    let mut e = pane();
    e.resize(200, 12);
    let mut rows = vec![String::new(), PROMPT.to_string()];
    rows.resize(12, String::new());
    feed(&mut e, &repaint(&rows));
    assert_eq!(texts(&mut e), [PROMPT]);

    // Narrow enough to wrap: kept while the first row reads the same.
    for (first, want) in [(&PROMPT[..20], 1), (&PROMPT[..19], 0)] {
        let mut e = pane();
        e.resize(20, 10);
        let mut rows = e.snapshot(true).lines;
        let at = rows.iter().position(|r| r == &PROMPT[..20]).unwrap();
        rows[at] = first.to_string();
        feed(&mut e, &repaint(&rows));
        assert_eq!(texts(&mut e).len(), want, "{first}");
    }
}

#[test]
fn a_console_without_a_repaint_changes_nothing() {
    let mut e = pane();
    e.resize(150, 10);
    feed(&mut e, "\x1b[10;49Hecho after");
    e.typed();
    assert_eq!(texts(&mut e), [format!("{PROMPT}echo after")]);
}

/// Next pseudo-random number below "n".
fn pick(seed: &mut u64, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 16) as usize % n
}

#[test]
fn random_repaints_mark_only_what_was_marked_with_that_text() {
    let mut kept = 0;
    for case in 1..=600u64 {
        let seed = &mut case.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut rows = Vec::new();
        let mut want = Vec::new();
        for _ in 0..8 {
            let text = ["a>", "b>", "c"][pick(seed, 3)].to_string();
            if pick(seed, 3) == 0 {
                want.push(text.clone());
                rows.push(format!("{A}{text}"));
            } else {
                rows.push(text);
            }
        }
        let mut e = emu(30, 8, &rows.join("\r\n"));
        e.resize(31 + pick(seed, 9) as u16, 8);
        let mut shown = e.snapshot(true).lines;
        let faithful = pick(seed, 2) == 0;
        if !faithful {
            for _ in 0..=pick(seed, 4) {
                shown[pick(seed, 8)] = ["a>", "b>", "c", "d", ""][pick(seed, 5)].to_string();
            }
        }
        feed(&mut e, &repaint(&shown));
        let got = texts(&mut e);
        if faithful {
            assert_eq!(got, want, "case {case}");
            kept += got.len();
        } else {
            let mut left = want.clone();
            for row in &got {
                let at = left.iter().position(|w| w == row);
                left.remove(at.unwrap_or_else(|| panic!("case {case}: {got:?} of {want:?}")));
            }
        }
    }
    assert!(kept > 300, "{kept}");
}

/// The chunks the console sent after the input, to the next prompt.
fn echo(n: usize) -> Vec<String> {
    vec![
        format!("echo size{n}\r"),
        format!("\nsize{n}\r\x1b]0;cmd.exe - echo  size{n}\x07"),
        "\n\x1b]0;cmd.exe\x07".to_string(),
        format!("\n{A}\x1b]9;9;C:\\x\x1b\\"),
        PROMPT.to_string(),
    ]
}

/// The second recording: input sent at once, so the repaint arrives after it.
fn replay_typed_at_once(read: &mut dyn FnMut(&mut Emulator, &str)) -> Vec<String> {
    let mut e = pane();
    e.resize(150, 10);
    e.typed();
    read(&mut e, &recorded());
    for chunk in echo(0) {
        read(&mut e, &chunk);
    }
    e.typed();
    let lines: String = (1..=30).map(|n| format!("p0_{n}\r\n")).collect();
    read(&mut e, &format!("for\r\n{lines}\r\n{A}{PROMPT}"));
    e.resize(220, 10);
    e.typed();
    let rows: String = (23..=30).map(|n| format!("p0_{n}\x1b[K\r\n")).collect();
    let second = format!("\x1b[?25l\x1b[H{rows}\x1b[K\r\n{PROMPT}\x1b[K\x1b[?25h");
    read(&mut e, &second);
    for chunk in echo(1) {
        read(&mut e, &chunk);
    }
    texts(&mut e)
}

#[test]
fn input_sent_before_the_repaint_keeps_the_marks() {
    let want = ["echo size0", "for", "echo size1", ""].map(|typed| format!("{PROMPT}{typed}"));
    assert_eq!(replay_typed_at_once(&mut feed), want);
    for cut in 0..=recorded().len() {
        let got = replay_typed_at_once(&mut |e, chunk| {
            let at = cut.min(chunk.len());
            let _ = e.advance(&chunk.as_bytes()[..at]);
            let _ = e.advance(&chunk.as_bytes()[at..]);
        });
        assert_eq!(got, want, "cut at {cut}");
    }
    let got = replay_typed_at_once(&mut |e, chunk| {
        for byte in chunk.bytes() {
            let _ = e.advance(&[byte]);
        }
    });
    assert_eq!(got, want, "byte by byte");
}

#[test]
fn the_line_feeds_of_a_repaint_do_not_end_it() {
    // Input in the middle of a repaint, with its line feeds still to come.
    for cut in [20, 40, 70, 100] {
        let mut e = pane();
        e.resize(150, 10);
        feed(&mut e, &recorded()[..cut]);
        e.typed();
        feed(&mut e, &recorded()[cut..]);
        assert_eq!(texts(&mut e), [PROMPT], "{cut}");
    }
    // Lines before the input, and input before the resize, do not count.
    for typed_before in [false, true] {
        let mut e = pane();
        if typed_before {
            e.typed();
        }
        e.resize(150, 10);
        feed(&mut e, "\r\nmore\r\n");
        let out = same(&e);
        feed(&mut e, &out);
        assert_eq!(texts(&mut e), [PROMPT], "{typed_before}");
    }
}

/// Random orders of resizes, input, lines, new prompts and repaints, some of them in two parts,
/// against the rule: after a resize a repaint keeps the mark, until a line after input or a new
/// prompt.
#[test]
fn every_order_of_events_agrees_with_the_rule() {
    let (mut kept, mut lost) = (0, 0);
    for case in 1..=3000u64 {
        let seed = &mut case.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut e = emu(60, 40, &format!("{A}p0>"));
        let (mut armed, mut typed) = (false, false);
        let mut marks = vec!["p0>".to_string()];
        let mut lines = 0;
        // The rest of a repaint under way.
        let mut rest = String::new();
        let mut steps = Vec::new();
        for _ in 0..pick(seed, 12) + 2 {
            let step = pick(seed, 6);
            steps.push(step);
            match step {
                0 => {
                    let cols = 30 + pick(seed, 40) as u16;
                    armed |= cols != e.snapshot(true).cols;
                    e.resize(cols, 40);
                }
                1 => {
                    typed |= armed;
                    e.typed();
                }
                2 if rest.is_empty() => {
                    lines += 1;
                    if typed {
                        (armed, typed) = (false, false);
                    }
                    feed(&mut e, &format!("\r\no{lines}"));
                }
                3 if rest.is_empty() => {
                    lines += 1;
                    let prompt = format!("p{lines}>");
                    (armed, typed) = (false, false);
                    feed(&mut e, &format!("\r\n{A}{prompt}"));
                    marks.push(prompt);
                }
                4 if rest.is_empty() => {
                    if !armed {
                        marks.clear();
                    }
                    // Up to the last text, where the console leaves the cursor: the next line then
                    // does not scroll a prompt into the history, which no repaint reaches.
                    let mut shown = e.snapshot(true).lines;
                    while shown.last().is_some_and(String::is_empty) {
                        shown.pop();
                    }
                    let mut out = repaint(&shown);
                    if pick(seed, 2) == 0 {
                        // Cut after the header.
                        rest = out.split_off(9 + pick(seed, out.len() - 9));
                    }
                    feed(&mut e, &out);
                }
                _ => {
                    feed(&mut e, &rest);
                    rest.clear();
                }
            }
        }
        feed(&mut e, &rest);
        let got = texts(&mut e);
        assert_eq!(got, marks, "case {case}: {steps:?}");
        kept += got.len();
        lost += usize::from(got.is_empty());
    }
    assert!(kept > 1000 && lost > 100, "{kept} {lost}");
}

/// A console leaves the cursor hidden when the program had hidden it: that repaint never ends.
/// It must not keep the memory open past the lines it can have.
#[test]
fn a_repaint_that_never_shows_the_cursor_ends_after_its_lines() {
    let unshown = recorded().replace("\x1b[?25h", "");
    // Input during it or after it, then more lines than the screen has, then the same text.
    for cut in [30, unshown.len()] {
        let mut e = pane();
        e.resize(150, 10);
        feed(&mut e, &unshown[..cut]);
        e.typed();
        feed(&mut e, &unshown[cut..]);
        feed(&mut e, &"\r\nout".repeat(25));
        let mut rows = vec!["out".to_string(); 9];
        rows.push(PROMPT.to_string());
        feed(&mut e, &repaint(&rows)[9..]);
        // The old prompt left the screen marked or not at all; the new text is not a prompt.
        assert!(texts(&mut e).len() <= 1, "{cut}");
    }
    // The same without a row left over: the console cleared and showed the text again.
    let mut e = pane();
    e.resize(150, 10);
    feed(&mut e, &unshown);
    e.typed();
    let out = format!("{}\x1b[2J\x1b[H{PROMPT}\x1b[?25h", "\r\n".repeat(10));
    feed(&mut e, &format!("{out}\x1b[3J"));
    assert_eq!(texts(&mut e), [""; 0]);
}
