//! Emoji built from joined characters are shown whole; every other joiner is marked.

use std::process::Command;

use arvine::repo_files::read;
use tempfile::TempDir;

const MAX_CHARS: usize = 2_000;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const ZWJ: char = '\u{200d}';
const MARK: char = '\u{fffd}';

/// Joined emoji, each one a full sequence from Unicode's list.
const EMOJI: &[&str] = &[
    // Families.
    "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}",
    "\u{1f469}\u{200d}\u{1f467}",
    // Professions, with skin tones and gender signs.
    "\u{1f469}\u{200d}\u{1f4bb}",
    "\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}",
    "\u{1f468}\u{1f3ff}\u{200d}\u{2695}\u{fe0f}",
    "\u{1f9d1}\u{1f3fb}\u{200d}\u{2708}\u{fe0f}",
    "\u{1f3c3}\u{200d}\u{2640}\u{fe0f}",
    "\u{26f9}\u{fe0f}\u{200d}\u{2642}\u{fe0f}",
    // Flags.
    "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
    "\u{1f3f3}\u{fe0f}\u{200d}\u{26a7}\u{fe0f}",
    "\u{1f3f4}\u{200d}\u{2620}\u{fe0f}",
    "\u{1f1e9}\u{1f1ea}",
    // Heart on fire, kiss, hair, black bird, arrows.
    "\u{2764}\u{fe0f}\u{200d}\u{1f525}",
    "\u{1f469}\u{200d}\u{2764}\u{fe0f}\u{200d}\u{1f48b}\u{200d}\u{1f468}",
    "\u{1f468}\u{200d}\u{1f9b0}",
    "\u{1f426}\u{200d}\u{2b1b}",
    "\u{1f642}\u{200d}\u{2194}\u{fe0f}",
    "\u{1f6b6}\u{200d}\u{27a1}\u{fe0f}",
];

/// The lines and the cut flag of a file that holds `bytes`, in a new repository.
fn read_bytes(bytes: &[u8]) -> (Vec<String>, bool) {
    let dir = TempDir::new().expect("folder");
    let made = Command::new("git")
        .arg("-C")
        .arg(dir.path())
        .args(["init", "-q"])
        .status()
        .expect("run git");
    assert!(made.success());
    std::fs::write(dir.path().join("f.txt"), bytes).expect("write");
    let text = read(dir.path(), "f.txt").expect("read");
    (text.lines, text.cut)
}

/// Checks all lines in one file, so that one repository serves a whole table.
fn check(cases: &[(String, String)]) {
    let file: String = cases.iter().map(|(line, _)| format!("{line}\n")).collect();
    let (lines, cut) = read_bytes(file.as_bytes());
    assert!(!cut);
    assert_eq!(lines.len(), cases.len());
    for (got, (line, want)) in lines.iter().zip(cases) {
        assert_eq!(got, want, "{line:?}");
    }
}

fn marked(line: &str) -> String {
    line.replace(ZWJ, "\u{fffd}")
}

#[test]
fn joined_emoji_are_shown_whole() {
    let mut cases: Vec<String> = Vec::new();
    for emoji in EMOJI {
        cases.push((*emoji).to_string());
        cases.push(format!("a {emoji} b"));
        cases.push(format!("{emoji}{emoji}x{emoji}"));
    }
    cases.push(EMOJI.concat());
    let cases: Vec<_> = cases.into_iter().map(|c| (c.clone(), c)).collect();
    check(&cases);
}

#[test]
fn every_other_joiner_is_marked() {
    let lines = [
        "a\u{200d}b",
        "word\u{200d}s",
        "1\u{200d}2",
        "#\u{200d}#",
        "\u{6587}\u{200d}\u{6587}",
        "\u{200d}",
        "\u{200d}start",
        "end\u{200d}",
        "\u{200d}\u{1f469}",
        "\u{1f469}\u{200d}",
        "\u{1f469}\u{200d} \u{1f4bb}",
        "\u{1f469} \u{200d}\u{1f4bb}",
        "\u{1f469}\u{200d}a",
        "a\u{200d}\u{1f4bb}",
        "1\u{200d}\u{1f4bb}",
        "\u{1f469}\u{200d}1",
        "\u{fe0f}\u{200d}\u{1f4bb}",
        "a\u{fe0f}\u{200d}\u{1f4bb}",
        "\u{1f3f3}\u{fe0f}\u{fe0f}\u{200d}\u{1f308}",
        "\u{1f469}\u{200d}\u{fe0f}\u{1f4bb}",
        // Runs: every joiner of them.
        "\u{1f469}\u{200d}\u{200d}\u{1f4bb}",
        "\u{1f469}\u{200d}\u{200d}\u{200d}\u{1f4bb}",
        "a\u{200d}\u{200d}b",
    ];
    let cases: Vec<_> = lines.iter().map(|l| (l.to_string(), marked(l))).collect();
    check(&cases);
}

