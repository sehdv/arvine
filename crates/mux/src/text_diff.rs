//! Side-by-side diff of two texts: bytes in, rows of paired lines out.

use similar::algorithms::{diff_slices_deadline, Capture};
use similar::{Algorithm, DiffOp};
use std::collections::HashSet;
use std::ops::Range;
use std::time::{Duration, Instant};

pub const CONTEXT: usize = 3;

const BINARY_PROBE: usize = 8 * 1024;
const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_LINES: usize = 200_000;
const MAX_MARKED_LINE: usize = 2000;
const DEADLINE: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum FileDiff {
    Binary,
    TooLarge,
    Text(TextDiff),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnd {
    Lf,
    CrLf,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// 1-based.
    pub number: usize,
    pub text: String,
    /// Byte ranges of changed words.
    pub marks: Vec<Range<usize>>,
    pub end: LineEnd,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Pair {
        old: Option<Line>,
        new: Option<Line>,
        changed: bool,
    },
    Fold {
        id: usize,
        lines: usize,
    },
}

/// Where a row of the folded layout takes its content from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAt {
    /// Index for [`TextDiff::pair`].
    Pair(usize),
    /// Hides `lines` pairs from `start` on.
    Fold {
        id: usize,
        start: usize,
        lines: usize,
    },
}

/// The line of a pair a whole-file row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

/// A row of the whole file in one column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WholeRow {
    /// Index for [`TextDiff::pair`].
    pub pair: usize,
    pub side: Side,
}

#[derive(Debug)]
pub struct TextDiff {
    pub added: usize,
    pub removed: usize,
    all: Vec<Row>,
}

/// Diffs two file contents; `None` means the file does not exist.
pub fn diff(old: Option<&[u8]>, new: Option<&[u8]>) -> FileDiff {
    let (old, new) = (old.unwrap_or_default(), new.unwrap_or_default());
    if old.len() > MAX_BYTES || new.len() > MAX_BYTES {
        return FileDiff::TooLarge;
    }
    let (Some(old), Some(new)) = (text(old), text(new)) else {
        return FileDiff::Binary;
    };
    // Endings stay on the lines, so an ending-only change is a change.
    let old: Vec<&str> = old.split_inclusive('\n').collect();
    let new: Vec<&str> = new.split_inclusive('\n').collect();
    if old.len() > MAX_LINES || new.len() > MAX_LINES {
        return FileDiff::TooLarge;
    }

    // Word marks share the deadline, so many long changed lines stay bounded too.
    let deadline = Some(Instant::now() + DEADLINE);
    let mut result = TextDiff {
        added: 0,
        removed: 0,
        all: Vec::new(),
    };
    // Lines before these are already in rows.
    let (mut i, mut j) = (0, 0);
    for (x, y) in matches(&old, &new, deadline) {
        result.block(&old, &new, i..x, j..y, deadline);
        result.all.push(Row::Pair {
            old: old.get(x).map(|raw| line(x, raw)),
            new: new.get(y).map(|raw| line(y, raw)),
            changed: false,
        });
        (i, j) = (x + 1, y + 1);
    }
    result.block(&old, &new, i..old.len(), j..new.len(), deadline);
    FileDiff::Text(result)
}

/// Indexes of the unchanged lines, as (old, new) pairs in order.
fn matches(old: &[&str], new: &[&str], deadline: Option<Instant>) -> Vec<(usize, usize)> {
    let (old_at, old) = shared(old, new);
    // `new` holds every line of the filtered old side that matters.
    let (new_at, new) = shared(new, &old);
    equal(&old, &new, deadline)
        .into_iter()
        .flat_map(|(a, b)| a.zip(b))
        .filter_map(|(x, y)| Some((*old_at.get(x)?, *new_at.get(y)?)))
        .collect()
}

