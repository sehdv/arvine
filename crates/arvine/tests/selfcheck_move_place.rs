//! `arvine move` with a place: parsing, and the answer and layout against a live app.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use arvine::cli::{parse_args, run_ipc_command, Command};
use arvine_mux::ipc::IpcServer;
use arvine_mux::ipc::Place::{self, Above, Below, LeftOf, RightOf, SwapWith};
use arvine_mux::workspace::{PaneId, SplitAxis, SplitNode, WorkspaceManager};
use tempfile::tempdir;

const FLAGS: [(&str, Place); 5] = [
    ("--left-of", LeftOf),
    ("--right-of", RightOf),
    ("--above", Above),
    ("--below", Below),
    ("--swap-with", SwapWith),
];

type Parsed = (String, Option<Command>);

fn parse(line: &str) -> Result<Command, String> {
    let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    parse_args(&words)
}

#[test]
fn move_parses_one_place_and_keeps_the_other_forms() {
    let usage = parse("bogus").unwrap_err();
    let max = u64::MAX;
    let mut table: Vec<Parsed> = Vec::new();
    for (flag, place) in FLAGS {
        for (ws, pane, target) in [(1, 4, 2), (3, 7, 7), (max, max, 0)] {
            let command = Command::Place {
                workspace: ws,
                pane,
                target,
                place,
            };
            table.push((format!("move {ws} {pane} {flag} {target}"), Some(command)));
        }
        for bad in [
            format!("move 1 4 {flag}"),
            format!("move 1 4 {flag} x"),
            format!("move 1 4 {flag} -2"),
            format!("move 1 4 {flag}=2"),
            format!("move x 4 {flag} 2"),
            format!("move 1 x {flag} 2"),
            format!("move 1 {flag} 2"),
            format!("move {flag} 2 1 4"),
            format!("move 1 4 2 {flag}"),
            format!("move 1 4 {flag} 2 3"),
            format!("move 1 4 {flag} 18446744073709551616"),
            format!("move 1 4 --to 2 {flag} 3"),
            format!("move 1 4 {flag} 3 --to 2"),
            format!("move 1 4 {flag} --to"),
            format!("detach 1 4 {flag} 2"),
        ] {
            table.push((bad, None));
        }
        for (second, _) in FLAGS {
            table.push((format!("move 1 4 {flag} 2 {second} 3"), None));
            table.push((format!("move 1 4 {flag} {second}"), None));
        }
    }
    for bad in [
        "move 1 4",
        "move 1 4 2",
        "move 1 4 --beside 2",
        "move 1 4 left-of 2",
    ] {
        table.push((bad.to_string(), None));
    }
    let to = Command::Move {
        workspace: 1,
        pane: 4,
        to: 2,
    };
    table.push(("move 1 4 --to 2".to_string(), Some(to)));
    let detach = Command::Detach {
        workspace: 1,
        pane: 4,
        name: None,
    };
    table.push(("detach 1 4".to_string(), Some(detach)));

    for (line, expected) in table {
        assert_eq!(
            parse(&line),
            expected.ok_or_else(|| usage.clone()),
            "{line}"
        );
    }
}

/// The tree without ratios: `h(..)` is left and right, `v(..)` is above and below.
fn shape(node: &SplitNode) -> String {
    match node {
        SplitNode::Leaf(id) => id.to_string(),
        SplitNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            let axis = match axis {
                SplitAxis::Horizontal => "h",
                SplitAxis::Vertical => "v",
            };
            format!("{axis}({},{})", shape(first), shape(second))
        }
    }
}

fn numbers(text: &str) -> Vec<u64> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect()
}

