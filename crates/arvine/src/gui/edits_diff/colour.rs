//! Colours of the diff view: tokens found in the background, and one line as text with runs.

use std::ops::Range;

use arvine_mux::syntax::{highlight, lang_for, State, Token};
use arvine_mux::text_diff::{FileDiff, Line};
use gpui::Rgba;
use unicode_width::UnicodeWidthChar;

use crate::edit_review::Diff;
use crate::gui::code_peek_diff::hidden_char;
use crate::theme::Theme;

/// Characters drawn of a line.
const MAX_CHARS: usize = 2000;
/// A side longer than this stays plain.
const MAX_BYTES: usize = 2 * 1024 * 1024;

type Spans = Vec<(Range<usize>, Token)>;

/// Tokens of every line of both sides.
#[derive(Debug, Default)]
pub(in crate::gui) struct Colours {
    old: Vec<Spans>,
    new: Vec<Spans>,
    /// Columns of the longest line, as drawn.
    pub(super) widest: usize,
}

impl Colours {
    /// Slow: call off the UI thread.
    pub(in crate::gui) fn of(path: &str, diff: &Diff) -> Self {
        let Ok(FileDiff::Text(text)) = diff else {
            return Self::default();
        };
        let pairs = || (0..).map_while(|i| text.pair(i));
        let old: Vec<&Line> = pairs().filter_map(|(old, ..)| old).collect();
        let new: Vec<&Line> = pairs().filter_map(|(_, new, _)| new).collect();
        let bytes = |side: &[&Line]| side.iter().map(|l| l.text.len() + 1).sum::<usize>();
        let lang = lang_for(path).filter(|_| bytes(&old).max(bytes(&new)) <= MAX_BYTES);
        let spans = |side: &[&Line]| -> Vec<Spans> {
            let Some(lang) = lang else {
                return Vec::new();
            };
            let mut state = State::default();
            let of_line = |line: &&Line| {
                let (spans, next) = highlight(lang, &line.text, state);
                state = next;
                spans
            };
            side.iter().map(of_line).collect()
        };
        let width = |line: &&Line| {
            let drawn = expanded(&line.text).take(MAX_CHARS);
            drawn.map(|(_, c, _)| c.width().unwrap_or(0)).sum()
        };
        Self {
            widest: old.iter().chain(&new).map(width).max().unwrap_or(0),
            old: spans(&old),
            new: spans(&new),
        }
    }

    pub(super) fn line(&self, line: &Line, new: bool) -> &[(Range<usize>, Token)] {
        let side = if new { &self.new } else { &self.old };
        let spans = side.get(line.number.saturating_sub(1));
        spans.map(Vec::as_slice).unwrap_or_default()
    }
}

/// Whether `c`, at `i` of `text`, is drawn as its code point. Joiners and selectors that
/// build an emoji are not, but a run of them is: it could hide data.
fn marked_as_hidden(text: &str, i: usize, c: char) -> bool {
    let mut before = text[..i].chars().rev();
    let after = text[i + c.len_utf8()..].chars().next();
    let wide = |c: Option<char>| c.is_some_and(|c| !c.is_ascii() && !hidden_char(c));
    let takes_selector = |c: Option<char>| {
        wide(c) || c.is_some_and(|c| c.is_ascii_digit() || matches!(c, '#' | '*'))
    };
    // Emoji and skin tones, by block.
    // shortcut: a joiner between two plain symbols of these blocks stays unmarked; take
    // Unicode's emoji list if one ever hides there.
    let emoji = |c: Option<char>| {
        matches!(
            c,
            Some(
                '\u{2194}'..='\u{2195}'
                | '\u{2600}'..='\u{27bf}'
                | '\u{2b00}'..='\u{2bff}'
                | '\u{1f300}'..='\u{1faff}',
            )
        )
    };
    let in_emoji = match c {
        '\u{200d}' => {
            let joins = match before.next() {
                Some('\u{fe0f}') => emoji(before.next()),
                c => emoji(c),
            };
            joins && emoji(after)
        }
        '\u{fe0f}' => takes_selector(before.next()),
        _ => false,
    };
    !in_emoji && hidden_char(c)
}

