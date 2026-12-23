//! Colours of the diff view: tokens found in the background, and one line as text with runs.

use std::ops::Range;

use arvine_mux::syntax::{highlight, lang_for, State, Token};
use arvine_mux::text_diff::{FileDiff, Line};
use gpui::Rgba;
use unicode_width::UnicodeWidthChar;

use crate::edit_review::Diff;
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
            drawn.map(|(_, c)| c.width().unwrap_or(0)).sum()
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

/// The characters to draw, each with its place in `text`: a tab is four spaces.
fn expanded(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    text.char_indices().flat_map(|(i, c)| match c {
        '\t' => std::iter::repeat_n((i, ' '), 4),
        c => std::iter::repeat_n((i, c), 1),
    })
}

/// A stretch of drawn text in one look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Run {
    pub range: Range<usize>,
    pub token: Option<Token>,
    pub marked: bool,
}

/// What is drawn of a line, and the runs that cover it up to the "…" of a cut one.
pub(super) fn paint(line: &Line, spans: &[(Range<usize>, Token)]) -> (String, Vec<Run>) {
    let mut chars = expanded(&line.text);
    let (mut spans, mut marks) = (spans.iter().peekable(), line.marks.iter().peekable());
    let mut text = String::new();
    let mut runs: Vec<Run> = Vec::new();
    for (i, c) in chars.by_ref().take(MAX_CHARS) {
        while spans.next_if(|(range, _)| range.end <= i).is_some() {}
        while marks.next_if(|range| range.end <= i).is_some() {}
        let token = spans.peek().filter(|(range, _)| range.start <= i);
        let token = token.map(|(_, token)| *token);
        let marked = marks.peek().is_some_and(|range| range.start <= i);
        let start = text.len();
        text.push(c);
        match runs.last_mut() {
            Some(run) if (run.token, run.marked) == (token, marked) => run.range.end = text.len(),
            _ => runs.push(Run {
                range: start..text.len(),
                token,
                marked,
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
}
