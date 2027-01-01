//! The diff drawer shows its lines up to a limit that a click raises.
//! This file is compiled inside `diff_view`, also in the tests that stand in for its parent.

use super::{limit_for, take_lines, DiffLineKind, FileDiffSection, ParsedDiffLine, RaisedLimit};
use std::path::{Path, PathBuf};

fn section(file: usize, lines: usize) -> FileDiffSection {
    FileDiffSection {
        path: format!("f{file}"),
        lines: (0..lines)
            .map(|n| ParsedDiffLine {
                kind: DiffLineKind::Context,
                old_line: None,
                new_line: None,
                text: format!("{file}:{n}"),
            })
            .collect(),
    }
}

fn texts(sections: &[FileDiffSection]) -> Vec<&str> {
    let lines = sections.iter().flat_map(|s| &s.lines);
    lines.map(|l| l.text.as_str()).collect()
}

/// Lines per file, the limit, lines drawn per file, lines left out.
type Case = (&'static [usize], usize, &'static [usize], usize);

#[test]
fn the_first_lines_up_to_the_limit_are_taken() {
    let cases: &[Case] = &[
        (&[], 500, &[], 0),
        (&[0], 500, &[0], 0),
        (&[499], 500, &[499], 0),
        (&[500], 500, &[500], 0),
        (&[501], 500, &[500], 1),
        (&[1000], 500, &[500], 500),
        (&[1700], 500, &[500], 1200),
        (&[1700], 1000, &[1000], 700),
        (&[1700], 1500, &[1500], 200),
        (&[1700], 2000, &[1700], 0),
        (&[1700], usize::MAX, &[1700], 0),
        (&[300, 300, 300], 500, &[300, 200], 400),
        (&[300, 200, 300], 500, &[300, 200], 300),
        (&[300, 300, 300], 1000, &[300, 300, 300], 0),
        (&[500, 1], 500, &[500], 1),
    ];
    for &(files, limit, drawn, left) in cases {
        let all: Vec<_> = files
            .iter()
            .enumerate()
            .map(|(i, &n)| section(i, n))
            .collect();
        let (shown, left_out) = take_lines(all.to_vec(), limit);
        let case = format!("{files:?} at {limit}");
        let counts: Vec<usize> = shown.iter().map(|s| s.lines.len()).collect();
        assert_eq!((counts.as_slice(), left_out), (drawn, left), "{case}");
        let paths = shown.iter().map(|s| &s.path);
        assert!(
            paths.eq(all.iter().take(drawn.len()).map(|s| &s.path)),
            "{case}"
        );
        let count = texts(&shown).len();
        assert_eq!(texts(&shown), texts(&all)[..count], "{case}");
        assert_eq!(count + left_out, texts(&all).len(), "{case}");
    }
}

/// A folder and the selected file in it.
type Pair = (Option<&'static str>, Option<&'static str>);

fn kept(pair: Pair, limit: usize) -> RaisedLimit {
    RaisedLimit {
        cwd: pair.0.map(PathBuf::from),
        file: pair.1.map(str::to_string),
        limit,
    }
}

#[test]
fn the_raised_limit_belongs_to_one_folder_and_selected_file() {
    let a: Pair = (Some("repo"), Some("src/a.rs"));
    let all: Pair = (Some("repo"), None);
    let b: Pair = (Some("repo"), Some("src/b.rs"));
    let elsewhere: Pair = (Some("other"), Some("src/a.rs"));
    let nowhere: Pair = (None, Some("src/a.rs"));
    let pairs = [a, all, b, elsewhere, nowhere];
    // One pair is kept at a time: a click on another one replaces it.
    for clicked in pairs {
        let state = kept(clicked, 1500);
        for shown in pairs {
            let limit = limit_for(Some(&state), shown.0.map(Path::new), shown.1);
            let want = if shown == clicked { 1500 } else { 500 };
            assert_eq!(limit, want, "clicked {clicked:?}, shown {shown:?}");
        }
    }
    for shown in pairs {
        assert_eq!(limit_for(None, shown.0.map(Path::new), shown.1), 500);
    }
}