#[tokio::test]
async fn every_place_answers_and_arrives_and_a_refusal_changes_nothing() {
    // Pane 1 is left of pane 2; the flag moves `pane` relative to `target`.
    let table = [
        (LeftOf, "left of", 2, 1, "h(2,1)"),
        (LeftOf, "left of", 1, 2, "h(1,2)"),
        (RightOf, "right of", 1, 2, "h(2,1)"),
        (RightOf, "right of", 2, 1, "h(1,2)"),
        (Above, "above", 2, 1, "v(2,1)"),
        (Below, "below", 2, 1, "v(1,2)"),
        (SwapWith, "swapped", 2, 1, "h(2,1)"),
    ];
    for (place, relation, pane, target, after) in table {
        let dir = tempdir().unwrap();
        let mut manager = WorkspaceManager::new();
        let (ws, first) = manager.create_workspace("one", dir.path().to_path_buf());
        let second = manager
            .split_pane(ws, first, SplitAxis::Horizontal)
            .unwrap();
        let (_, stranger) = manager.create_workspace("two", dir.path().to_path_buf());
        let ids = [first, second];
        let (pane, target) = (ids[pane - 1], ids[target - 1]);
        let manager = Arc::new(Mutex::new(manager));
        let _server = IpcServer::start(dir.path(), manager.clone()).await.unwrap();
        let layout = || shape(&manager.lock().unwrap().workspace(ws).unwrap().layout);
        let command = |pane, target| Command::Place {
            workspace: ws,
            pane,
            target,
            place,
        };
        let expected = after
            .replace('1', "a")
            .replace('2', &second.to_string())
            .replace('a', &first.to_string());

        let answer = run_ipc_command(dir.path(), &command(pane, target))
            .await
            .unwrap();
        assert!(answer.contains(relation), "{place:?}: {answer}");
        assert_eq!(numbers(&answer), [pane, target], "{place:?}: {answer}");
        assert_eq!(layout(), expected, "{place:?} {pane} {target}");

        let before = layout();
        for (pane, target) in [(pane, pane), (pane, 99), (99, target), (pane, stranger)] {
            let refused = run_ipc_command(dir.path(), &command(pane, target)).await;
            assert!(
                refused.as_ref().is_err_and(|m| !m.is_empty()),
                "{place:?} {pane} {target}: {refused:?}"
            );
            assert_eq!(layout(), before, "{place:?} {pane} {target}");
        }
    }
}

/// Every line of up to five words after `move`, checked against the rule of the command.
#[test]
fn only_a_whole_move_command_parses() {
    let flags = FLAGS.map(|(flag, _)| flag);
    let mut words = vec!["1", "+4", "04", "0", "-1", "x", "", " 2", "1.5", "\u{ff12}"];
    words.extend([
        "--to",
        "--Left-of",
        "--left-of ",
        "\u{2014}above",
        "--swap",
        "--",
    ]);
    words.extend(flags);
    let id = |word: &str| word.parse::<u64>().is_ok();
    let n = words.len();
    let (mut checked, mut places, mut moves) = (0, 0, 0);
    for length in 0..=5u32 {
        for number in 0..n.pow(length) {
            let mut line = vec!["move".to_string()];
            line.extend((0..length).map(|i| words[number / n.pow(i) % n].to_string()));
            let fits = match line.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                [_, ws, pane, flag, last] if id(ws) && id(pane) && id(last) => Some(flag),
                _ => None,
            };
            match parse_args(&line) {
                Ok(Command::Place { place, .. }) => {
                    assert!(
                        fits.is_some_and(|f| FLAGS.contains(&(f, place))),
                        "{line:?}"
                    );
                    places += 1;
                }
                Ok(Command::Move { .. }) => {
                    assert_eq!(fits, Some("--to"), "{line:?}");
                    moves += 1;
                }
                other => {
                    let known = fits.is_some_and(|f| f == "--to" || flags.contains(&f));
                    assert!(other.is_err() && !known, "{line:?}: {other:?}");
                }
            }
            checked += 1;
        }
    }
    let ids = words.iter().filter(|w| id(w)).count();
    assert_eq!(checked, (0..=5).map(|l| n.pow(l)).sum::<usize>());
    assert_eq!((places, moves), (5 * ids.pow(3), ids.pow(3)));
}

#[test]
fn the_help_and_the_readme_offer_every_place_that_parses() {
    let usage = parse("bogus").unwrap_err();
    let readme = include_str!("../../../README.md");
    let commands = readme.split("## CLI Commands").nth(1).unwrap();
    let block = commands.split("```").nth(1).unwrap();
    let entries: [Vec<&str>; 2] = [usage.split(" | arvine ").collect(), block.lines().collect()];
    for entries in entries {
        let mut offered = Vec::new();
        for entry in entries {
            let entry = entry.trim_start_matches("arvine ");
            let words: Vec<&str> = entry.split_whitespace().take(5).collect();
            if let ["move", _, _, choice, _] = words[..] {
                offered.extend(choice.split('|'));
            }
        }
        for flag in FLAGS.map(|(flag, _)| flag).into_iter().chain(["--to"]) {
            assert!(offered.contains(&flag), "{flag}: {offered:?}");
        }
    }
}

