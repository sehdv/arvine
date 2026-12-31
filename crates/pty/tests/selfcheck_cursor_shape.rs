//! The snapshot says which cursor shape the program asked for.
#![allow(dead_code)]

use arvine_pty::CursorShape::{self, Bar, Block, Underline};
use arvine_pty::{render_ansi_spans, CellColor, PtyConfig, PtySession, ScreenSnapshot, StyledSpan};
use std::time::{Duration, Instant};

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

/// One request per shape, to start from each of them.
const PRIORS: [(&str, CursorShape); 3] = [
    ("\x1b[2 q", Block),
    ("\x1b[4 q", Underline),
    ("\x1b[6 q", Bar),
];

fn emu(output: &str) -> Emulator {
    let mut e = Emulator::new(10, 3, 100);
    feed(&mut e, output);
    e
}

fn feed(e: &mut Emulator, output: &str) {
    let _ = e.advance(output.as_bytes());
}

fn shape(e: &Emulator) -> CursorShape {
    e.snapshot(true).cursor_shape
}

fn visible(e: &Emulator) -> bool {
    e.snapshot(true).cursor_visible
}

#[test]
fn every_request_from_every_shape_split_at_every_byte() {
    // None: the request leaves the shape as it was.
    let table: [(&str, Option<CursorShape>); 26] = [
        ("\x1b[0 q", Some(Block)),
        ("\x1b[ q", Some(Block)),
        ("\x1b[1 q", Some(Block)),
        ("\x1b[2 q", Some(Block)),
        ("\x1b[3 q", Some(Underline)),
        ("\x1b[4 q", Some(Underline)),
        ("\x1b[5 q", Some(Bar)),
        ("\x1b[6 q", Some(Bar)),
        ("\x1b[5;3 q", Some(Bar)),
        ("\x1b]50;CursorShape=0\x07", Some(Block)),
        ("\x1b]50;CursorShape=1\x07", Some(Bar)),
        ("\x1b]50;CursorShape=2\x07", Some(Underline)),
        ("\x1b]50;CursorShape=1\x1b\\", Some(Bar)),
        ("\x1bc", Some(Block)),
        ("\x1b[7 q", None),
        ("\x1b[99 q", None),
        ("\x1b[5q", None),
        ("\x1b]50;CursorShape=3\x07", None),
        ("\x1b]50;CursorShape=\x07", None),
        ("\x1b[?12h", None),
        ("\x1b[?12l", None),
        ("\x1b[!p", None),
        ("\x1b[?25l", None),
        ("\x1b[?25h", None),
        ("\x1b[?1049h", None),
        ("\x1b[2J", None),
    ];
    for (seq, want) in table {
        for (prior, before) in PRIORS {
            for cut in 0..=seq.len() {
                let mut e = emu(prior);
                assert_eq!(shape(&e), before);
                let _ = e.advance(&seq.as_bytes()[..cut]);
                let _ = e.advance(&seq.as_bytes()[cut..]);
                assert_eq!(
                    shape(&e),
                    want.unwrap_or(before),
                    "{seq:?} over {before:?}, cut {cut}"
                );
            }
        }
    }
}

#[test]
fn the_shape_is_block_until_asked() {
    for output in ["", "text", "\x1b[?1049h", "\x1b[?12h", "\x1b[?25l\x1b[?25h"] {
        assert_eq!(shape(&emu(output)), Block, "{output:?}");
    }
}

#[test]
fn a_full_reset_gives_block_on_both_screens() {
    for (prior, _) in PRIORS {
        for screen in ["", "\x1b[?1049h"] {
            let mut e = emu(&format!("{screen}{prior}"));
            feed(&mut e, "\x1bc");
            assert_eq!(shape(&e), Block, "{screen:?} {prior:?}");
            feed(&mut e, "\x1b[?1049h");
            assert_eq!(shape(&e), Block, "{screen:?} {prior:?}");
        }
    }
}

#[test]
fn the_shape_is_one_for_both_screens_and_survives_resize_and_scroll() {
    let mut e = emu(&"line\r\n".repeat(20));
    feed(&mut e, "\x1b[5 q");
    e.scroll_up(5);
    assert_eq!(shape(&e), Bar);
    e.scroll_to_bottom();
    feed(&mut e, "\x1b[?1049h");
    assert_eq!(shape(&e), Bar);
    e.resize(4, 5);
    assert_eq!(shape(&e), Bar);
    feed(&mut e, "\x1b[3 q");
    e.resize(12, 4);
    feed(&mut e, "\x1b[?1049l");
    assert_eq!(shape(&e), Underline);
    e.resize(8, 3);
    assert_eq!(shape(&e), Underline);
}

#[test]
fn a_shape_request_never_shows_or_hides_the_cursor() {
    for (request, want) in PRIORS {
        let mut e = emu("\x1b[?25l");
        feed(&mut e, request);
        assert!(!visible(&e), "{request:?}");
        feed(&mut e, "\x1b[0 q");
        assert!(!visible(&e), "{request:?}");
        feed(&mut e, request);
        feed(&mut e, "\x1b[?25h");
        assert!(visible(&e), "{request:?}");
        assert_eq!(shape(&e), want);
        feed(&mut e, "\x1b[?25l");
        assert_eq!(shape(&e), want);
    }
}

