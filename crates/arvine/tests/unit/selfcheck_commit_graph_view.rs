//! The commit graph beside the rows of the Commits section.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use arvine_mux::git::FileDiffStat;
use arvine_mux::history::{recent_commits, CommitChanges};
use gpui::{rgb, AbsoluteLength, DefiniteLength, Length, Position, Styled};

use super::*;
use crate::gui::commits::Line;

/// A history, newest first: each commit's number and those of its parents.
type History<'a> = &'a [(u32, &'a [u32])];

const LINEAR: History<'static> = &[(1, &[2]), (2, &[3]), (3, &[])];
/// Commit 1 merges 3 into 2.
const MERGE: History<'static> = &[(1, &[2, 3]), (2, &[4]), (3, &[4]), (4, &[])];
/// Five plain commits, then a merge.
const LATE: History<'static> = &[
    (1, &[2]),
    (2, &[3]),
    (3, &[4]),
    (4, &[5]),
    (5, &[6]),
    (6, &[7, 8]),
    (7, &[9]),
    (8, &[9]),
    (9, &[]),
];

fn found(history: History) -> Vec<(Commit, Vec<String>)> {
    let commit = |id: u32| Commit {
        id: id.to_string(),
        short_id: id.to_string(),
        author: "ann".into(),
        time: 1,
        subject: "s".into(),
        merge: false,
    };
    let parents = |p: &[u32]| p.iter().map(u32::to_string).collect();
    history
        .iter()
        .map(|(id, p)| (commit(*id), parents(p)))
        .collect()
}

fn tab(folder: &str) -> Option<(u64, &Path)> {
    Some((1, Path::new(folder)))
}

/// Loads `history` as the view does; the list job is returned for late answers.
fn load(c: &mut Commits, history: History) -> Job {
    let signal = Some((1, Instant::now()));
    let job = c.sync(tab("a"), signal, true).remove(0);
    let found = found(history);
    let graph = graph_of(&found);
    let list = found.into_iter().map(|(commit, _)| commit).collect();
    c.finish(&job, Loaded::List(Ok(list)));
    c.keep_graph(&job, graph);
    job
}

fn loaded(history: History) -> Commits {
    let mut c = Commits::default();
    load(&mut c, history);
    c
}

/// Opens the commit, with a message line and one file.
fn open(c: &mut Commits, id: u32) {
    c.toggle(&id.to_string());
    for job in c.sync(tab("a"), c.signal, true) {
        if matches!(job, Job::Changes { .. }) {
            let file = FileDiffStat {
                path: "f".into(),
                insertions: 1,
                deletions: 0,
            };
            let changes = CommitChanges {
                message: "subject\n\nbody".into(),
                files: vec![file],
                diff: Ok(String::new()),
            };
            c.finish(&job, Loaded::Changes(Ok(changes)));
        }
    }
}

fn width(c: &Commits, expanded: bool) -> Option<f32> {
    c.column(&c.lines(expanded)).map(|column| column.width)
}

#[test]
fn a_column_only_for_a_shown_line_outside_lane_0_and_never_for_hits() {
    for (history, expanded, expected) in [
        (LINEAR, false, None),
        (LINEAR, true, None),
        (MERGE, false, Some(20.0)),
        (LATE, false, None),
        (LATE, true, Some(20.0)),
        (&[], false, None),
    ] {
        assert_eq!(width(&loaded(history), expanded), expected, "{history:?}");
    }

    let mut c = loaded(MERGE);
    let pause = c.paste_search("x").expect("a pause");
    c.search.pause_over(pause);
    let job = c.search_job(true).expect("a search");
    let hits = found(MERGE).into_iter().map(|(commit, _)| commit).collect();
    c.finish_search(&job, Ok(hits));
    assert!(c.shows_hits());
    assert_eq!(width(&c, false), None);
}

#[test]
fn rows_are_matched_by_id_and_a_missing_one_hides_the_column() {
    let mut c = loaded(MERGE);
    let mut lines = c.lines(false);
    lines.reverse();
    let column = c.column(&lines).expect("a column");
    for (line, (commit, row)) in lines.iter().zip(&column.rows) {
        let Line::Commit(shown) = line else {
            panic!("only commits");
        };
        assert!(*commit);
        assert_eq!(*row, &c.graph[&shown.id]);
    }

    // A graph of another list, a graph with one row less, and none at all.
    for graph in [
        graph_of(&found(&[(7, &[8, 9])])),
        graph_of(&found(&MERGE[..3])),
        Graph::default(),
    ] {
        c.graph = graph;
        assert_eq!(width(&c, false), None);
    }
}

#[test]
fn the_width_follows_the_furthest_lane_up_to_six() {
    // One commit with this many parents takes this many lanes.
    for (lanes, expected) in [
        (1, None),
        (2, Some(20.0)),
        (6, Some(60.0)),
        (7, Some(60.0)),
        (41, Some(60.0)),
    ] {
        let parents: Vec<u32> = (100..100 + lanes).collect();
        let c = loaded(&[(1, &parents)]);
        assert_eq!(width(&c, false), expected, "{lanes} lanes");
    }
}

#[test]
fn an_open_commit_passes_its_lines_below_by_its_details() {
    let mut c = loaded(MERGE);
    open(&mut c, 1);
    let lines = c.lines(false);
    let column = c.column(&lines).expect("a column");
    assert!(lines.len() > 4);
    for (n, (commit, row)) in column.rows.iter().enumerate() {
        assert_eq!(*commit, matches!(lines[n], Line::Commit(_)));
        if !commit {
            assert_eq!(*row, &c.graph["1"]);
        }
    }
}

#[test]
fn the_graph_lives_and_dies_with_the_list() {
    let mut c = Commits::default();
    let old = load(&mut c, MERGE);
    assert_eq!(c.graph.len(), 4);

    let job = load(&mut c, LINEAR);
    assert_eq!(c.graph, graph_of(&found(LINEAR)), "replaced");

    c.finish(&job, Loaded::List(Err("broken".into())));
    c.keep_graph(&job, Graph::default());
    assert!(c.graph.is_empty(), "an error");

    load(&mut c, MERGE);
    c.finish(&job, Loaded::List(Ok(Vec::new())));
    assert!(c.graph.is_empty(), "a list without a graph");

    for folder in [tab("b"), None] {
        let mut c = loaded(MERGE);
        c.sync(folder, c.signal, false);
        assert!(c.graph.is_empty(), "{folder:?}");
        // The answer for the old folder comes late.
        c.finish(&old, Loaded::List(Ok(Vec::new())));
        c.keep_graph(&old, graph_of(&found(MERGE)));
        assert!(c.graph.is_empty(), "late, {folder:?}");
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=ann", "-c", "user.email=a@b.c"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {why}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn the_list_job_reads_the_list_and_its_graph() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    let commit = |name: &str| git(repo, &["commit", "-q", "--allow-empty", "-m", name]);
    git(repo, &["init", "-q", "-b", "main"]);
    commit("a");
    git(repo, &["checkout", "-q", "-b", "side"]);
    commit("b");
    git(repo, &["checkout", "-q", "main"]);
    commit("c");
    git(repo, &["merge", "-q", "--no-ff", "side", "-m", "d"]);

    let job = Job::List {
        epoch: 0,
        cwd: repo.to_path_buf(),
    };
    let (loaded, patch, graph) = job.run_with_graph();
    let Loaded::List(Ok(list)) = loaded else {
        panic!("a list");
    };
    assert!(patch.is_none());
    assert_eq!(Ok(list), recent_commits(repo, 50));

    let log = git(repo, &["log", "--format=%H %P", "HEAD"]);
    let nodes: Vec<Node> = log
        .lines()
        .map(|line| {
            let mut ids = line.split_whitespace();
            Node {
                id: ids.next().unwrap(),
                parents: ids.collect(),
            }
        })
        .collect();
    let ids = nodes.iter().map(|node| node.id.to_string());
    let expected: Graph = ids.zip(layout(&nodes)).collect();
    assert_eq!(graph, expected);
    assert!(graph.values().any(|row| row.dot > 0));

    let none = tempfile::tempdir().unwrap();
    let job = Job::List {
        epoch: 0,
        cwd: none.path().to_path_buf(),
    };
    let (loaded, _, graph) = job.run_with_graph();
    assert!(matches!(loaded, Loaded::List(Err(_))));
    assert!(graph.is_empty());
}

/// Where a box stands in a row `height` high: left, right, top, bottom.
fn place(mut mark: Div, height: f32) -> [f32; 4] {
    let style = mark.style();
    assert_eq!(style.position, Some(Position::Absolute));
    let of = |length: Option<Length>, whole: f32| {
        length.map(|length| match length {
            Length::Definite(DefiniteLength::Fraction(part)) => part * whole,
            Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(p))) => f32::from(p),
            other => panic!("{other:?}"),
        })
    };
    let left = of(style.inset.left, 0.0).expect("a left");
    let right = left + of(style.size.width, 0.0).expect("a width");
    let margin = of(style.margin.top, 0.0).unwrap_or_default();
    let top = of(style.inset.top, height).expect("a top") + margin;
    let bottom = match of(style.size.height, height) {
        Some(tall) => top + tall,
        None => height - of(style.inset.bottom, height).expect("a bottom"),
    };
    [left, right, top, bottom]
}