/// The lines the other side has too, with their indexes. A line it lacks cannot
/// match, and leaving it out makes the search far cheaper.
fn shared<'a>(lines: &[&'a str], other: &[&str]) -> (Vec<usize>, Vec<&'a str>) {
    let other: HashSet<&str> = other.iter().copied().collect();
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| other.contains(*l))
        .map(|(i, l)| (i, *l))
        .unzip()
}

/// The equal stretches of two sequences.
fn equal(
    old: &[&str],
    new: &[&str],
    deadline: Option<Instant>,
) -> Vec<(Range<usize>, Range<usize>)> {
    let mut found = Capture::new();
    let Ok(()) = diff_slices_deadline(Algorithm::Myers, &mut found, old, new, deadline);
    found
        .into_ops()
        .into_iter()
        .filter(|op| matches!(op, DiffOp::Equal { .. }))
        .map(|op| (op.old_range(), op.new_range()))
        .collect()
}

impl TextDiff {
    /// All rows, with unchanged stretches folded unless their id is in `open`.
    pub fn rows(&self, open: &HashSet<usize>) -> Vec<Row> {
        let row = |at| match at {
            RowAt::Pair(i) => self.all.get(i).cloned(),
            RowAt::Fold { id, lines, .. } => Some(Row::Fold { id, lines }),
        };
        self.layout(open).into_iter().filter_map(row).collect()
    }

    /// Old line, new line and whether they differ.
    pub fn pair(&self, index: usize) -> Option<(Option<&Line>, Option<&Line>, bool)> {
        match self.all.get(index)? {
            Row::Pair { old, new, changed } => Some((old.as_ref(), new.as_ref(), *changed)),
            Row::Fold { .. } => None,
        }
    }

    /// The rows of [`Self::rows`] without their content.
    pub fn layout(&self, open: &HashSet<usize>) -> Vec<RowAt> {
        let changed = |row: &Row| matches!(row, Row::Pair { changed: true, .. });
        let mut rows = Vec::new();
        let mut id = 0;
        let mut start = 0;
        for run in self.all.chunk_by(|a, b| changed(a) == changed(b)) {
            let end = start + run.len();
            let head = if start > 0 { CONTEXT } else { 0 };
            let tail = if end < self.all.len() { CONTEXT } else { 0 };
            let hidden = run.len().saturating_sub(head + tail);
            if hidden < 2 || run.first().is_some_and(changed) {
                rows.extend((start..end).map(RowAt::Pair));
            } else {
                if open.contains(&id) {
                    rows.extend((start..end).map(RowAt::Pair));
                } else {
                    let first = start + head;
                    rows.extend((start..first).map(RowAt::Pair));
                    rows.push(RowAt::Fold {
                        id,
                        start: first,
                        lines: hidden,
                    });
                    rows.extend((first + hidden..end).map(RowAt::Pair));
                }
                id += 1;
            }
            start = end;
        }
        rows
    }

    /// The whole file in one column: every new line in order, and the removed
    /// lines of a changed block together above the lines that replace them.
    pub fn whole(&self) -> Vec<WholeRow> {
        let changed = |row: &Row| matches!(row, Row::Pair { changed: true, .. });
        let mut rows = Vec::new();
        let mut start = 0;
        for run in self.all.chunk_by(|a, b| changed(a) == changed(b)) {
            // An unchanged pair has the same line on both sides: only the new one shows.
            for side in [Side::Old, Side::New] {
                rows.extend((start..).zip(run).filter_map(|(pair, row)| {
                    let Row::Pair { old, new, changed } = row else {
                        return None;
                    };
                    let shown = match side {
                        Side::Old => *changed && old.is_some(),
                        Side::New => new.is_some(),
                    };
                    shown.then_some(WholeRow { pair, side })
                }));
            }
            start += run.len();
        }
        rows
    }

