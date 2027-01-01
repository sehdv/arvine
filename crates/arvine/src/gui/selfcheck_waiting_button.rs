//! Attack tests for the pure parts of the waiting list: hostile and padded texts, every minute
//! of the age, and the row order over many changes.

use super::*;

/// Unicode's line and paragraph ends (UAX 14, mandatory breaks).
const ENDS: [char; 7] = [
    '\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
];

/// Unicode's bidirectional controls (UAX 9), and two characters that take no room.
const UNSEEN: [char; 14] = [
    '\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}',
    '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{200b}', '\u{feff}',
];

/// Characters that may never stand between or around words and be seen.
fn blanks() -> Vec<char> {
    let controls = (0u32..=0x9f)
        .filter_map(char::from_u32)
        .filter(|c| c.is_control());
    let spaces = [' ', '\u{a0}', '\u{2003}', '\u{3000}'];
    controls.chain(UNSEEN).chain(spaces).collect()
}

fn is_blank(c: char) -> bool {
    c.is_control() || c.is_whitespace() || UNSEEN.contains(&c)
}

#[test]
fn every_mix_of_hostile_pieces_gives_one_safe_line() {
    let mut pieces: Vec<String> = blanks().iter().map(char::to_string).collect();
    pieces.extend(ENDS.iter().map(char::to_string));
    let words = ["", "a", "é", "漢", "🦀", "…", "\u{1b}[31m", "\r\n"];
    pieces.extend(words.map(str::to_string));
    pieces.push("x".repeat(CUT - 1));
    pieces.push(" ".repeat(CUT * 2));
    let mut cases = 0;
    for a in &pieces {
        for b in &pieces {
            for c in ["", "z", "\n", " ", "\u{202e}"] {
                let text = format!("{a}{b}{c}");
                let out = line(&text);
                cases += 1;
                assert!(
                    !out.chars()
                        .any(|c| c.is_control() || ENDS.contains(&c) || UNSEEN.contains(&c)),
                    "{text:?} -> {out:?}"
                );
                assert!(out.chars().count() <= CUT + 1, "{text:?} -> {out:?}");
                assert_eq!(out, out.trim(), "{text:?}");
                assert_eq!(line(&out), out, "{text:?}");
                let empty = text.chars().all(is_blank);
                assert_eq!(out.is_empty(), empty, "{text:?} -> {out:?}");
            }
        }
    }
    assert_eq!(cases, pieces.len() * pieces.len() * 5);
    assert!(pieces.len() > 80);
}

#[test]
fn blanks_around_a_short_text_neither_show_nor_count_as_cut_off() {
    // Programs pad their lines to the width of the terminal.
    let mut cases = 0;
    for word in ["done", "a", "漢字 ok", "Allow  this?"] {
        for blank in blanks() {
            for n in [0, 1, CUT - 4, CUT, CUT + 1, 500] {
                let pad = blank.to_string().repeat(n);
                // A control character that ends a line is not padding before the word.
                let before = if ENDS.contains(&blank) { "" } else { &pad };
                for text in [
                    format!("{before}{word}"),
                    format!("{word}{pad}"),
                    format!("{before}{word}{pad}"),
                    format!("\n{pad}\n{word}{pad}\nnext"),
                ] {
                    assert_eq!(line(&text), word, "{blank:?} {n}");
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 4 * blanks().len() * 6 * 4);
}

#[test]
fn ordinary_text_is_left_as_it_is() {
    for text in [
        "Allow this command?",
        "a  b   c",
        "C:\\Users\\a b\\file.rs:12",
        "<b>not markup</b> **nor this** &amp;",
        "שלום עולם",
        "مرحبا",
        "e\u{301} café",
        "👨\u{200d}👩\u{200d}👧 ✔\u{fe0f}",
        "می\u{200c}شود",
        "100% - 3/4 [ok] {x} 'y' \"z\"",
    ] {
        assert_eq!(line(text), text);
        assert_eq!(row_text(Some("title"), text), text);
        assert_eq!(row_text(Some(text), ""), text);
    }
}

#[test]
fn the_cut_falls_exactly_after_the_most_characters() {
    for c in ['a', 'é', '漢', '🦀', '…'] {
        for n in CUT - 2..=CUT + 3 {
            let text = c.to_string().repeat(n);
            let kept = c.to_string().repeat(n.min(CUT));
            let mark = if n > CUT { "…" } else { "" };
            assert_eq!(line(&text), format!("{kept}{mark}"), "{c} {n}");
        }
    }
}

#[test]
fn every_minute_and_hour_of_waiting_is_told() {
    let at = |secs| age(Some(Duration::from_secs(secs)));
    for secs in 0..60 {
        assert_eq!(at(secs), "now", "{secs}");
    }
    for m in 1..60 {
        for secs in [m * 60, m * 60 + 1, m * 60 + 59] {
            assert_eq!(at(secs), format!("{m} min"), "{secs}");
        }
    }
    for h in 1..200 {
        for secs in [h * 3600, h * 3600 + 60, h * 3600 + 3599] {
            assert_eq!(at(secs), format!("{h} h"), "{secs}");
        }
    }
}

#[test]
fn any_change_keeps_the_rows_that_stay_in_their_order() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let mut order: Vec<u64> = Vec::new();
    for step in 0..5000 {
        let mut now: Vec<u64> = (0..24).filter(|_| random(3) == 0).collect();
        for i in (1..now.len()).rev() {
            now.swap(i, random(i as u64 + 1) as usize);
        }
        let before = order.clone();
        keep_order(&mut order, &now);
        let stayed: Vec<u64> = before.iter().copied().filter(|k| now.contains(k)).collect();
        let new = now.iter().copied().filter(|k| !before.contains(k));
        let want: Vec<u64> = stayed.into_iter().chain(new).collect();
        assert_eq!(order, want, "step {step}: {before:?} then {now:?}");
        let (shown, more) = split(order.len());
        assert_eq!(shown + more, now.len(), "step {step}");
        assert!(shown <= 10 && (more == 0 || shown == 10), "step {step}");
    }
}