/// The characters to draw, each with its place in `text` and whether it stands for a hidden
/// one: a tab is four spaces.
fn expanded(text: &str) -> impl Iterator<Item = (usize, char, bool)> + '_ {
    text.char_indices().flat_map(|(i, c)| {
        let (first, times, rest, hidden) = match c {
            '\t' => (' ', 4, Vec::new(), false),
            '\r' => ('⟨', 1, "CR⟩".chars().collect(), true),
            c if marked_as_hidden(text, i, c) => {
                let code = format!("U+{:04X}⟩", u32::from(c));
                ('⟨', 1, code.chars().collect(), true)
            }
            c => (c, 1, Vec::new(), false),
        };
        let drawn = std::iter::repeat_n(first, times).chain(rest);
        drawn.map(move |c| (i, c, hidden))
    })
}

/// A stretch of drawn text in one look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Run {
    pub range: Range<usize>,
    pub token: Option<Token>,
    pub marked: bool,
    /// Stands for a character that would hide or reorder text.
    pub hidden: bool,
}

/// What is drawn of a line, and the runs that cover it up to the "…" of a cut one.
pub(super) fn paint(line: &Line, spans: &[(Range<usize>, Token)]) -> (String, Vec<Run>) {
    let mut chars = expanded(&line.text);
    let (mut spans, mut marks) = (spans.iter().peekable(), line.marks.iter().peekable());
    let mut text = String::new();
    let mut runs: Vec<Run> = Vec::new();
    for (i, c, hidden) in chars.by_ref().take(MAX_CHARS) {
        while spans.next_if(|(range, _)| range.end <= i).is_some() {}
        while marks.next_if(|range| range.end <= i).is_some() {}
        let token = spans.peek().filter(|(range, _)| range.start <= i);
        let token = token.map(|(_, token)| *token);
        let marked = marks.peek().is_some_and(|range| range.start <= i);
        let start = text.len();
        text.push(c);
        match runs.last_mut() {
            Some(run) if (run.token, run.marked, run.hidden) == (token, marked, hidden) => {
                run.range.end = text.len();
            }
            _ => runs.push(Run {
                range: start..text.len(),
                token,
                marked,
                hidden,
            }),
        }
    }
    if chars.next().is_some() {
        text.push('…');
    }
    (text, runs)
}

pub(super) fn token_colour(t: Theme, token: Token) -> Rgba {
    match token {
        Token::Comment => t.text_muted(),
        Token::Text => t.ansi(10),
        Token::Number => t.ansi(11),
        Token::Function => t.ansi(12),
        Token::Keyword => t.ansi(13),
        Token::Type => t.ansi(14),
    }
}

#[cfg(test)]
mod tests {
    use arvine_mux::text_diff::{diff, LineEnd};

    use super::*;

    fn line(text: &str, marks: Vec<Range<usize>>) -> Line {
        Line {
            number: 1,
            text: text.into(),
            marks,
            end: LineEnd::Lf,
        }
    }

    #[test]
    fn tabs_grow_and_marks_and_tokens_stay_on_their_characters() {
        // "é" and "日本" are 2 and 6 bytes long.
        let source = line("\té\t日本 x", std::iter::once(3..10).collect());
        let spans = [(1..3, Token::Keyword), (4..10, Token::Text)];
        let (text, runs) = paint(&source, &spans);
        assert_eq!(text, "    é    日本 x");
        let runs: Vec<_> = runs
            .iter()
            .map(|r| (&text[r.range.clone()], r.token, r.marked))
            .collect();
        assert_eq!(
            runs,
            [
                ("    ", None, false),
                ("é", Some(Token::Keyword), false),
                ("    ", None, true),
                ("日本", Some(Token::Text), true),
                (" x", None, false),
            ]
        );
    }

    /// The drawn text, and the parts of it that are flagged as hidden, marked or tokens.
    fn parts(
        source: &Line,
        spans: &[(Range<usize>, Token)],
        of: fn(&Run) -> bool,
    ) -> (String, String) {
        let (text, runs) = paint(source, spans);
        let picked = runs.iter().filter(|r| of(r));
        let picked = picked.map(|r| &text[r.range.clone()]).collect();
        (text, picked)
    }

    fn drawn(text: &str) -> (String, String) {
        parts(&line(text, vec![]), &[], |r| r.hidden)
    }