fn places(commit: bool, row: &Row, width: f32, last: bool, height: f32) -> Vec<[f32; 4]> {
    let marks = boxes(commit, row, width, last, rgb(0x111111), rgb(0x222222));
    marks.into_iter().map(|mark| place(mark, height)).collect()
}

#[test]
fn a_commit_row_draws_its_halves_the_line_across_and_the_dot() {
    let row = Row {
        dot: 1,
        above: vec![0, 1],
        below: vec![0, 2],
        linked: vec![0, 2],
    };
    assert_eq!(
        places(true, &row, 30.0, false, 20.0),
        [
            [4.5, 5.5, 0.0, 10.0],
            [14.5, 15.5, 0.0, 10.0],
            [4.5, 5.5, 10.0, 24.0],
            [24.5, 25.5, 10.0, 24.0],
            [4.5, 25.5, 9.5, 10.5],
            [12.0, 18.0, 7.0, 13.0],
        ]
    );
    // A row of details, the last one.
    assert_eq!(
        places(false, &row, 30.0, true, 20.0),
        [[4.5, 5.5, 0.0, 20.0], [24.5, 25.5, 0.0, 20.0]]
    );
}

#[test]
fn nothing_is_drawn_past_lane_5() {
    let across = |dot, linked: &[usize]| Row {
        dot,
        above: Vec::new(),
        below: Vec::new(),
        linked: linked.to_vec(),
    };
    let dot_0 = [2.0, 8.0, 7.0, 13.0];
    for (row, expected) in [
        (across(0, &[9]), vec![[4.5, 60.0, 9.5, 10.5], dot_0]),
        (across(7, &[1]), vec![[14.5, 60.0, 9.5, 10.5]]),
        (across(7, &[6, 9]), Vec::new()),
        (across(40, &[]), Vec::new()),
    ] {
        let drawn = places(true, &row, 60.0, false, 20.0);
        assert_eq!(drawn, expected, "{row:?}");
    }
    let far = Row {
        dot: 0,
        above: vec![5, 6, 40],
        below: vec![5, 6, 40],
        linked: Vec::new(),
    };
    let drawn = places(false, &far, 60.0, true, 20.0);
    assert_eq!(drawn, [[54.5, 55.5, 0.0, 20.0]]);
}