#[test]
fn what_stands_next_to_a_joiner_is_shown_as_before() {
    let woman = "\u{1f469}";
    let joined = "\u{1f469}\u{200d}\u{1f4bb}";
    let mut cases = vec![
        (format!("\t{joined}\t"), format!("    {joined}    ")),
        (format!("{joined}\r"), joined.to_string()),
        (
            format!("{woman}\u{200d}\t{woman}"),
            format!("{woman}{MARK}    {woman}"),
        ),
    ];
    // Other hidden characters, the right-to-left marks among them.
    for hidden in [
        "\u{200b}",
        "\u{200c}",
        "\u{200e}",
        "\u{200f}",
        "\u{202e}",
        "\u{e007f}",
        "\r",
    ] {
        let tail = "x";
        cases.push((
            format!("{joined}{hidden}{joined}{tail}"),
            format!("{joined}{MARK}{joined}{tail}"),
        ));
        cases.push((
            format!("{woman}{hidden}\u{200d}{woman}{tail}"),
            format!("{woman}{MARK}{MARK}{woman}{tail}"),
        ));
        cases.push((
            format!("{woman}\u{200d}{hidden}{woman}{tail}"),
            format!("{woman}{MARK}{MARK}{woman}{tail}"),
        ));
    }
    check(&cases);
}

#[test]
fn a_joiner_stays_only_between_two_emoji() {
    // Each neighbour, with whether it counts as an emoji before and after a joiner.
    let neighbours = [
        ("", false, false),
        ("\u{1f469}", true, true),
        ("\u{1f3fd}", true, true),
        ("\u{2640}", true, true),
        ("\u{1f469}\u{fe0f}", true, true),
        ("a", false, false),
        ("7", false, false),
        (" ", false, false),
        ("\u{e9}", false, false),
        ("\u{fe0f}", false, false),
        ("\u{200d}", false, false),
        ("\u{200f}", false, false),
    ];
    let mut cases = Vec::new();
    for (before, joins_before, _) in neighbours {
        for (after, _, joins_after) in neighbours {
            // What follows a joiner is its first character: "woman, selector" begins with woman.
            let line = format!("{before}{ZWJ}{after}");
            let shown = |part: &str| marked(part).replace('\u{200f}', "\u{fffd}");
            let middle = if joins_before && joins_after {
                ZWJ
            } else {
                MARK
            };
            let want = format!("{}{middle}{}", shown(before), shown(after));
            cases.push((line, want));
        }
    }
    check(&cases);
}

#[test]
fn the_length_limit_never_leaves_a_joiner_at_the_end() {
    let family = EMOJI[0];
    let flag = EMOJI[8];
    for emoji in [family, flag] {
        let count = emoji.chars().count();
        // From "all of it past the limit" to "all of it before the limit".
        for inside in 0..=count {
            let line = format!("{}{emoji}", "a".repeat(MAX_CHARS - inside));
            let (lines, cut) = read_bytes(line.as_bytes());
            let mut want: String = line.chars().take(MAX_CHARS).collect();
            if want.ends_with(ZWJ) {
                want.pop();
                want.push(MARK);
            }
            assert_eq!(lines, [want], "{emoji:?}, {inside} inside");
            assert_eq!(cut, inside < count, "{emoji:?}, {inside} inside");
        }
    }
    // Tabs count as four characters.
    let tabs = "\t".repeat(MAX_CHARS / 4 - 1);
    let (lines, cut) = read_bytes(format!("{tabs}ab\u{1f469}\u{200d}\u{1f4bb}").as_bytes());
    let spaces = " ".repeat(MAX_CHARS - 4);
    assert_eq!(lines, [format!("{spaces}ab\u{1f469}{MARK}")]);
    assert!(cut);
}