    #[test]
    fn characters_that_hide_or_reorder_text_are_drawn_as_hidden_marks() {
        // Both are 3 bytes long, at 2..5.
        for (c, mark) in [('\u{202e}', "⟨U+202E⟩"), ('\u{200b}', "⟨U+200B⟩")] {
            let source = format!("ab{c}cd");
            let whole = format!("ab{mark}cd");
            assert_eq!(drawn(&source), (whole.clone(), mark.into()));

            let changed = line(&source, std::iter::once(2..5).collect());
            let spans = [(2..5, Token::Keyword)];
            for of in [
                (|r| r.marked) as fn(&Run) -> bool,
                |r| r.token.is_some(),
                |r| r.hidden,
            ] {
                assert_eq!(parts(&changed, &spans, of), (whole.clone(), mark.into()));
            }
            // Marks and tokens beside it stay off the drawn code.
            let beside = line(&source, vec![0..2, 5..7]);
            assert_eq!(parts(&beside, &[], |r| r.marked).1, "abcd");
        }
    }

    #[test]
    fn a_lone_carriage_return_is_drawn() {
        assert_eq!(drawn("a\rb"), ("a⟨CR⟩b".into(), "⟨CR⟩".into()));
    }

    #[test]
    fn joiners_and_selectors_are_marked_only_outside_emoji() {
        for emoji in [
            "👨\u{200d}👩\u{200d}👧",
            "❤\u{fe0f}",
            "❤\u{fe0f}\u{200d}🔥",
            "1\u{fe0f}⃣ #\u{fe0f} *\u{fe0f}",
            "🙂\u{200d}↔\u{fe0f} 🐈\u{200d}⬛ ⛓\u{fe0f}\u{200d}💥 🧑\u{200d}\u{1fa70}",
        ] {
            assert_eq!(drawn(emoji), (emoji.into(), String::new()));
        }
        for (text, mark) in [
            ("a\u{200d}b", "⟨U+200D⟩"),
            ("a\u{200d}é", "⟨U+200D⟩"),
            ("é\u{200d}b", "⟨U+200D⟩"),
            ("é\u{200d}", "⟨U+200D⟩"),
            ("\u{200d}é", "⟨U+200D⟩"),
            ("a\u{fe0f}", "⟨U+FE0F⟩"),
            ("\u{fe0f}", "⟨U+FE0F⟩"),
        ] {
            assert_eq!(drawn(text).1, mark, "{text:?}");
        }
    }

    #[test]
    fn a_joiner_after_a_selector_on_a_letter_or_keycap_base_is_marked() {
        for base in ["é", "п", "密", "0", "1", "9", "#", "*"] {
            let text = format!("{base}\u{fe0f}\u{200d}👩");
            let shown = format!("{base}\u{fe0f}⟨U+200D⟩👩");
            assert_eq!(drawn(&text), (shown, "⟨U+200D⟩".into()), "{text:?}");
        }
        // A joined pair of emoji stays whole, with and without the selector.
        for emoji in ["❤\u{fe0f}\u{200d}🩹", "❤\u{200d}🩹"] {
            assert_eq!(drawn(emoji), (emoji.into(), String::new()));
        }
    }

    #[test]
    fn runs_of_joiners_and_selectors_are_marked() {
        const J: &str = "⟨U+200D⟩";
        const S: &str = "⟨U+FE0F⟩";
        for (text, shown) in [
            ("é\u{200d}\u{200d}é", format!("é{J}{J}é")),
            ("é\u{200d}\u{200d}\u{200d}é", format!("é{J}{J}{J}é")),
            // The first selector belongs to the character before it.
            ("❤\u{fe0f}\u{fe0f}\u{fe0f}", format!("❤\u{fe0f}{S}{S}")),
            ("❤\u{fe0f}\u{fe0f}\u{200d}🔥", format!("❤\u{fe0f}{S}{J}🔥")),
            (
                "é\u{200d}\u{fe0f}\u{200d}\u{fe0f}é",
                format!("é{J}{S}{J}{S}é"),
            ),
            (
                "é\u{fe0f}\u{200d}\u{fe0f}\u{200d}é",
                format!("é\u{fe0f}{J}{S}{J}é"),
            ),
            ("a\u{fe0f}\u{200d}é", format!("a{S}{J}é")),
            // Other invisible characters do not count as a neighbour.
            ("é\u{200d}\u{200b}", format!("é{J}⟨U+200B⟩")),
            ("\u{200b}\u{200d}é", format!("⟨U+200B⟩{J}é")),
            ("\u{3164}\u{fe0f}", format!("⟨U+3164⟩{S}")),
        ] {
            assert_eq!(drawn(text).0, shown, "{text:?}");
        }
    }