/// A small generator, so that a failing history is the same on every run.
fn random(seed: &mut u64) -> u32 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (*seed >> 33) as u32
}

/// The lanes with a line at the height `y`.
fn lanes_at(places: &[[f32; 4]], y: f32) -> Vec<f32> {
    let at = |p: &&[f32; 4]| p[1] - p[0] == 1.0 && p[2] <= y && p[3] >= y && p[3] - p[2] > 1.0;
    places.iter().filter(at).map(|p| p[0]).collect()
}

#[test]
fn the_lines_of_neighbouring_rows_meet() {
    let mut seed = 1;
    let (mut shown, mut after_details) = (0, 0);
    for _ in 0..500 {
        let count = 2 + random(&mut seed) % 20;
        let history: Vec<(u32, Vec<u32>)> = (0..count)
            .map(|id| {
                let parents = (0..random(&mut seed) % 4)
                    .map(|_| id + 1 + random(&mut seed) % 6)
                    .collect();
                (id, parents)
            })
            .collect();
        let history: Vec<(u32, &[u32])> = history.iter().map(|(id, p)| (*id, &p[..])).collect();
        let mut c = loaded(&history);
        if random(&mut seed) % 2 == 0 {
            // Also the last shown commit, whose details end the section.
            open(&mut c, random(&mut seed) % count);
        }
        let lines = c.lines(random(&mut seed) % 2 == 0);
        let Some(column) = c.column(&lines) else {
            continue;
        };
        shown += 1;
        assert_eq!(column.rows.len(), lines.len());
        let details = column.rows.windows(2);
        after_details += details.filter(|w| !w[0].0 && w[1].0).count();
        let rows: Vec<(f32, Vec<[f32; 4]>)> = column
            .rows
            .iter()
            .enumerate()
            .map(|(n, (commit, row))| {
                let height = 14.0 + (random(&mut seed) % 20) as f32;
                let last = n + 1 == lines.len();
                (height, places(*commit, row, column.width, last, height))
            })
            .collect();
        for (_, row) in &rows {
            let inside = |p: &[f32; 4]| p[0] >= 0.0 && p[1] <= column.width;
            assert!(row.iter().all(inside), "over the text");
        }
        assert!(lanes_at(&rows[0].1, 0.0).is_empty(), "a line up to nothing");
        let (height, last) = &rows[rows.len() - 1];
        assert!(last.iter().all(|p| p[3] <= *height), "past the last row");
        for (upper, lower) in rows.iter().zip(&rows[1..]) {
            let (height, upper) = upper;
            let next = height + Space::XS;
            let down = lanes_at(upper, next);
            assert!(upper.iter().all(|p| p[3] <= next), "onto the next row");
            assert_eq!(down, lanes_at(&lower.1, 0.0), "{history:?}");
        }
    }
    assert!(shown > 100 && after_details > 20, "{shown} {after_details}");
}