#[test]
fn the_byte_limit_never_leaves_a_joiner_at_the_end() {
    // Lines of 1,024 bytes; the last one is filled so that the limit falls inside the emoji.
    let full = format!("{}\n", "a".repeat(1023)).repeat(MAX_BYTES / 1024 - 1);
    // Woman takes 4 bytes and the joiner 3, so these end after the joiner or inside the laptop.
    for extra in 0..4 {
        let head = "b".repeat(1024 - 7 - extra);
        let file = format!("{full}{head}\u{1f469}\u{200d}\u{1f4bb}tail");
        let (lines, cut) = read_bytes(file.as_bytes());
        assert_eq!(
            lines.last(),
            Some(&format!("{head}\u{1f469}{MARK}")),
            "{extra}"
        );
        assert!(cut, "{extra}");
    }
}

/// The rule of the diff view (`marked_as_hidden`), written again over a list of characters.
fn expected(line: &str) -> String {
    let emoji = |c: Option<&char>| {
        c.is_some_and(|c| {
            [
                (0x2194, 0x2195),
                (0x2600, 0x27bf),
                (0x2b00, 0x2bff),
                (0x1f300, 0x1faff),
            ]
            .iter()
            .any(|&(first, last)| (first..=last).contains(&u32::from(*c)))
        })
    };
    let chars: Vec<char> = line.chars().collect();
    let mut shown = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        let mut before = chars[..i].iter().rev();
        let mut last = before.next();
        if last == Some(&'\u{fe0f}') {
            last = before.next();
        }
        match c {
            '\t' => shown.extend([' '; 4]),
            ZWJ if emoji(last) && emoji(chars.get(i + 1)) => shown.push(ZWJ),
            '\r' | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202e}' | '\u{e0067}' => {
                shown.push(MARK)
            }
            c => shown.push(c),
        }
    }
    let long = shown.len() > MAX_CHARS;
    shown.truncate(MAX_CHARS);
    if long && shown.last() == Some(&ZWJ) {
        shown.pop();
        shown.push(MARK);
    }
    shown.into_iter().collect()
}

#[test]
fn every_short_line_follows_the_rule_of_the_diff_view() {
    let alphabet = [
        "\u{200d}",
        "\u{fe0f}",
        "\u{1f469}",
        "\u{2764}",
        "\u{1f3fd}",
        "a",
        "1",
        " ",
        "\t",
        "\u{e9}",
        "\u{200b}",
        "\u{e0067}",
    ];
    let mut lines = vec![String::new()];
    let mut last = lines.clone();
    for _ in 0..4 {
        last = last
            .iter()
            .flat_map(|line| alphabet.iter().map(move |part| format!("{line}{part}")))
            .collect();
        lines.extend(last.iter().cloned());
    }
    assert_eq!(lines.len(), 1 + 12 + 144 + 1_728 + 20_736);
    for batch in lines.chunks(10_000) {
        let cases: Vec<_> = batch.iter().map(|l| (l.clone(), expected(l))).collect();
        check(&cases);
    }
}

#[test]
fn the_emoji_blocks_begin_and_end_where_the_diff_view_has_them() {
    let edges = [
        ('\u{2193}', false),
        ('\u{2194}', true),
        ('\u{2195}', true),
        ('\u{2196}', false),
        ('\u{25ff}', false),
        ('\u{2600}', true),
        ('\u{27bf}', true),
        ('\u{27c0}', false),
        ('\u{2aff}', false),
        ('\u{2b00}', true),
        ('\u{2bff}', true),
        ('\u{2c00}', false),
        ('\u{1f2ff}', false),
        ('\u{1f300}', true),
        ('\u{1faff}', true),
        ('\u{1fb00}', false),
    ];
    let cases: Vec<_> = edges
        .iter()
        .flat_map(|&(c, emoji)| {
            let joiner = if emoji { ZWJ } else { MARK };
            [
                (
                    format!("{c}{ZWJ}\u{1f469}"),
                    format!("{c}{joiner}\u{1f469}"),
                ),
                (
                    format!("\u{1f469}{ZWJ}{c}"),
                    format!("\u{1f469}{joiner}{c}"),
                ),
            ]
        })
        .collect();
    check(&cases);
}