/// Every mix of up to three sections around the step, at limits around it.
#[test]
fn every_mix_of_sections_keeps_exactly_the_first_lines() {
    let sizes = [0, 1, 2, 499, 500, 501];
    let limits = [0, 1, 2, 499, 500, 501, 999, 1000, 1001, usize::MAX];
    let mut mixes: Vec<Vec<usize>> = vec![Vec::new()];
    let mut longest = mixes.clone();
    for _ in 0..3 {
        longest = longest
            .iter()
            .flat_map(|mix| sizes.map(|n| [mix.as_slice(), &[n]].concat()))
            .collect();
        mixes.extend_from_slice(&longest);
    }
    let mut cases = 0;
    for mix in &mixes {
        let all: Vec<_> = mix
            .iter()
            .enumerate()
            .map(|(i, &n)| section(i, n))
            .collect();
        let total: usize = mix.iter().sum();
        for limit in limits {
            cases += 1;
            let case = format!("{mix:?} at {limit}");
            let (shown, left_out) = take_lines(all.to_vec(), limit);
            assert_eq!(left_out, total - total.min(limit), "{case}");
            // A section is drawn when the ones before it leave room, also one without lines.
            let mut before = 0;
            let mut want = Vec::new();
            for full in &all {
                if before < limit {
                    let mut cut = full.clone();
                    cut.lines.truncate(limit - before);
                    want.push(cut);
                }
                before += full.lines.len();
            }
            assert_eq!(shown, want, "{case}");
            let again = take_lines(shown.to_vec(), limit).1;
            assert_eq!(again, 0, "{case}");
        }
    }
    assert_eq!(cases, 259 * 10);
}

#[test]
fn raising_by_500_reaches_the_end_and_changes_no_line() {
    let kinds = [
        DiffLineKind::Added,
        DiffLineKind::Removed,
        DiffLineKind::HunkHeader,
        DiffLineKind::Meta,
        DiffLineKind::Context,
    ];
    let texts = ["", " ", "+\u{e9}\u{4e16}\u{1f600}", "a\r", "\t"];
    for total in [1, 500, 501, 999, 1000, 1001, 4321] {
        let mut full = section(0, total);
        for (n, line) in full.lines.iter_mut().enumerate() {
            line.kind = kinds[n % kinds.len()];
            line.old_line = (n % 2 == 0).then_some(n as u32);
            line.new_line = (n % 3 == 0).then_some(n as u32);
            line.text = texts[n % texts.len()].repeat(n % 7);
        }
        let all = [full, section(1, 3)];
        let (mut limit, mut drawn, mut clicks) = (500, 0, 0);
        loop {
            let (shown, left_out) = take_lines(all.to_vec(), limit);
            let lines: Vec<_> = shown.iter().flat_map(|s| &s.lines).collect();
            let prefix: Vec<_> = all.iter().flat_map(|s| &s.lines).take(limit).collect();
            assert_eq!(lines, prefix, "{total} at {limit}");
            assert!(lines.len() > drawn, "{total} at {limit}");
            drawn = lines.len();
            if left_out == 0 {
                break;
            }
            limit += 500;
            clicks += 1;
        }
        assert_eq!(drawn, total + 3, "{total}");
        assert_eq!(clicks, (total + 3 - 1) / 500, "{total}");
    }
}

#[test]
fn near_equal_folders_and_files_are_other_pairs() {
    let folders = [
        None,
        Some(""),
        Some("repo"),
        Some("Repo"),
        Some("repo2"),
        Some("repo/sub"),
        Some("other/repo"),
        Some("C:\\work\\repo"),
        Some("r\u{e9}po"),
    ];
    let files = [
        None,
        Some(""),
        Some("a.rs"),
        Some("A.rs"),
        Some("a.rs "),
        Some("src/a.rs"),
        Some("\u{e9}.rs"),
        Some("e\u{301}.rs"),
    ];
    let pairs: Vec<Pair> = folders
        .iter()
        .flat_map(|&folder| files.map(|file| (folder, file)))
        .collect();
    assert_eq!(pairs.len(), 72);
    for &clicked in &pairs {
        for limit in [1000, usize::MAX] {
            let state = kept(clicked, limit);
            for &shown in &pairs {
                let got = limit_for(Some(&state), shown.0.map(Path::new), shown.1);
                let want = if shown == clicked { limit } else { 500 };
                assert_eq!(got, want, "clicked {clicked:?}, shown {shown:?}");
            }
        }
    }
}