/// A history with every odd parent: many, repeated, its own, above it, not listed.
fn odd_history(seed: &mut u64) -> Vec<(u32, Vec<u32>)> {
    let count = 1 + random(seed) % 50;
    // Some histories are one line, which has no column.
    if random(seed) % 8 == 0 {
        return (0..count).map(|id| (id, vec![id + 1])).collect();
    }
    let many = if random(seed) % 3 == 0 { 12 } else { 3 };
    (0..count)
        .map(|id| {
            let parents = (0..random(seed) % many)
                .map(|_| match random(seed) % 12 {
                    0 => id,
                    1 => id.saturating_sub(1 + random(seed) % 5),
                    2 => 1000 + random(seed) % 4,
                    3 => id + 1,
                    _ => id + 1 + random(seed) % 15,
                })
                .collect();
            (id, parents)
        })
        .collect()
}

#[test]
fn every_row_of_an_odd_history_draws_exactly_its_graph_row() {
    let (line, dot) = (rgb(0x111111), rgb(0x222222));
    let mut seed = 7;
    let (mut with, mut without, mut cut, mut far_dot) = (0, 0, 0, 0);
    for case in 0..600 {
        let history = odd_history(&mut seed);
        let history: Vec<(u32, &[u32])> = history.iter().map(|(id, p)| (*id, &p[..])).collect();
        let all = found(&history);
        let nodes: Vec<Node> = all
            .iter()
            .map(|(commit, parents)| Node {
                id: &commit.id,
                parents: parents.iter().map(String::as_str).collect(),
            })
            .collect();
        let graph = layout(&nodes);
        let expanded = case % 2 == 0;
        let shown = if expanded {
            graph.len()
        } else {
            graph.len().min(5)
        };
        let lanes = |row: &Row| {
            let lines = row.above.iter().chain(&row.below).chain(&row.linked);
            lines.chain([&row.dot]).copied().max().unwrap_or(0)
        };
        let furthest = graph[..shown].iter().map(lanes).max().unwrap_or(0);
        let wide = (furthest > 0).then(|| (furthest + 1).min(6) as f32 * 10.0);

        let c = loaded(&history);
        let lines = c.lines(expanded);
        let column = c.column(&lines);
        assert_eq!(column.as_ref().map(|c| c.width), wide, "{history:?}");
        let Some(column) = column else {
            without += 1;
            continue;
        };
        with += 1;
        assert_eq!(column.rows.len(), shown);
        for (n, ((commit, row), expected)) in column.rows.iter().zip(&graph).enumerate() {
            let what = format!("row {n} of {history:?}");
            assert!(*commit && *row == expected, "{what}");
            let height = 15.0 + (n % 9) as f32;
            let width = column.width;
            let last = n + 1 == shown;
            let mut dots = Vec::new();
            let (mut up, mut down, mut across) = (Vec::new(), Vec::new(), Vec::new());
            for mut mark in boxes(true, row, width, last, line, dot) {
                let fill = mark.style().background.clone();
                let round = mark.style().corner_radii.top_left.is_some();
                let [left, right, top, bottom] = place(mark, height);
                assert!(left >= 0.0 && right <= width && left < right, "{what}");
                if round {
                    assert_eq!(fill, Some(dot.into()), "{what}");
                    assert_eq!((right - left, bottom - top), (6.0, 6.0), "{what}");
                    assert_eq!((top + bottom) / 2.0, height / 2.0, "{what}");
                    dots.push((left + right) / 2.0);
                    continue;
                }
                assert_eq!(fill, Some(line.into()), "{what}");
                if bottom - top == 1.0 {
                    assert_eq!((top + bottom) / 2.0, height / 2.0, "{what}");
                    across.push((left, right));
                    continue;
                }
                assert_eq!(right - left, 1.0, "{what}");
                let end = height + if last { 0.0 } else { Space::XS };
                if top == 0.0 {
                    assert_eq!(bottom, height / 2.0, "{what}");
                    up.push(left + 0.5);
                } else {
                    assert_eq!((top, bottom), (height / 2.0, end), "{what}");
                    down.push(left + 0.5);
                }
            }
            let centres = |lanes: &[usize]| {
                let drawn = lanes.iter().filter(|&&lane| lane < 6);
                drawn
                    .map(|&lane| lane as f32 * 10.0 + 5.0)
                    .collect::<Vec<_>>()
            };
            assert_eq!(up, centres(&row.above), "{what}");
            assert_eq!(down, centres(&row.below), "{what}");
            assert_eq!(dots, centres(&[row.dot]), "{what}");
            far_dot += usize::from(row.dot >= 6);
            let mut ends = row.linked.clone();
            ends.push(row.dot);
            ends.sort_unstable();
            let (first, furthest) = (ends[0], ends[ends.len() - 1]);
            if row.linked.is_empty() || first >= 6 {
                assert!(across.is_empty(), "{what}");
                continue;
            }
            let left = first as f32 * 10.0 + 4.5;
            let right = furthest as f32 * 10.0 + 5.5;
            cut += usize::from(right > width);
            assert_eq!(across, [(left, right.min(width))], "{what}");
        }
    }
    let seen = [with, without, cut, far_dot];
    assert!(seen.iter().all(|&n| n > 20), "{seen:?}");
}