    /// Index, in the fully folded rows, of the first row of each block of changes.
    pub fn changes(&self) -> Vec<usize> {
        let mut inside = false;
        let mut starts = Vec::new();
        for (i, row) in self.rows(&HashSet::new()).iter().enumerate() {
            let changed = matches!(row, Row::Pair { changed: true, .. });
            if changed && !inside {
                starts.push(i);
            }
            inside = changed;
        }
        starts
    }

    /// Pairs a changed block's lines in order; the longer side gets no partner.
    fn block(
        &mut self,
        old: &[&str],
        new: &[&str],
        gone: Range<usize>,
        came: Range<usize>,
        deadline: Option<Instant>,
    ) {
        self.removed += gone.len();
        self.added += came.len();
        for k in 0..gone.len().max(came.len()) {
            let side = |all: &[&str], range: &Range<usize>| {
                let i = range.clone().nth(k)?;
                all.get(i).map(|raw| line(i, raw))
            };
            let (mut a, mut b) = (side(old, &gone), side(new, &came));
            if let (Some(a), Some(b)) = (&mut a, &mut b) {
                mark(a, b, deadline);
            }
            self.all.push(Row::Pair {
                old: a,
                new: b,
                changed: true,
            });
        }
    }
}

fn text(bytes: &[u8]) -> Option<&str> {
    if bytes.iter().take(BINARY_PROBE).any(|&b| b == 0) {
        return None;
    }
    std::str::from_utf8(bytes).ok()
}

fn line(index: usize, raw: &str) -> Line {
    let (text, end) = if let Some(text) = raw.strip_suffix("\r\n") {
        (text, LineEnd::CrLf)
    } else if let Some(text) = raw.strip_suffix('\n') {
        (text, LineEnd::Lf)
    } else {
        (raw, LineEnd::None)
    };
    Line {
        number: index + 1,
        text: text.to_string(),
        marks: Vec::new(),
        end,
    }
}

/// Splits into identifier runs, whitespace runs and single other characters.
fn words(text: &str) -> Vec<&str> {
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut words = Vec::new();
    let mut start = 0;
    let mut previous = None;
    for (i, c) in text.char_indices() {
        let now = class(c);
        if previous.is_some_and(|p| p != now || now == 0) {
            words.extend(text.get(start..i));
            start = i;
        }
        previous = Some(now);
    }
    words.extend(text.get(start..).filter(|rest| !rest.is_empty()));
    words
}

fn mark(old: &mut Line, new: &mut Line, deadline: Option<Instant>) {
    if old.text == new.text || old.text.len().max(new.text.len()) > MAX_MARKED_LINE {
        return;
    }
    let (a, b) = (words(&old.text), words(&new.text));
    let alike = equal(&a, &b, deadline);

    // Whitespace does not count as alike: unrelated lines share plenty of it.
    let solid = |words: &[&str]| -> usize {
        words
            .iter()
            .filter(|w| !w.trim().is_empty())
            .map(|w| w.len())
            .sum()
    };
    let same: usize = alike
        .iter()
        .filter_map(|(old, _)| a.get(old.clone()))
        .map(solid)
        .sum();
    // Alike share is 2 * same / total; below 40% the whole line is new.
    if same * 5 < solid(&a) + solid(&b) {
        return;
    }

    old.marks = between(&a, alike.iter().map(|(old, _)| old.clone()));
    new.marks = between(&b, alike.iter().map(|(_, new)| new.clone()));
}

