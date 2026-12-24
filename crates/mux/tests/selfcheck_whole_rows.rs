//! The whole file as one column of rows, checked against the two input texts.

use arvine_mux::text_diff::{diff, FileDiff, Line, LineEnd, Side, TextDiff, WholeRow};

fn text_diff(old: Option<&str>, new: Option<&str>) -> TextDiff {
    match diff(old.map(str::as_bytes), new.map(str::as_bytes)) {
        FileDiff::Text(t) => t,
        other => panic!("expected text, got {other:?}"),
    }
}

/// The line a row shows and whether its pair changed.
fn shown(t: &TextDiff, row: WholeRow) -> (&Line, bool) {
    let (old, new, changed) = t.pair(row.pair).expect("a row points at a pair");
    let line = match row.side {
        Side::Old => old,
        Side::New => new,
    };
    (line.expect("a row points at a line"), changed)
}

fn raw(line: &Line) -> String {
    let end = match line.end {
        LineEnd::Lf => "\n",
        LineEnd::CrLf => "\r\n",
        LineEnd::None => "",
    };
    format!("{}{end}", line.text)
}

/// Checks the rows against both texts and writes them as `=n`, `-n` and `+n`.
fn check(old: Option<&str>, new: Option<&str>) -> String {
    let t = text_diff(old, new);
    let lines = |text: Option<&str>| -> Vec<String> {
        let text = text.unwrap_or_default();
        text.split_inclusive('\n').map(str::to_string).collect()
    };
    let (mut old_seen, mut new_seen) = (Vec::new(), Vec::new());
    let (mut removed, mut added, mut came) = (0, 0, false);
    let mut out = Vec::new();
    for row in t.whole() {
        let (line, changed) = shown(&t, row);
        let sign = match (changed, row.side) {
            (false, Side::New) => {
                // Unchanged: the one row stands for both texts.
                let before = t.pair(row.pair).and_then(|p| p.0).expect("old line");
                old_seen.push(raw(before));
                assert_eq!(before.number, old_seen.len(), "old order");
                new_seen.push(raw(line));
                came = false;
                '='
            }
            (true, Side::Old) => {
                assert!(!came, "a removed line follows its replacement");
                old_seen.push(raw(line));
                assert_eq!(line.number, old_seen.len(), "old order");
                removed += 1;
                '-'
            }
            (true, Side::New) => {
                new_seen.push(raw(line));
                added += 1;
                came = true;
                '+'
            }
            (false, Side::Old) => panic!("an unchanged line shown as old"),
        };
        if sign != '-' {
            assert_eq!(line.number, new_seen.len(), "new order");
        }
        out.push(format!("{sign}{}", line.number));
    }
    assert_eq!(old_seen, lines(old), "old text of {old:?} -> {new:?}");
    assert_eq!(new_seen, lines(new), "new text of {old:?} -> {new:?}");
    assert_eq!((removed, added), (t.removed, t.added));
    out.join(" ")
}

#[test]
fn rows_of_known_files() {
    for (old, new, want) in [
        (None, None, ""),
        (Some(""), Some(""), ""),
        (None, Some("a\nb\n"), "+1 +2"),
        (Some("a\nb\n"), None, "-1 -2"),
        (Some("a\nb\n"), Some(""), "-1 -2"),
        (Some("a\nb\n"), Some("a\nb\n"), "=1 =2"),
        (Some("a\nd\n"), Some("a\nb\nc\nd\n"), "=1 +2 +3 =4"),
        (Some("a\nb\nc\nd\n"), Some("a\nd\n"), "=1 -2 -3 =2"),
        (Some("a\nb\nc\n"), Some("a\nx\ny\nc\n"), "=1 -2 +2 +3 =4"),
        (Some("a\nb\nc\nd\n"), Some("a\nx\nd\n"), "=1 -2 -3 +2 =3"),
        // First and last line.
        (Some("a\nk\nz\n"), Some("b\nk\ny\n"), "-1 +1 =2 -3 +3"),
        // One unchanged line between two stretches.
        (
            Some("a\nb\nk\nc\nd\n"),
            Some("e\nf\nk\ng\nh\n"),
            "-1 -2 +1 +2 =3 -4 -5 +4 +5",
        ),
        // A missing newline at the end changes the last line.
        (Some("a\nb"), Some("a\nb\n"), "=1 -2 +2"),
        (Some("a\nb\n"), Some("a\nb"), "=1 -2 +2"),
        (Some("a\nb"), Some("a\nb"), "=1 =2"),
        (Some("a\r\n"), Some("a\n"), "-1 +1"),
    ] {
        assert_eq!(check(old, new), want, "{old:?} -> {new:?}");
    }
}

#[test]
fn rows_of_random_files() {
    const PIECES: [&str; 6] = ["a\n", "b\n", "c\n", "\n", "é\r\n", "d\n"];
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    for _ in 0..500 {
        let mut lines: Vec<&str> = (0..next(30)).map(|_| PIECES[next(6)]).collect();
        let mut old = lines.concat();
        for _ in 0..next(12) {
            let at = next(lines.len() + 1);
            if next(2) == 0 || at == lines.len() {
                lines.insert(at, PIECES[next(6)]);
            } else {
                lines.remove(at);
            }
        }
        let mut new = lines.concat();
        for text in [&mut old, &mut new] {
            if next(4) == 0 {
                text.pop();
            }
        }
        check(Some(&old), Some(&new));
    }
}

#[test]
fn twenty_thousand_lines_give_every_row() {
    let numbered =
        |mark: &str| -> String { (0..20_000).map(|i| format!("{mark} {i}\n")).collect() };
    let (old, new) = (numbered("old"), numbered("new"));
    for (new, rows) in [(&new, 40_000), (&old, 20_000)] {
        check(Some(&old), Some(new));
        assert_eq!(text_diff(Some(&old), Some(new)).whole().len(), rows);
    }
}