/// Left, top, right and bottom of every pane.
fn rects(node: &SplitNode, area: [f32; 4], out: &mut BTreeMap<PaneId, [f32; 4]>) {
    match node {
        SplitNode::Leaf(id) => {
            out.insert(*id, area);
        }
        SplitNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (mut a, mut b) = (area, area);
            let low = match axis {
                SplitAxis::Horizontal => 0,
                SplitAxis::Vertical => 1,
            };
            let cut = area[low] + (area[low + 2] - area[low]) * ratio;
            a[low + 2] = cut;
            b[low] = cut;
            rects(first, a, out);
            rects(second, b, out);
        }
    }
}

#[tokio::test]
async fn every_pair_of_four_panes_ends_up_as_the_answer_says() {
    let mut cases = 0;
    for (flag, place) in FLAGS {
        for from in 0..4 {
            for to in (0..4).filter(|&to| to != from) {
                let dir = tempdir().unwrap();
                let mut manager = WorkspaceManager::new();
                let (ws, first) = manager.create_workspace("one", dir.path().to_path_buf());
                let mut ids = vec![first];
                for axis in [
                    SplitAxis::Horizontal,
                    SplitAxis::Vertical,
                    SplitAxis::Horizontal,
                ] {
                    ids.push(manager.split_pane(ws, ids[ids.len() - 1], axis).unwrap());
                }
                let (pane, target) = (ids[from], ids[to]);
                let manager = Arc::new(Mutex::new(manager));
                let _server = IpcServer::start(dir.path(), manager.clone()).await.unwrap();
                let now = || {
                    let mut out = BTreeMap::new();
                    let manager = manager.lock().unwrap();
                    let layout = &manager.workspace(ws).unwrap().layout;
                    rects(layout, [0.0, 0.0, 1.0, 1.0], &mut out);
                    out
                };
                let command = Command::Place {
                    workspace: ws,
                    pane,
                    target,
                    place,
                };
                let case = format!("{flag} {pane} {target}");

                let start = now();
                let answer = run_ipc_command(dir.path(), &command).await.unwrap();
                assert_eq!(numbers(&answer), [pane, target], "{case}: {answer}");
                let end = now();
                assert_eq!(end.len(), 4, "{case}");
                let (a, b) = (end[&pane], end[&target]);
                let side_by_side = a[1] < b[3] && b[1] < a[3];
                let stacked = a[0] < b[2] && b[0] < a[2];
                let holds = match place {
                    LeftOf => side_by_side && a[2] <= b[0],
                    RightOf => side_by_side && b[2] <= a[0],
                    Above => stacked && a[3] <= b[1],
                    Below => stacked && b[3] <= a[1],
                    SwapWith => {
                        let mut swapped = start.clone();
                        swapped.insert(pane, start[&target]);
                        swapped.insert(target, start[&pane]);
                        end == swapped
                    }
                };
                assert!(holds, "{case}: {start:?} -> {end:?}");

                let again = run_ipc_command(dir.path(), &command).await.unwrap();
                assert_eq!(again, answer, "{case}");
                let expected = if place == SwapWith { start } else { end };
                assert_eq!(now(), expected, "{case}: repeated");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 5 * 4 * 3);
}

#[tokio::test]
async fn without_a_running_app_no_place_reports_success() {
    let dir = tempdir().unwrap();
    for (_, place) in FLAGS {
        let command = Command::Place {
            workspace: 1,
            pane: 2,
            target: 1,
            place,
        };
        let result = run_ipc_command(dir.path(), &command).await;
        assert!(result.is_err_and(|m| !m.is_empty()), "{place:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_program_prints_the_answer_or_the_refusal() {
    let dir = tempdir().unwrap();
    let mut manager = WorkspaceManager::new();
    let (ws, first) = manager.create_workspace("one", dir.path().to_path_buf());
    let second = manager
        .split_pane(ws, first, SplitAxis::Horizontal)
        .unwrap();
    let manager = Arc::new(Mutex::new(manager));
    let _server = IpcServer::start(dir.path(), manager.clone()).await.unwrap();
    for (flag, _) in FLAGS {
        for (target, works) in [(first, true), (second, false)] {
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_arvine"))
                .args(["move", &ws.to_string(), &second.to_string(), flag])
                .arg(target.to_string())
                .env("ARVINE_HOME", dir.path())
                .output()
                .unwrap();
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
            let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
            let case = format!("{flag} {target}: {stdout:?} {stderr:?}");
            assert_eq!(out.status.code(), Some(i32::from(!works)), "{case}");
            assert_eq!(stdout.is_empty(), !works, "{case}");
            assert_eq!(stderr.is_empty(), works, "{case}");
        }
    }
}
