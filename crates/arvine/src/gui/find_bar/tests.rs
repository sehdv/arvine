use super::*;
use crate::theme::{Appearance, UiPrefs};
use arvine_pty::{PtyConfig, PtySession};

fn themes() -> [Theme; 2] {
    [Appearance::Dark, Appearance::Light].map(|appearance| {
        Theme::from_prefs(UiPrefs {
            appearance,
            ..UiPrefs::default()
        })
    })
}

fn found(len: usize) -> Found {
    let matches = (0..len)
        .map(|i| Match {
            pieces: vec![Piece {
                row: len - i,
                start: 0,
                end: 1,
            }],
        })
        .collect();
    Found {
        matches,
        more: false,
        pushed: 0,
        scrollback_offset: 0,
    }
}

fn hits(rows: &[usize]) -> Vec<Match> {
    let piece = |&row| Piece {
        row,
        start: 0,
        end: 1,
    };
    let hit = |row| Match {
        pieces: vec![piece(row)],
    };
    rows.iter().map(hit).collect()
}

/// A full history: old hits drop, new ones come, and the current one stays the same line.
#[test]
fn a_held_current_match_follows_its_line_and_not_its_position() {
    const JUMP: u64 = 1 << 32;
    // (held, rows found, pushed, current afterwards, still held)
    type Case = (Option<u64>, &'static [usize], u64, Option<usize>, bool);
    let cases: [Case; 9] = [
        (Some(7), &[9, 6, 3], 7, Some(1), true),
        (Some(7), &[11, 8, 5, 2], 9, Some(1), true),
        (Some(7), &[8, 5, 2], 9, Some(0), true),
        (Some(7), &[5008, 4000], 5009, Some(0), true),
        (Some(7), &[9, 3], 9, Some(1), false),
        (Some(7), &[9, 6, 3], 7 + JUMP, Some(1), false),
        (Some(7), &[9, 6, 3], 6, Some(1), false),
        (Some(7), &[], 7, None, false),
        (None, &[11, 8, 5, 2], 9, Some(1), false),
    ];
    for (held, rows, pushed, current, still) in cases {
        let mut bar = FindBar::new(1, "x".into());
        bar.matches = hits(&[9, 6, 3]);
        bar.current = Some(1);
        bar.held = held;
        let found = Found {
            matches: hits(rows),
            more: false,
            pushed,
            scrollback_offset: 0,
        };
        bar.take(found, Go::Stay);
        let case = format!("{held:?} {rows:?} {pushed}");
        assert_eq!(bar.current, current, "{case}");
        assert_eq!(bar.held, still.then_some(pushed), "{case}");
    }
}

#[test]
fn a_step_starts_from_the_line_of_the_current_match() {
    for (go, want) in [(Go::Older, 0), (Go::Newer, 2), (Go::Newest, 3)] {
        let mut bar = FindBar::new(1, "x".into());
        bar.matches = hits(&[9, 6, 3]);
        bar.current = Some(2);
        bar.held = Some(0);
        // Three new lines and one new hit; the current one is now second from the oldest.
        let found = Found {
            matches: hits(&[9, 6, 3, 0]),
            more: false,
            pushed: 3,
            scrollback_offset: 0,
        };
        bar.take(found, go);
        let from = 1;
        let want = if go == Go::Newest {
            want
        } else {
            from + want - 1
        };
        assert_eq!(bar.current, Some(want), "{go:?}");
    }
}

/// A program that prints `n` numbered hit lines for each line `n` it reads.
fn counting(scrollback_lines: usize) -> PtySession {
    let js = "let n=0;process.stdin.setRawMode(true);process.stdin.on('data',d=>{let s='';\
              for(let i=0;i<parseInt(d);i++)s+='hit '+(n++)+'.\\r\\n';\
              process.stdout.write(s)});process.stdout.write('ready\\r\\n');\
              setTimeout(()=>process.exit(),120000)";
    let session = PtySession::spawn(PtyConfig {
        program: Some("node".to_string()),
        args: vec!["-e".to_string(), js.to_string()],
        cols: 40,
        rows: 10,
        scrollback_lines,
        ..Default::default()
    })
    .expect("node must start in a pseudo-terminal");
    wait_for(&session, "ready");
    session
}

fn wait_for(session: &PtySession, text: &str) {
    let until = Instant::now() + Duration::from_secs(30);
    while !session.tail(20).iter().any(|line| line.contains(text)) {
        assert!(
            Instant::now() < until,
            "no {text:?}: {:?}",
            session.tail(20)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Has `lines` more lines printed; `total` counts them all.
fn print(session: &PtySession, lines: usize, total: &mut usize) {
    session
        .write_input(format!("{lines}\r").as_bytes())
        .expect("the running program must take input");
    *total += lines;
    wait_for(session, &format!("hit {}.", *total - 1));
    settle(session);
}

/// Waits until the output rests: the break after a line may arrive in pieces after its text.
pub fn settle(session: &PtySession) {
    let until = Instant::now() + Duration::from_secs(30);
    let mut seen = None;
    while seen != Some(session.generation()) {
        assert!(Instant::now() < until, "the output never rests");
        seen = Some(session.generation());
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The text of the line the view shows as the current match.
fn current_line(bar: &FindBar, session: &PtySession) -> Option<String> {
    let snap = session.snapshot();
    let marks = bar.current_marks(&snap, true);
    marks.first().map(|p| snap.lines[p.row].clone())
}

#[test]
fn a_hit_stays_in_view_and_current_while_output_arrives() {
    // (history limit, lines before the jump, steps from the newest hit)
    let cases = [
        (1000, 5, 0),
        (1000, 5, 4),
        (1000, 40, 0),
        (1000, 40, 4),
        (1000, 40, 8),
        (1000, 40, 30),
        (60, 100, 3),
    ];
    for (limit, first, steps) in cases {
        let session = counting(limit);
        let mut total = 0;
        print(&session, first, &mut total);
        let mut bar = FindBar::new(1, "hit".into());
        bar.search(&session, Go::Newest);
        for _ in 0..steps {
            bar.search(&session, Go::Older);
        }
        let want = current_line(&bar, &session);
        assert_eq!(want, Some(format!("hit {}.", first - 1 - steps)));
        // Line by line, then more than a screen at once.
        for lines in [1, 1, 1, 30] {
            print(&session, lines, &mut total);
            bar.search(&session, Go::Stay);
            let case = format!("{limit} {first} {steps} after {total}");
            assert_eq!(current_line(&bar, &session), want, "{case}");
            assert_eq!(bar.matches.len(), total.min(limit + 9), "{case}");
        }
    }
}

#[test]
fn a_current_mark_stays_on_output_that_is_not_searched_yet() {
    let session = counting(1000);
    let mut total = 0;
    print(&session, 40, &mut total);
    let mut bar = FindBar::new(1, "hit".into());
    bar.search(&session, Go::Newest);
    print(&session, 25, &mut total);
    let snap = session.snapshot();
    let marks = bar.current_marks(&snap, false);
    assert_eq!(marks.len(), 1);
    assert_eq!(snap.lines[marks[0].row], "hit 39.");
}

#[test]
fn a_user_who_scrolls_away_is_left_there_until_the_next_step() {
    let session = counting(1000);
    let mut total = 0;
    print(&session, 40, &mut total);
    let mut bar = FindBar::new(1, "hit".into());
    bar.search(&session, Go::Newest);
    print(&session, 20, &mut total);
    session.scroll_to_bottom();
    for _ in 0..2 {
        print(&session, 20, &mut total);
        bar.search(&session, Go::Stay);
        assert_eq!(session.scrollback_offset(), 0);
        assert_eq!(bar.held, None);
    }
    bar.search(&session, Go::Older);
    let want = current_line(&bar, &session);
    assert!(want.is_some());
    print(&session, 30, &mut total);
    bar.search(&session, Go::Stay);
    assert_eq!(current_line(&bar, &session), want);
}

#[test]
fn a_hit_that_is_gone_releases_the_view_without_a_jump() {
    let session = counting(20);
    let mut total = 0;
    print(&session, 15, &mut total);
    let mut bar = FindBar::new(1, "hit".into());
    bar.search(&session, Go::Newest);
    // Past the history limit.
    print(&session, 80, &mut total);
    bar.search(&session, Go::Stay);
    assert_eq!(bar.held, None);
    let offset = session.scrollback_offset();
    let generation = session.generation();
    bar.search(&session, Go::Stay);
    assert_eq!(session.scrollback_offset(), offset);
    assert_eq!(session.generation(), generation, "a search redraws");
}

#[test]
fn no_hit_holds_nothing_and_the_output_is_followed() {
    for text in ["", "absent"] {
        let session = counting(1000);
        let mut total = 0;
        print(&session, 5, &mut total);
        let mut bar = FindBar::new(1, "hit".into());
        bar.search(&session, Go::Newest);
        bar.field.text = text.into();
        bar.search(&session, Go::Newest);
        print(&session, 30, &mut total);
        assert_eq!(session.scrollback_offset(), 0, "{text:?}");
        assert_eq!(bar.held, None, "{text:?}");
    }
}

#[test]
fn jumps_wrap_and_new_output_keeps_the_position_from_the_oldest() {
    // (current before, matches found, jump, current after)
    let cases = [
        (None, 0, Go::Newest, None),
        (None, 0, Go::Older, None),
        (Some(3), 0, Go::Stay, None),
        (None, 5, Go::Newest, Some(4)),
        (Some(1), 5, Go::Newest, Some(4)),
        (None, 5, Go::Older, Some(4)),
        (None, 5, Go::Stay, Some(4)),
        (Some(4), 5, Go::Older, Some(3)),
        (Some(0), 5, Go::Older, Some(4)),
        (Some(4), 5, Go::Newer, Some(0)),
        (Some(1), 5, Go::Newer, Some(2)),
        (Some(0), 1, Go::Older, Some(0)),
        (Some(0), 1, Go::Newer, Some(0)),
        (Some(2), 9, Go::Stay, Some(2)),
        (Some(8), 3, Go::Stay, Some(2)),
        (Some(8), 3, Go::Older, Some(1)),
        (Some(8), 3, Go::Newer, Some(0)),
    ];
    for (before, len, go, after) in cases {
        let mut bar = FindBar::new(1, "x".into());
        bar.current = before;
        bar.take(found(len), go);
        assert_eq!(bar.current, after, "{before:?} {len} {go:?}");
        assert_eq!(bar.current_pieces().len(), usize::from(after.is_some()));
    }
}

#[test]
fn the_counter_counts_from_the_oldest() {
    // (text, matches, more, current, counter)
    let cases = [
        ("", 0, false, None, ""),
        ("a", 0, false, None, "No match"),
        ("a", 27, false, Some(2), "3 of 27"),
        ("a", 27, false, Some(26), "27 of 27"),
        ("a", 10_000, false, Some(9_999), "10000 of 10000"),
        ("a", 10_000, true, Some(2), "3 of 10,000+"),
    ];
    for (text, len, more, current, want) in cases {
        let mut bar = FindBar::new(1, text.into());
        bar.take(Found { more, ..found(len) }, Go::Newest);
        bar.current = current;
        assert_eq!(bar.counter(), want);
    }
}

fn segment(text: &str, fg: u32, bg: Option<u32>, style: u8) -> Segment {
    Segment {
        text: text.into(),
        fg: rgba(fg),
        bg: bg.map(rgba),
        bold: style & 1 != 0,
        italic: style & 2 != 0,
        underline: style & 4 != 0,
    }
}

/// Each char with its column and its look.
fn cells(row: &[Segment]) -> Vec<(char, usize, Segment)> {
    let mut column = 0;
    let mut out = Vec::new();
    for s in row {
        for ch in s.text.chars() {
            let width = cell_width(ch);
            let at = if width == 0 {
                out.last()
                    .map_or(0, |(_, at, _): &(char, usize, Segment)| *at)
            } else {
                column
            };
            column += width;
            out.push((ch, at, segment_look(s)));
        }
    }
    out
}

fn segment_look(s: &Segment) -> Segment {
    Segment {
        text: String::new(),
        ..s.clone()
    }
}

#[test]
fn marks_cover_exactly_the_matched_cells() {
    let row = [
        segment("ab", 0xeeeeeeff, None, 0),
        segment("界c", 0xff0000ff, Some(0x0000ffff), 3),
        segment("e\u{301}", 0x00ff00ff, None, 4),
        segment("f漢g", 0xeeeeeeff, Some(0x101010ff), 1),
    ];
    let width: usize = row
        .iter()
        .flat_map(|s| s.text.chars())
        .map(cell_width)
        .sum();
    for t in themes() {
        for start in 0..width + 3 {
            for end in start + 1..width + 4 {
                for current in [false, true] {
                    let piece = Piece {
                        row: 1,
                        start: start as u16,
                        end: end as u16,
                    };
                    let mut rows = vec![row.to_vec(), row.to_vec()];
                    lay_marks(&mut rows, &[(piece, current)], &t);
                    assert_eq!(rows[0], row, "another row changed");
                    let got = cells(&rows[1]);
                    let want = cells(&row);
                    assert_eq!(got.len(), want.len());
                    for ((ch, at, got), (was, _, plain)) in got.into_iter().zip(want) {
                        assert_eq!(ch, was);
                        let hit = start < at + cell_width(ch).max(1) && end > at;
                        let case = format!("{ch:?} at {at} in {start}..{end}");
                        if !hit {
                            assert_eq!(got, plain, "{case}");
                            continue;
                        }
                        assert_eq!(got.bg, Some(mark_color(current, t.light)), "{case}");
                        assert_eq!(
                            (got.bold, got.italic, got.underline),
                            (plain.bold, plain.italic, plain.underline),
                            "{case}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn the_current_mark_wins_and_neighbours_stay_apart() {
    let t = themes()[0];
    let piece = |start, end| Piece { row: 0, start, end };
    let mut rows = vec![vec![segment("abcdef", 0xeeeeeeff, None, 0)]];
    let marks = [
        (piece(0, 2), false),
        (piece(2, 4), false),
        (piece(2, 4), true),
    ];
    lay_marks(&mut rows, &marks, &t);
    let got: Vec<_> = rows[0].iter().map(|s| (s.text.as_str(), s.bg)).collect();
    let (quiet, strong) = (mark_color(false, false), mark_color(true, false));
    assert_eq!(
        got,
        [("ab", Some(quiet)), ("cd", Some(strong)), ("ef", None)]
    );
}

#[test]
fn a_wrapped_match_is_marked_on_both_rows() {
    let snap = ScreenSnapshot {
        cursor_shape: arvine_pty::CursorShape::Block,
        cols: 4,
        rows: 2,
        lines: vec!["ab界".into(), "cd".into()],
        styled_lines: vec![Vec::new(), Vec::new()],
        wrapped: vec![true, false],
        cursor_row: 0,
        cursor_col: 0,
        cursor_visible: false,
        scrollback_offset: 0,
        alive: true,
    };
    let marks: Vec<_> = find_in_snapshot(&snap, "界c", cell_width)
        .matches
        .into_iter()
        .flat_map(|m| m.pieces)
        .map(|p| (p, false))
        .collect();
    let mut rows = ["ab界", "cd"].map(|l| vec![segment(l, 0xeeeeeeff, None, 0)]);
    lay_marks(&mut rows, &marks, &themes()[0]);
    let marked = rows.map(|row| {
        row.iter()
            .filter(|s| s.bg.is_some())
            .map(|s| s.text.clone())
            .collect::<String>()
    });
    assert_eq!(marked, ["界", "c"]);
}

fn contrast(a: Rgba, b: Rgba) -> f32 {
    let luminance = |c: Rgba| {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn marked_text_reads_and_hidden_text_stays_hidden() {
    for t in themes() {
        let mut colors: Vec<Rgba> = (0..16).map(|i| t.ansi(i)).collect();
        colors.extend([t.text_primary(), t.text_muted(), t.bg_base()]);
        colors.extend((0..=255).step_by(15).map(|v| rgba(v * 0x0101_0100 + 0xff)));
        for current in [false, true] {
            for &fg in &colors {
                let plain = Segment {
                    fg,
                    ..segment("x", 0, None, 0)
                };
                let got = look(&plain, Some(current), &t);
                let bg = mark_color(current, t.light);
                assert!(contrast(got.fg, bg) >= 3.0, "{fg:?} current {current}");
                if contrast(fg, bg) >= 3.0 {
                    assert_eq!(got.fg, fg, "a readable color stays");
                }
                let hidden = Segment {
                    bg: Some(fg),
                    ..plain
                };
                let got = look(&hidden, Some(current), &t);
                assert_eq!(Some(got.fg), got.bg, "{fg:?}");
            }
        }
    }
}

#[test]
fn the_marks_differ_from_each_other_and_from_the_selection() {
    for t in themes() {
        let (quiet, strong) = (mark_color(false, t.light), mark_color(true, t.light));
        let selected = t.selection().0;
        assert!(contrast(quiet, strong) >= 3.0);
        assert!(contrast(strong, selected) >= 3.0);
        assert!(quiet != selected);
        for c in [quiet, strong] {
            assert!(c.r == c.g && c.g == c.b, "neutral");
        }
    }
}

#[test]
fn a_match_is_placed_in_the_view_it_is_in() {
    let piece = |row| Piece {
        row,
        start: 1,
        end: 2,
    };
    // (row above the bottom, scrolled back, rows of the view, row of the view)
    let cases = [
        (0, 0, 10, Some(9)),
        (9, 0, 10, Some(0)),
        (10, 0, 10, None),
        (0, 1, 10, None),
        (5, 5, 10, Some(9)),
        (14, 5, 10, Some(0)),
        (15, 5, 10, None),
        (0, 0, 0, None),
    ];
    for (row, offset, lines, want) in cases {
        let got = in_view(piece(row), offset, lines);
        assert_eq!(got, want.map(piece), "{row} {offset} {lines}");
    }
}

#[test]
fn the_field_types_pastes_and_replaces_a_selected_text() {
    let full = "a".repeat(MAX_CHARS);
    // (text, selected, key, key char, control and alt, text after)
    let keys = [
        ("ab", false, "c", Some("c"), (false, false), "abc"),
        ("ab", false, "space", Some(" "), (false, false), "ab "),
        ("ab", false, "space", None, (false, false), "ab "),
        ("ab", false, "backspace", None, (false, false), "a"),
        ("a b", false, "backspace", None, (true, false), "a "),
        ("ab", false, "q", Some("@"), (true, true), "ab@"),
        ("ab", false, "tab", Some("\t"), (false, false), "ab"),
        ("ab", false, "home", None, (false, false), "ab"),
        ("ab", true, "c", Some("c"), (false, false), "c"),
        ("ab", true, "backspace", None, (false, false), ""),
        ("ab", true, "home", None, (false, false), "ab"),
        (&full, false, "c", Some("c"), (false, false), &full),
    ];
    for (before, selected, key, key_char, (control, alt), after) in keys {
        let mut field = Field {
            text: before.into(),
            selected,
        };
        let changed = field.key(key, key_char, control, alt);
        assert_eq!(field.text, after, "{key} on {selected}");
        assert_eq!(changed, before != after, "{key}");
    }
    // (text, selected, pasted, text after)
    let pastes = [
        ("ab", false, "cd", "abcd"),
        ("ab", false, "cd\nrm -rf\n", "abcd"),
        ("ab", false, "cd\r\nef", "abcd"),
        ("ab", false, "c\x1b\td", "abcd"),
        ("ab", false, "\nef", "ab"),
        ("ab", false, "", "ab"),
        ("ab", true, "cd", "cd"),
        ("ab", true, "", "ab"),
    ];
    for (before, selected, pasted, after) in pastes {
        let mut field = Field {
            text: before.into(),
            selected,
        };
        field.paste(pasted);
        assert_eq!(field.text, after, "{pasted:?}");
    }
    let mut field = Field {
        text: String::new(),
        selected: false,
    };
    field.paste(&"é".repeat(MAX_CHARS + 9));
    assert_eq!(field.text.chars().count(), MAX_CHARS);
}

#[test]
fn keys_of_the_bar() {
    use BarKey::*;
    // (key, key char, control, shift, alt, leader armed, what happens)
    let cases = [
        ("escape", None, false, false, false, false, Close),
        ("enter", None, false, false, false, false, Older),
        ("enter", None, false, true, false, false, Newer),
        ("up", None, false, false, false, false, Older),
        ("down", None, false, false, false, false, Newer),
        ("f", Some("F"), true, true, false, false, SelectAll),
        ("v", None, true, false, false, false, Paste),
        ("y", None, true, true, false, false, Paste),
        ("insert", None, false, true, false, false, Paste),
        ("v", Some("v"), false, false, false, true, Paste),
        ("a", Some("a"), false, false, false, false, Type),
        ("a", Some("A"), false, true, false, false, Type),
        ("q", Some("@"), true, false, true, false, Type),
        ("space", Some(" "), false, false, false, false, Type),
        ("backspace", None, true, false, false, false, Type),
        ("n", None, true, true, false, false, Pass),
        ("c", None, true, true, false, false, Pass),
        ("pageup", None, false, true, false, false, Pass),
        ("space", None, true, false, false, false, Pass),
        ("i", Some("i"), false, false, false, true, Pass),
        ("space", None, true, false, false, true, Swallow),
        ("c", None, true, false, false, false, Swallow),
        ("v", None, true, true, false, false, Swallow),
        ("f", Some("f"), false, false, true, false, Swallow),
    ];
    for (key, key_char, control, shift, alt, armed, want) in cases {
        let got = bar_key(key, key_char, control, shift, alt, armed);
        assert_eq!(got, want, "{key} {control} {shift} {alt} {armed}");
    }
}

/// The app gets only what writes nothing to the program.
#[test]
fn no_key_reaches_the_program() {
    let keys = [
        "a",
        "f",
        "v",
        "y",
        "i",
        "h",
        "space",
        "enter",
        "escape",
        "backspace",
        "tab",
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "delete",
        "insert",
        "pageup",
        "pagedown",
        "f5",
        "[",
        "2",
        "-",
    ];
    for key in keys {
        for mods in 0..16u8 {
            let [control, shift, alt, armed] = [1, 2, 4, 8].map(|bit| mods & bit != 0);
            for key_char in [None, Some(key)] {
                if bar_key(key, key_char, control, shift, alt, armed) != BarKey::Pass {
                    continue;
                }
                // Armed, the app runs a leader action or drops the key.
                let writes = matches!(
                    map_keystroke(key, key_char, control, shift, alt),
                    InputAction::WritePty(_)
                );
                assert!(
                    armed || !writes || is_leader(key, control, shift, alt),
                    "{key} {mods}"
                );
            }
        }
    }
}

/// Every run of jumps and new results against a plain list of positions.
#[test]
fn attack_jumps_against_a_list_model() {
    let goes = [Go::Newest, Go::Older, Go::Newer, Go::Stay];
    let steps: Vec<(Go, usize)> = goes
        .into_iter()
        .flat_map(|go| [0, 1, 2, 3, 7].map(|len| (go, len)))
        .collect();
    let mut runs = 0;
    for n in 0..steps.len().pow(4) {
        let mut bar = FindBar::new(1, "x".into());
        let mut model: Option<usize> = None;
        let mut trail = Vec::new();
        for digit in 0..4 {
            let (go, len) = steps[n / steps.len().pow(digit) % steps.len()];
            trail.push((go, len));
            let list: Vec<usize> = (0..len).collect();
            model = match (list.last(), model) {
                (None, _) => None,
                (Some(&last), None) => Some(last),
                (Some(&last), Some(at)) => {
                    let kept = list.get(at).copied().unwrap_or(last);
                    Some(match go {
                        Go::Newest => last,
                        Go::Stay => kept,
                        Go::Older => *list[..kept].last().unwrap_or(&last),
                        Go::Newer => *list.get(kept + 1).unwrap_or(&0),
                    })
                }
            };
            bar.take(found(len), go);
            assert_eq!(bar.current, model, "{trail:?}");
            let want = model.map_or("No match".into(), |i| format!("{} of {len}", i + 1));
            assert_eq!(bar.counter(), want, "{trail:?}");
            runs += 1;
        }
    }
    assert_eq!(runs, 4 * 20 * 20 * 20 * 20);
}

/// The strings of up to `len` letters of `letters`.
fn words(letters: &[&str], len: u32) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut from = 0;
    for _ in 0..len {
        let to = all.len();
        for i in from..to {
            for letter in letters {
                all.push(format!("{}{letter}", all[i]));
            }
        }
        from = to;
    }
    all
}

/// Which chars the pieces mark, worked out cell by cell; a combining mark follows its base.
fn naive(line: &str, pieces: &[(Piece, bool)]) -> Vec<Option<bool>> {
    let mut cells: Vec<Option<bool>> = Vec::new();
    let mut owners = Vec::new();
    for ch in line.chars() {
        let first = cells.len();
        for column in first..first + cell_width(ch) {
            let here = pieces
                .iter()
                .filter(|(p, _)| (usize::from(p.start)..usize::from(p.end)).contains(&column));
            cells.push(here.map(|&(_, current)| current).max());
        }
        if cells.len() > first {
            owners.push(cells[first..].iter().copied().max().flatten());
        } else {
            owners.push(owners.last().copied().flatten());
        }
    }
    owners
}

#[test]
fn attack_marks_on_every_split_and_every_pair_of_pieces() {
    let t = themes()[0];
    let lines = words(&["a", "漢", "\u{301}", " "], 4);
    let mut cases = 0;
    for line in &lines {
        let width: usize = line.chars().map(cell_width).sum();
        let spans: Vec<(u16, u16)> = (0..width as u16 + 1)
            .flat_map(|a| (a + 1..width as u16 + 2).map(move |b| (a, b)))
            .collect();
        let cuts: Vec<usize> = line
            .char_indices()
            .map(|(i, _)| i)
            .chain([line.len()])
            .collect();
        for (n, &(start, end)) in spans.iter().enumerate() {
            let other = spans[(n * 7 + 3) % spans.len()];
            for current in [false, true] {
                let marks = [
                    (Piece { row: 0, start, end }, current),
                    (
                        Piece {
                            row: 0,
                            start: other.0,
                            end: other.1,
                        },
                        !current,
                    ),
                ];
                let want = naive(line, &marks);
                for &cut in &cuts {
                    let mut rows = vec![vec![
                        segment(&line[..cut], 0xeeeeeeff, None, 0),
                        segment(&line[cut..], 0xeeeeeeff, Some(0x111111ff), 1),
                    ]];
                    lay_marks(&mut rows, &marks, &t);
                    let got = cells(&rows[0]);
                    let text: String = got.iter().map(|c| c.0).collect();
                    assert_eq!(&text, line, "cut {cut} {marks:?}");
                    let mut at = 0;
                    for ((ch, _, look), want) in got.iter().zip(&want) {
                        let tail = at >= cut;
                        at += ch.len_utf8();
                        let bg = want
                            .map(|current| mark_color(current, false))
                            .or(tail.then(|| rgba(0x111111ff)));
                        let case = format!("{line:?} cut {cut} {marks:?}");
                        assert_eq!((look.bg, look.bold), (bg, tail), "{case}");
                    }
                    cases += 1;
                }
            }
        }
    }
    assert!(cases > 20_000, "{cases}");
}

/// Real terminal output in several colors, searched for every part of itself.
#[test]
fn attack_marks_agree_with_the_emulator_and_the_search() {
    let letters = [
        "a",
        "B",
        "漢",
        "e\u{301}",
        "❤\u{fe0f}",
        "👨\u{200d}👩",
        "ｱ",
        "🎉",
    ];
    let t = themes()[0];
    let mut cases = 0;
    for word in words(&letters, 3).iter().skip(1) {
        let colored: String = word
            .chars()
            .enumerate()
            .map(|(i, c)| match cell_width(c) {
                0 => c.to_string(),
                _ => format!("\x1b[{}m{c}", 31 + i % 3),
            })
            .collect();
        let spans = arvine_pty::render_ansi_spans(colored.as_bytes(), 40, 1);
        let line: String = spans[0].iter().map(|s| s.text.as_str()).collect();
        let snap = ScreenSnapshot {
            cursor_shape: arvine_pty::CursorShape::Block,
            cols: 40,
            rows: 1,
            lines: vec![line.clone()],
            styled_lines: spans.clone(),
            wrapped: vec![false],
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: false,
            scrollback_offset: 0,
            alive: true,
        };
        let chars: Vec<char> = line.chars().collect();
        for from in 0..chars.len() {
            for to in from + 1..=chars.len() {
                let query: String = chars[from..to].iter().collect();
                if cell_width(chars[from]) == 0 {
                    continue; // starts inside a cell
                }
                let exact = query.chars().any(char::is_uppercase);
                let fold = |s: &str| {
                    if exact {
                        s.to_string()
                    } else {
                        s.to_lowercase()
                    }
                };
                let hits: Vec<(Piece, bool)> = fold(&line)
                    .match_indices(&fold(&query))
                    .map(|(at, hit)| {
                        let cells =
                            |end: usize| -> usize { line[..end].chars().map(cell_width).sum() };
                        // A part of a cell's chars still marks the whole cell.
                        let tail = line[at + hit.len()..]
                            .chars()
                            .take_while(|&c| cell_width(c) == 0);
                        let end = at + hit.len() + tail.map(char::len_utf8).sum::<usize>();
                        let piece = Piece {
                            row: 0,
                            start: cells(at) as u16,
                            end: cells(end) as u16,
                        };
                        (piece, false)
                    })
                    .collect();
                let drawn: Vec<(Piece, bool)> = find_in_snapshot(&snap, &query, cell_width)
                    .matches
                    .into_iter()
                    .flat_map(|m| m.pieces)
                    .map(|p| (p, false))
                    .collect();
                let mut rows = vec![spans[0]
                    .iter()
                    .map(|s| segment(&s.text, 0xeeeeeeff, None, 0))
                    .collect::<Vec<_>>()];
                lay_marks(&mut rows, &drawn, &t);
                let got: Vec<bool> = cells(&rows[0]).iter().map(|c| c.2.bg.is_some()).collect();
                let want: Vec<bool> = naive(&line, &hits).iter().map(Option::is_some).collect();
                assert_eq!(got, want, "{query:?} in {line:?}");
                cases += 1;
            }
        }
    }
    assert!(cases > 2_000, "{cases}");
}

/// As it shows on screen: a see-through text color is mixed with the mark under it.
fn shown(fg: Rgba, bg: Rgba) -> Rgba {
    let mix = |a: f32, b: f32| a * fg.a + b * (1. - fg.a);
    Rgba {
        r: mix(fg.r, bg.r),
        g: mix(fg.g, bg.g),
        b: mix(fg.b, bg.b),
        a: 1.,
    }
}

#[test]
fn attack_marked_text_reads_under_every_look_of_the_app() {
    let mut cases = 0;
    for appearance in [Appearance::Dark, Appearance::Light] {
        for frosted in [false, true] {
            for opacity_pct in [0, 20, 50, 80, 100] {
                let t = Theme::from_prefs(UiPrefs {
                    appearance,
                    frosted,
                    opacity_pct,
                    ..UiPrefs::default()
                });
                let mut colors: Vec<Rgba> = (0..16).map(|i| t.ansi(i)).collect();
                colors.extend([
                    t.text_primary(),
                    t.text_secondary(),
                    t.text_muted(),
                    t.bg_base(),
                    t.bg_pane(),
                    t.selection().0,
                    t.selection().1,
                    t.border_focus(),
                ]);
                for &fg in &colors {
                    for bg in colors.iter().map(|&c| Some(c)).chain([None]) {
                        for current in [false, true] {
                            let plain = Segment {
                                fg,
                                bg,
                                ..segment("x", 0, None, 0)
                            };
                            let got = look(&plain, Some(current), &t);
                            let mark = mark_color(current, t.light);
                            let case =
                                format!("{appearance:?} {frosted} {opacity_pct} {fg:?} {bg:?}");
                            if bg == Some(fg) {
                                assert_eq!(got.fg, mark, "{case}");
                            } else {
                                let ratio = contrast(shown(got.fg, mark), mark);
                                assert!(ratio >= 3.0, "{ratio} {case}");
                            }
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 2 * 2 * 5 * 24 * 25 * 2);
}

#[test]
fn attack_paste_and_typing_keep_one_clean_line() {
    let letters = [
        "a", "b", "é", "漢", "\n", "\r", "\t", "\x1b", "\0", "\u{85}", " ",
    ];
    let full = "a".repeat(MAX_CHARS);
    let near = "a".repeat(MAX_CHARS - 1);
    let mut cases = 0;
    for pasted in words(&letters, 3) {
        for before in ["", "ab", near.as_str(), full.as_str()] {
            for selected in [false, true] {
                let line: Vec<char> = pasted
                    .chars()
                    .take_while(|&c| c != '\n' && c != '\r')
                    .filter(|&c| !c.is_control())
                    .collect();
                let kept = if selected && !line.is_empty() {
                    ""
                } else {
                    before
                };
                let want: String = kept.chars().chain(line).take(MAX_CHARS).collect();
                let mut field = Field {
                    text: before.into(),
                    selected,
                };
                let changed = field.paste(&pasted);
                assert_eq!(field.text, want, "{pasted:?} {selected}");
                assert_eq!(changed, want != before, "{pasted:?} {selected} {before:.3}");
                let changed = field.key("x", Some(&pasted), false, false);
                assert!(!field.text.chars().any(char::is_control), "{pasted:?}");
                assert!(field.text.chars().count() <= MAX_CHARS);
                assert_eq!(changed, field.text != want, "{pasted:?} typed");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, (1 + 11 + 121 + 1331) * 8);
}

#[test]
fn attack_no_key_hands_the_program_anything() {
    let mut keys: Vec<String> = ('!'..='~').map(String::from).collect();
    keys.extend(
        [
            "space",
            "enter",
            "escape",
            "backspace",
            "tab",
            "up",
            "down",
            "left",
            "right",
            "home",
            "end",
            "delete",
            "insert",
            "pageup",
            "pagedown",
            "f1",
            "f12",
            "é",
            "",
        ]
        .map(String::from),
    );
    let mut cases = 0;
    for key in &keys {
        for mods in 0..16u8 {
            let [control, shift, alt, armed] = [1, 2, 4, 8].map(|bit| mods & bit != 0);
            for key_char in [None, Some(key.as_str()), Some("€"), Some("")] {
                cases += 1;
                if bar_key(key, key_char, control, shift, alt, armed) != BarKey::Pass {
                    continue;
                }
                let plain = !(control || shift || alt);
                // What `handle_key_down` does with a key the bar lets through.
                let action = if armed {
                    leader_action(key)
                        .filter(|_| plain)
                        .map_or(InputAction::Ignore, InputAction::Shortcut)
                } else if is_leader(key, control, shift, alt) {
                    InputAction::Ignore
                } else {
                    map_keystroke(key, key_char, control, shift, alt)
                };
                let writes = matches!(
                    action,
                    InputAction::WritePty(_) | InputAction::Shortcut(AppShortcut::PasteClipboard)
                );
                assert!(!writes, "{key} {mods} {key_char:?}");
            }
        }
    }
    assert_eq!(cases, keys.len() * 16 * 4);
}

#[test]
fn attack_a_match_is_shown_where_the_view_has_it() {
    for offset in 0..12 {
        for lines in 0..6 {
            // For each row of the view, how far it is above the last screen row.
            let view: Vec<usize> = (offset..offset + lines).rev().collect();
            for row in 0..30 {
                let piece = Piece {
                    row,
                    start: 2,
                    end: 5,
                };
                let want = view
                    .iter()
                    .position(|&above| above == row)
                    .map(|row| Piece { row, ..piece });
                assert_eq!(
                    in_view(piece, offset, lines),
                    want,
                    "{row} {offset} {lines}"
                );
            }
        }
    }
}