#[test]
fn rarer_joined_emoji_are_shown_whole_too() {
    let cases: Vec<_> = [
        "\u{1f43b}\u{200d}\u{2744}\u{fe0f}",
        "\u{1f344}\u{200d}\u{1f7eb}",
        "\u{1f636}\u{200d}\u{1f32b}\u{fe0f}",
        "\u{26d3}\u{fe0f}\u{200d}\u{1f4a5}",
        "\u{1f441}\u{fe0f}\u{200d}\u{1f5e8}\u{fe0f}",
        "\u{2764}\u{fe0f}\u{200d}\u{1fa79}",
        "\u{1faf1}\u{1f3fb}\u{200d}\u{1faf2}\u{1f3ff}",
        "\u{1f9d1}\u{1f3fc}\u{200d}\u{1f91d}\u{200d}\u{1f9d1}\u{1f3fe}",
        "\u{1f468}\u{200d}\u{1f9af}\u{200d}\u{27a1}\u{fe0f}",
        "\u{1f642}\u{200d}\u{2195}\u{fe0f}",
        "\u{26f9}\u{1f3fd}\u{200d}\u{2640}\u{fe0f}",
    ]
    .iter()
    .map(|e| (e.to_string(), e.to_string()))
    .collect();
    check(&cases);
}

#[test]
fn line_ends_a_byte_order_mark_and_broken_bytes_end_an_emoji() {
    let woman = "\u{1f469}";
    let file = format!(
        "\u{feff}{ZWJ}{woman}\n{woman}{ZWJ}\r\n{ZWJ}{woman}\n{woman}{ZWJ}\n{woman}{ZWJ}\r{woman}\n{woman}{ZWJ}"
    );
    let mut bytes = file.into_bytes();
    bytes.push(0xff);
    bytes.extend(woman.as_bytes());
    let (lines, cut) = read_bytes(&bytes);
    assert!(!cut);
    assert_eq!(
        lines,
        [
            format!("{MARK}{woman}"),
            format!("{woman}{MARK}"),
            format!("{MARK}{woman}"),
            format!("{woman}{MARK}"),
            format!("{woman}{MARK}{MARK}{woman}"),
            format!("{woman}{MARK}{MARK}{woman}"),
        ]
    );
}

#[test]
fn the_length_limit_anywhere_in_any_emoji_or_run() {
    let run = "\u{1f469}\u{200d}\u{200d}\u{1f4bb}";
    let mut cases = 0;
    let mut lines = Vec::new();
    for emoji in EMOJI.iter().copied().chain([run]) {
        for inside in 0..=emoji.chars().count() {
            lines.push(format!("{}{emoji}tail", "a".repeat(MAX_CHARS - inside)));
            // Tabs across the limit, then the emoji.
            lines.push(format!(
                "{}{}{emoji}",
                "\t".repeat(MAX_CHARS / 4 - 3),
                "a".repeat(12 - inside.min(12))
            ));
            cases += 2;
        }
    }
    assert_eq!(lines.len(), cases);
    assert!(cases > 150, "{cases}");
    let (got, cut) = read_bytes(lines.join("\n").as_bytes());
    assert!(cut);
    assert_eq!(got.len(), cases);
    for (got, line) in got.iter().zip(&lines) {
        assert_eq!(got, &expected(line), "{line:?}");
    }
}

#[test]
fn the_byte_limit_anywhere_in_a_family() {
    let full = format!("{}\n", "a".repeat(1023)).repeat(MAX_BYTES / 1024 - 1);
    let family = EMOJI[0];
    for inside in 0..=family.len() {
        let head = "b".repeat(1024 - inside);
        let file = format!("{full}{head}{family}tail");
        let (lines, cut) = read_bytes(file.as_bytes());
        let mut end = inside;
        while !family.is_char_boundary(end) {
            end -= 1;
        }
        let want = expected(&format!("{head}{}", &family[..end]));
        assert_eq!(lines.last(), Some(&want), "{inside}");
        assert!(cut, "{inside}");
    }
}