/// Byte ranges of the words outside the equal stretches.
fn between(words: &[&str], equal: impl Iterator<Item = Range<usize>>) -> Vec<Range<usize>> {
    let len = |range: Range<usize>| -> usize {
        words
            .get(range)
            .unwrap_or_default()
            .iter()
            .map(|w| w.len())
            .sum()
    };
    let mut marks: Vec<Range<usize>> = Vec::new();
    let (mut word, mut byte) = (0, 0);
    for same in equal.chain(std::iter::once(words.len()..words.len())) {
        let gap = len(word..same.start);
        if gap > 0 {
            match marks.last_mut() {
                Some(last) if last.end == byte => last.end += gap,
                _ => marks.push(byte..byte + gap),
            }
        }
        byte += gap + len(same.clone());
        word = same.end;
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_diff(old: &str, new: &str) -> TextDiff {
        match diff(Some(old.as_bytes()), Some(new.as_bytes())) {
            FileDiff::Text(t) => t,
            other => panic!("expected text, got {other:?}"),
        }
    }

    fn open_all(t: &TextDiff) -> Vec<Row> {
        t.rows(&(0..t.all.len()).collect())
    }

    /// (old line, new line, changed) of every pair row.
    fn pairs(rows: &[Row]) -> Vec<(Option<&Line>, Option<&Line>, bool)> {
        rows.iter()
            .filter_map(|row| match row {
                Row::Pair { old, new, changed } => Some((old.as_ref(), new.as_ref(), *changed)),
                Row::Fold { .. } => None,
            })
            .collect()
    }

    fn folds(rows: &[Row]) -> Vec<(usize, usize, usize)> {
        rows.iter()
            .enumerate()
            .filter_map(|(i, row)| match row {
                Row::Fold { id, lines } => Some((i, *id, *lines)),
                Row::Pair { .. } => None,
            })
            .collect()
    }

    fn numbered(count: usize, changed: &[usize]) -> String {
        (1..=count)
            .map(|i| {
                let mark = if changed.contains(&i) { "new" } else { "line" };
                format!("{mark} {i}\n")
            })
            .collect()
    }

    fn marked(line: &Line) -> Vec<&str> {
        line.marks
            .iter()
            .map(|r| line.text.get(r.clone()).expect("mark on char boundaries"))
            .collect()
    }

    fn first_pair(t: &TextDiff) -> (Line, Line) {
        match t.all.first() {
            Some(Row::Pair {
                old: Some(a),
                new: Some(b),
                ..
            }) => (a.clone(), b.clone()),
            other => panic!("expected a pair, got {other:?}"),
        }
    }

    #[test]
    fn missing_and_empty_sides() {
        for (old, new, added, removed) in [
            (None, Some("a\nb\n"), 2, 0),
            (Some("a\nb\n"), None, 0, 2),
            (None, None, 0, 0),
            (Some(""), Some("a\nb"), 2, 0),
        ] {
            let FileDiff::Text(t) = diff(old.map(str::as_bytes), new.map(str::as_bytes)) else {
                panic!("expected text");
            };
            assert_eq!((t.added, t.removed), (added, removed));
            let rows = t.rows(&HashSet::new());
            assert_eq!(rows.len(), added + removed);
            for (a, b, changed) in pairs(&rows) {
                assert!(changed);
                assert_eq!((a.is_some(), b.is_some()), (removed > 0, added > 0));
            }
        }
    }

    #[test]
    fn one_changed_word_is_marked_exactly() {
        let t = text_diff("let total = add(a, b);\n", "let total = sum(a, b);\n");
        assert_eq!((t.added, t.removed), (1, 1));
        let (a, b) = first_pair(&t);
        assert_eq!(a.marks, vec![12..15]);
        assert_eq!(b.marks, vec![12..15]);
        assert_eq!(marked(&b), ["sum"]);
    }

    #[test]
    fn last_word_changes_mark_up_to_the_end() {
        let changed = first_pair(&text_diff("let total = count;", "let total = limit"));
        assert_eq!(
            (marked(&changed.0), marked(&changed.1)),
            (vec!["count;"], vec!["limit"])
        );
        let grew = first_pair(&text_diff("alpha beta", "alpha beta gamma"));
        assert_eq!((marked(&grew.0), marked(&grew.1)), (vec![], vec![" gamma"]));
        let shrank = first_pair(&text_diff("alpha beta gamma", "alpha beta"));
        assert_eq!(
            (marked(&shrank.0), marked(&shrank.1)),
            (vec![" gamma"], vec![])
        );
    }

    #[test]
    fn unlike_and_long_lines_have_no_marks() {
        let long = "word ".repeat(500);
        for (old, new) in [
            ("    alpha beta gamma\n", "    one two three four\n"),
            (long.as_str(), &format!("{long}more")),
        ] {
            let (a, b) = first_pair(&text_diff(old, new));
            assert!(a.marks.is_empty() && b.marks.is_empty());
        }
    }

    #[test]
    fn multi_byte_marks_sit_on_boundaries() {
        let (a, b) = first_pair(&text_diff(
            "héllo wörld 日本 end\n",
            "héllo wörld 中文 end\n",
        ));
        assert_eq!(marked(&a), ["日本"]);
        assert_eq!(marked(&b), ["中文"]);
    }

    #[test]
    fn longer_side_of_a_block_has_no_partner() {
        let t = text_diff("k\na\nb\nc\nz\n", "k\nx\nz\n");
        assert_eq!((t.added, t.removed), (1, 3));
        let rows = open_all(&t);
        let got: Vec<_> = pairs(&rows)
            .iter()
            .map(|(a, b, c)| (a.map(|l| l.number), b.map(|l| l.number), *c))
            .collect();
        assert_eq!(
            got,
            [
                (Some(1), Some(1), false),
                (Some(2), Some(2), true),
                (Some(3), None, true),
                (Some(4), None, true),
                (Some(5), Some(3), false),
            ]
        );
    }

    #[test]
    fn ending_only_changes_are_changes() {
        for (old, new, ends) in [
            ("a\r\n", "a\n", (LineEnd::CrLf, LineEnd::Lf)),
            ("a\n", "a", (LineEnd::Lf, LineEnd::None)),
        ] {
            let t = text_diff(old, new);
            assert_eq!((t.added, t.removed), (1, 1));
            assert_eq!(t.changes(), [0]);
            let (a, b) = first_pair(&t);
            assert_eq!((a.text.as_str(), b.text.as_str()), ("a", "a"));
            assert_eq!((a.end, b.end), ends);
            assert!(a.marks.is_empty() && b.marks.is_empty());
        }
    }

    #[test]
    fn folds_keep_context_and_stable_ids() {
        let t = text_diff(&numbered(40, &[]), &numbered(40, &[11, 30]));
        let none = HashSet::new();
        // (row index, id, hidden lines) at the start, middle and end.
        assert_eq!(folds(&t.rows(&none)), [(0, 0, 7), (8, 1, 12), (16, 2, 7)]);
        assert_eq!(t.changes(), [4, 12]);

        let opened = t.rows(&HashSet::from([1]));
        assert_eq!(folds(&opened), [(0, 0, 7), (27, 2, 7)]);
        assert_eq!(pairs(&open_all(&t)).len(), 40);
    }

    #[test]
    fn the_layout_points_at_the_same_rows() {
        let t = text_diff(&numbered(40, &[]), &numbered(40, &[11, 30]));
        for open in [vec![], vec![1], vec![0, 1, 2]] {
            let open = HashSet::from_iter(open);
            let (rows, layout) = (t.rows(&open), t.layout(&open));
            assert_eq!(rows.len(), layout.len());
            // The next pair not covered yet: nothing is skipped or shown twice.
            let mut next = 0;
            for (row, at) in rows.iter().zip(layout) {
                match (row, at) {
                    (Row::Pair { old, new, changed }, RowAt::Pair(i)) => {
                        let pair = (old.as_ref(), new.as_ref(), *changed);
                        assert_eq!((t.pair(i), i), (Some(pair), next));
                        next += 1;
                    }
                    (Row::Fold { id, lines }, at) => {
                        let (id, lines) = (*id, *lines);
                        let start = next;
                        assert_eq!(at, RowAt::Fold { id, start, lines });
                        next += lines;
                    }
                    other => panic!("{other:?}"),
                }
            }
            assert_eq!((next, t.pair(next)), (40, None));
        }
    }

    #[test]
    fn a_long_file_is_laid_out_quickly() {
        let old = numbered(MAX_LINES, &[]);
        let changed: Vec<usize> = (1..=MAX_LINES).step_by(20).collect();
        let t = text_diff(&old, &numbered(MAX_LINES, &changed));
        let started = Instant::now();
        let all = t.layout(&(0..changed.len()).collect());
        assert!(started.elapsed() < Duration::from_millis(900));
        assert_eq!(all.len(), MAX_LINES);
    }

    #[test]
    fn a_fold_hides_at_least_two_lines() {
        let one = text_diff(&numbered(5, &[]), &numbered(5, &[5]));
        assert!(folds(&one.rows(&HashSet::new())).is_empty());
        let two = text_diff(&numbered(6, &[]), &numbered(6, &[6]));
        assert_eq!(folds(&two.rows(&HashSet::new())), [(0, 0, 2)]);
    }

    #[test]
    fn unchanged_file_is_one_fold() {
        let same = numbered(10, &[]);
        let t = text_diff(&same, &same);
        assert_eq!((t.added, t.removed), (0, 0));
        assert_eq!(t.rows(&HashSet::new()), [Row::Fold { id: 0, lines: 10 }]);
        assert!(t.changes().is_empty());
    }

    #[test]
    fn binary_and_too_large() {
        let is_binary = |bytes: &[u8]| {
            matches!(diff(Some(bytes), None), FileDiff::Binary)
                && matches!(diff(None, Some(bytes)), FileDiff::Binary)
        };
        assert!(is_binary(b"a\0b"));
        assert!(is_binary(&[b'a', 0xff, 0xfe]));
        assert!(!is_binary("\u{feff}text\n".as_bytes()));

        for big in [vec![b'a'; MAX_BYTES + 1], vec![b'\n'; MAX_LINES + 1]] {
            assert!(matches!(diff(Some(&big), None), FileDiff::TooLarge));
            assert!(matches!(diff(None, Some(&big)), FileDiff::TooLarge));
        }
    }

    #[test]
    fn opened_rows_give_back_both_inputs() {
        const PIECES: [&str; 12] = [
            "a", "b", "word", " ", "  ", "é", "日", "(", "\n", "\n", "\r\n", "\r",
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below as u64) as usize
        };
        for _ in 0..200 {
            let mut old: Vec<&str> = (0..next(80)).map(|_| PIECES[next(12)]).collect();
            let before = old.concat();
            for _ in 0..next(10) {
                let at = next(old.len() + 1);
                if next(2) == 0 || at == old.len() {
                    old.insert(at, PIECES[next(12)]);
                } else {
                    old.remove(at);
                }
            }
            let after = old.concat();

            let t = text_diff(&before, &after);
            let rows = open_all(&t);
            let join = |lines: Vec<&Line>| -> String {
                lines
                    .iter()
                    .map(|l| {
                        marked(l);
                        assert!(l.marks.windows(2).all(|w| w[0].end < w[1].start));
                        let end = match l.end {
                            LineEnd::Lf => "\n",
                            LineEnd::CrLf => "\r\n",
                            LineEnd::None => "",
                        };
                        format!("{}{end}", l.text)
                    })
                    .collect()
            };
            assert_eq!(
                join(pairs(&rows).iter().filter_map(|p| p.0).collect()),
                before
            );
            assert_eq!(
                join(pairs(&rows).iter().filter_map(|p| p.1).collect()),
                after
            );
        }
    }

    #[test]
    fn large_diff_is_fast_enough() {
        let changed: Vec<usize> = (1..=20_000).step_by(10).collect();
        let (old, new) = (numbered(20_000, &[]), numbered(20_000, &changed));
        let started = Instant::now();
        let t = text_diff(&old, &new);
        t.changes();
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!((t.added, t.removed), (2000, 2000));
    }
}