#[test]
fn a_change_of_shape_alone_changes_the_snapshot() {
    let mut e = emu("text");
    for request in ["\x1b[5 q", "\x1b[3 q", "\x1b[1 q"] {
        let before = e.snapshot(true);
        feed(&mut e, request);
        assert_ne!(before, e.snapshot(true), "{request:?}");
    }
    let before = e.snapshot(true);
    feed(&mut e, "\x1b[2 q");
    assert_eq!(before, e.snapshot(true), "blinking is not carried");
}

fn wait_until(s: &PtySession, what: &str, done: impl Fn(&ScreenSnapshot) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let snap = s.snapshot();
        if done(&snap) {
            return;
        }
        assert!(Instant::now() < end, "no {what}: {snap:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_real_session_passes_the_request_on() {
    // Every step changes the shape, so each wait proves that its own request arrived.
    let steps: [(&str, CursorShape); 8] = [
        ("\\x1b[5 q", Bar),
        ("\\x1b[3 q", Underline),
        ("\\x1b[0 q", Block),
        ("\\x1b[6 q", Bar),
        ("\\x1bc", Block),
        ("\\x1b]50;CursorShape=2\\x07", Underline),
        ("\\x1b]50;CursorShape=1\\x07", Bar),
        ("\\x1b[2 q", Block),
    ];
    // The program writes the next request for each key it gets.
    #[cfg(windows)]
    let (program, args) = (
        "node",
        [
            "-e".to_string(),
            format!(
                "const next = [{}]; process.stdin.setRawMode(true); \
                 process.stdin.on('data', () => process.stdout.write(next.shift() || '')); \
                 process.stdout.write('ready');",
                steps.map(|(request, _)| format!("'{request}'")).join(",")
            ),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "sh",
        [
            "-c".to_string(),
            format!(
                "printf ready; {} sleep 5",
                steps
                    .map(|(request, _)| {
                        // The shell's printf knows octal escapes only.
                        let octal = request.replace("\\x1b", "\\033").replace("\\x07", "\\007");
                        format!("read x; printf '{octal}';")
                    })
                    .join(" ")
            ),
        ],
    );
    let s = PtySession::spawn(PtyConfig {
        program: Some(program.to_string()),
        args: args.to_vec(),
        ..Default::default()
    })
    .unwrap();
    wait_until(&s, "ready", |snap| snap.lines.concat().contains("ready"));
    assert_eq!(s.snapshot().cursor_shape, Block);
    for (request, want) in steps {
        let before = s.generation();
        s.write_input(b"\r").unwrap();
        wait_until(&s, request, |snap| snap.cursor_shape == want);
        assert!(s.generation() > before, "{request}");
    }
}

#[test]
fn only_the_values_0_to_6_change_the_shape() {
    let mut e = emu("");
    let mut ran = 0;
    // Past 16 bits too, where a number that wrapped around would land on a known value.
    for n in (0..=300u64)
        .chain(65_530..=65_550)
        .chain([131_077, 4_294_967_301])
    {
        for (prior, before) in PRIORS {
            feed(&mut e, prior);
            feed(&mut e, &format!("\x1b[{n} q"));
            let want = match n {
                0..=2 => Block,
                3 | 4 => Underline,
                5 | 6 => Bar,
                _ => before,
            };
            assert_eq!(shape(&e), want, "{n} over {before:?}");
            ran += 1;
        }
    }
    assert_eq!(ran, 3 * (301 + 21 + 2));
}

#[test]
fn look_alike_requests_follow_the_library() {
    let table: [(&str, Option<CursorShape>); 20] = [
        ("\x1b[05 q", Some(Bar)),
        ("\x1b[0005 q", Some(Bar)),
        ("\x1b[;5 q", Some(Block)),
        ("\x1b[0;5 q", Some(Block)),
        ("\x1b[5:3 q", Some(Bar)),
        ("\x1b]50;CursorShape=12\x07", Some(Bar)),
        ("\x1b]50;CursorShape=1;more\x07", Some(Bar)),
        ("\x1b[?5 q", None),
        ("\x1b[>5 q", None),
        ("\x1b[=5 q", None),
        ("\x1b[5$q", None),
        ("\x1b[5  q", None),
        ("\x1b[5\x18 q", None),
        ("\x1b]50;CursorShape=\u{e9}\x07", None),
        ("\x1b]50;cursorshape=1\x07", None),
        ("\x1b]50; CursorShape=1\x07", None),
        ("\x1b]51;CursorShape=1\x07", None),
        ("\x1b[?12$p", None),
        ("5 q CursorShape=1", None),
        ("\x1b[?1049h\x1b[?1049l", None),
    ];
    for (seq, want) in table {
        for (prior, before) in PRIORS {
            let mut e = emu(prior);
            for byte in seq.as_bytes() {
                let _ = e.advance(std::slice::from_ref(byte));
            }
            assert_eq!(shape(&e), want.unwrap_or(before), "{seq:?} over {before:?}");
        }
    }
}

#[test]
fn a_shape_inside_a_synchronized_update_shows_with_the_update() {
    for end_by_program in [true, false] {
        let mut e = emu("\x1b[?2026h\x1b[5 q");
        assert_eq!(shape(&e), Block, "shown before the update ended");
        if end_by_program {
            feed(&mut e, "\x1b[?2026l");
        } else {
            let _ = e.flush_sync();
        }
        assert_eq!(shape(&e), Bar, "{end_by_program}");
    }
}