    #[test]
    fn the_widest_line_counts_the_marks() {
        let text = Ok(diff(None, Some("a\u{200b}b\nabc\n".as_bytes())));
        assert_eq!(Colours::of("x", &text).widest, 10);
    }

    #[test]
    fn a_long_line_is_cut_between_characters() {
        for (text, cut) in [
            ("é".repeat(MAX_CHARS), false),
            ("é".repeat(MAX_CHARS + 1), true),
            ("\t".repeat(MAX_CHARS / 4), false),
            ("\t".repeat(MAX_CHARS / 4 + 1), true),
        ] {
            let whole = 0..text.len();
            let (drawn, runs) = paint(&line(&text, vec![whole]), &[]);
            assert_eq!(drawn.ends_with('…'), cut);
            assert_eq!(drawn.trim_end_matches('…').chars().count(), MAX_CHARS);
            assert_eq!(runs.len(), 1);
            assert_eq!(runs[0].range, 0..drawn.trim_end_matches('…').len());
        }
        assert_eq!(paint(&line("", vec![]), &[]), (String::new(), vec![]));
    }

    #[test]
    fn each_side_is_coloured_from_its_own_first_line() {
        let sides = [
            Some("/* a\nb */ fn\n".as_bytes()),
            Some("a\nb */ fn\n".as_bytes()),
        ];
        let text = Ok(diff(sides[0], sides[1]));
        let colours = Colours::of("x.rs", &text);
        assert_eq!((colours.old.len(), colours.new.len()), (2, 2));
        assert_eq!(colours.old[1][0], (0..4, Token::Comment));
        assert_ne!(colours.new[1].first(), colours.old[1].first());
        assert_eq!(colours.widest, 7);

        let plain = Colours::of("x.unknown", &text);
        assert!(plain.old.is_empty() && plain.widest == 7);
        assert!(plain.line(&line("", vec![]), true).is_empty());
    }

    #[test]
    fn a_big_file_stays_plain() {
        let line = format!("fn a() {{}} // {}\n", "x".repeat(86));
        let big = line.repeat(MAX_BYTES / line.len() + 1);
        let text = Ok(diff(None, Some(big.as_bytes())));
        let colours = Colours::of("x.rs", &text);
        assert!(colours.new.is_empty() && colours.widest > 86);
    }

    #[test]
    fn a_joiner_that_hides_in_a_name_is_marked() {
        // Drawn unmarked, this looks the same as the name without it.
        let (text, hidden) = drawn("па\u{200d}роль");
        assert_eq!((&*text, &*hidden), ("па⟨U+200D⟩роль", "⟨U+200D⟩"));
    }

    #[test]
    fn a_joiner_is_marked_wherever_it_builds_no_emoji() {
        for emoji in [
            "👩🏽\u{200d}🚀",
            "🏳\u{fe0f}\u{200d}🌈",
            "🧑\u{200d}🤝\u{200d}🧑",
            "⛹🏻\u{200d}♀\u{fe0f}",
            "👁\u{fe0f}\u{200d}🗨\u{fe0f}",
            "🐻\u{200d}❄\u{fe0f}",
        ] {
            assert_eq!(drawn(emoji), (emoji.into(), String::new()));
        }

        let mut texts = vec!["é\u{200d}👩".to_string(), "👩\u{200d}é".to_string()];
        for word in ["éé", "été", "λόγος", "пароль", "密码", "パス", "암호"] {
            for (at, _) in word.char_indices().skip(1) {
                let mut text = word.to_string();
                text.insert(at, '\u{200d}');
                texts.push(text);
            }
        }
        texts.retain(|text| drawn(text).1 != "⟨U+200D⟩");
        assert!(texts.is_empty(), "drawn as if clean: {texts:?}");
    }
}