#[test]
fn the_list_job_agrees_with_git_on_an_awkward_repository() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("a repo é");
    std::fs::create_dir(&repo).unwrap();
    let job = Job::List {
        epoch: 0,
        cwd: repo.clone(),
    };
    git(&repo, &["init", "-q", "-b", "main"]);
    let (loaded, _, graph) = job.run_with_graph();
    assert!(matches!(loaded, Loaded::List(Ok(list)) if list.is_empty()));
    assert!(graph.is_empty(), "no commit yet");

    let commit = |name: &str| git(&repo, &["commit", "-q", "--allow-empty", "-m", name]);
    for n in 0..45 {
        commit(&format!("old {n}"));
    }
    for side in ["one", "two", "three"] {
        git(&repo, &["checkout", "-q", "-b", side, "main~3"]);
        commit(side);
        commit(&format!("{side} \"quoted\" ünicode"));
    }
    git(&repo, &["checkout", "-q", "--orphan", "alone"]);
    commit("alone");
    git(&repo, &["checkout", "-q", "main"]);
    commit("main");
    git(
        &repo,
        &[
            "merge", "-q", "--no-ff", "one", "two", "three", "-m", "octopus",
        ],
    );
    git(
        &repo,
        &[
            "merge",
            "-q",
            "--allow-unrelated-histories",
            "alone",
            "-m",
            "joined",
        ],
    );
    git(&repo, &["config", "log.decorate", "full"]);
    git(&repo, &["config", "log.abbrevCommit", "true"]);

    let (loaded, _, graph) = job.run_with_graph();
    let Loaded::List(Ok(list)) = loaded else {
        panic!("a list");
    };
    assert_eq!(list.len(), 50);
    assert_eq!(Ok(&list), recent_commits(&repo, 50).as_ref());
    let log = git(&repo, &["rev-list", "--all", "--parents"]);
    let parents: std::collections::HashMap<&str, Vec<&str>> = log
        .lines()
        .map(|line| {
            let mut ids = line.split_whitespace();
            (ids.next().unwrap(), ids.collect())
        })
        .collect();
    let nodes: Vec<Node> = list
        .iter()
        .map(|commit| Node {
            id: &commit.id,
            parents: parents[commit.id.as_str()].clone(),
        })
        .collect();
    let ids = list.iter().map(|commit| commit.id.clone());
    let expected: Graph = ids.zip(layout(&nodes)).collect();
    assert_eq!(graph, expected);

    let changes = Job::Changes {
        epoch: 0,
        cwd: repo.clone(),
        id: list[0].id.clone(),
    };
    let (loaded, patch, graph) = changes.run_with_graph();
    assert!(matches!(loaded, Loaded::Changes(Ok(_))));
    assert!(patch.is_some() && graph.is_empty());
}

#[test]
fn an_answer_about_one_commit_leaves_the_graph() {
    let mut c = loaded(MERGE);
    let changes = Job::Changes {
        epoch: c.epoch,
        cwd: "a".into(),
        id: "1".into(),
    };
    c.keep_graph(&changes, Graph::new());
    assert_eq!(c.graph, graph_of(&found(MERGE)));
    // The list is being read again: the old one stays, and its graph with it.
    assert_eq!(c.sync(tab("a"), None, true).len(), 1);
    assert_eq!(width(&c, false), Some(20.0));
}
