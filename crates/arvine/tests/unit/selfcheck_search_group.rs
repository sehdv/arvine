//! Command search limited to one group of its entries.

use std::path::PathBuf;

use super::{hits, FileSearch, Group, Listed};
use crate::palette::{build_palette_entries, filter_palette, PaletteAction, PaletteEntry};
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

use Group::{All, Commands, Files, Places};

fn actions() -> Vec<(PaletteAction, Group)> {
    use PaletteAction::*;
    let file = |line| OpenFile {
        root: PathBuf::from("/repo"),
        path: "ab.rs".to_string(),
        line,
    };
    vec![
        (NewWorkspace, Commands),
        (NewWorktree, Commands),
        (SplitRight, Commands),
        (SplitDown, Commands),
        (ClosePane, Commands),
        (ToggleBarn, Commands),
        (ToggleDiff, Commands),
        (CodePeek, Commands),
        (ToggleGlass, Commands),
        (ToggleSync, Commands),
        (ToggleZoom, Commands),
        (ToggleZen, Commands),
        (NextUnread, Commands),
        (CopyBuffer, Commands),
        (ScrollBottom, Commands),
        (FocusWorkspace(0), Places),
        (FocusWorkspace(u64::MAX), Places),
        (FocusPane(1, 2), Places),
        (file(None), Files),
        (file(Some(7)), Files),
    ]
}

#[test]
fn every_action_has_its_group_and_never_all() {
    for (action, group) in actions() {
        assert_eq!(Group::of(&action), group, "{action:?}");
    }
}

#[test]
fn the_four_groups_have_their_order_labels_and_default() {
    let want = [
        (All, "All"),
        (Commands, "Commands"),
        (Places, "Tabs and panes"),
        (Files, "Files"),
    ];
    assert_eq!(Group::EACH.map(|group| (group, group.label())), want);
    assert_eq!(Group::default(), All);
    assert_eq!(FileSearch::default().group(), All);
}

#[test]
fn stepping_goes_round_both_ways_from_every_group() {
    let ring = [All, Commands, Places, Files];
    let mut search = FileSearch::default();
    for (at, from) in ring.into_iter().enumerate() {
        for (back, by) in [(false, 1), (true, 3)] {
            search.choose(from);
            search.choose(from);
            assert_eq!(search.group(), from);
            search.step(back);
            assert_eq!(search.group(), ring[(at + by) % 4], "{from:?} {back}");
            for _ in 0..3 {
                search.step(back);
            }
            assert_eq!(search.group(), from, "{back}");
        }
    }
}

fn listing(files: &[&str]) -> Option<Listed> {
    let files = files.iter().map(|f| f.to_string()).collect();
    Some((PathBuf::from("/repo"), files))
}

/// A list that mixes the three groups, in no group's order.
fn mixed() -> Vec<PaletteEntry> {
    let entry = |(action, _)| PaletteEntry {
        title: "row".to_string(),
        subtitle: String::new(),
        shortcut: None,
        action,
    };
    let mut rows: Vec<_> = actions().into_iter().map(entry).collect();
    // Files come from the search, not from the commands.
    rows.retain(|row| !matches!(row.action, PaletteAction::OpenFile { .. }));
    rows.reverse();
    rows.extend(build_palette_entries(&[]));
    rows.rotate_left(7);
    rows
}

/// Runs the search for `query` to the end.
fn answer(search: &mut FileSearch, query: &str) {
    let (ticket, root, files) = search.wanted(query).expect("wanted");
    let found = hits(&root, &files, query);
    assert!(search.found(ticket, query.to_string(), query, found));
}

/// Which entries a group is for, told apart from the code under test.
fn only(rows: &[PaletteEntry], group: Group) -> Vec<PaletteEntry> {
    use PaletteAction::{FocusPane, FocusWorkspace, OpenFile};
    let mut rows = rows.to_vec();
    rows.retain(|row| {
        let place = matches!(row.action, FocusWorkspace(_) | FocusPane(..));
        let file = matches!(row.action, OpenFile { .. });
        match group {
            All => true,
            Commands => !place && !file,
            Places => place,
            Files => file,
        }
    });
    rows
}

#[test]
fn each_group_gets_its_own_entries_in_their_order() {
    let mut search = FileSearch::default();
    let ticket = search.open();
    assert!(search.listed(ticket, listing(&["b/ab.rs", "ab.md", "zz"])));
    answer(&mut search, "ab");
    let commands = mixed();
    let whole = search.with_files(commands.clone(), "ab");
    assert_eq!(whole[..commands.len()], commands[..]);
    assert_eq!(whole.len(), commands.len() + 2);
    for group in Group::EACH {
        search.choose(group);
        for (query, rows) in [("ab", &whole), ("stale", &commands), ("", &commands)] {
            let got = search.with_files(commands.clone(), query);
            assert_eq!(got, only(rows, group), "{group:?} {query:?}");
            assert_eq!(got.is_empty(), group == Files && query != "ab");
            assert!(search.with_files(Vec::new(), "stale").is_empty());
        }
    }
}

#[test]
fn files_listed_and_found_in_another_group_show_after_changing_back() {
    for away in [Commands, Places] {
        for back in [All, Files] {
            let mut search = FileSearch::default();
            let ticket = search.open();
            search.choose(away);
            assert!(search.listed(ticket, listing(&["ab.rs"])));
            answer(&mut search, "ab");
            assert!(search.with_files(Vec::new(), "ab").is_empty());
            search.choose(back);
            assert_eq!(search.with_files(Vec::new(), "ab").len(), 1);
        }
    }
}

#[test]
fn closing_and_opening_again_go_back_to_all() {
    for group in Group::EACH {
        let mut search = FileSearch::default();
        search.choose(group);
        search.close();
        assert_eq!(search.group(), All, "close {group:?}");
        search.choose(group);
        search.open();
        assert_eq!(search.group(), All, "open {group:?}");
    }
}

/// Real tabs and panes, with names that look like commands, files and groups.
#[test]
fn any_query_ranks_a_group_as_it_ranks_the_whole_list() {
    const NAMES: [&str; 6] = ["split", "Files", "Commands", "ab.rs", "日本 é", ""];
    const QUERIES: [&str; 16] = [
        "",
        " ",
        "a",
        "ab",
        "AB",
        "ab:3",
        "split",
        "tab",
        "pane",
        "focus",
        "files",
        "commands",
        "日本",
        "é",
        "zzzzzz",
        "  switch  ",
    ];
    let files: Vec<_> = (0..20).map(|n| format!("split/ab{n}.rs")).collect();
    let files: Vec<_> = files.iter().map(String::as_str).chain(["日本.é"]).collect();
    let mut manager = WorkspaceManager::new();
    let mut cases = 0;
    for name in NAMES {
        let (id, pane) = manager.create_workspace(name, std::env::temp_dir());
        manager
            .split_pane(id, pane, SplitAxis::Horizontal)
            .expect("split");
        let open: Vec<_> = manager.workspaces().into_iter().cloned().collect();
        let commands = build_palette_entries(&open);
        for query in QUERIES {
            let mut search = FileSearch::default();
            let ticket = search.open();
            assert!(search.listed(ticket, listing(&files)));
            if let Some((ticket, root, files)) = search.wanted(query) {
                let rows = hits(&root, &files, query);
                assert!(search.found(ticket, query.to_string(), query, rows));
            }
            let whole = search.with_files(commands.clone(), query);
            let ranked: Vec<_> = filter_palette(&whole, query).into_iter().cloned().collect();
            let mut parts = 0;
            for group in Group::EACH {
                cases += 1;
                search.choose(group);
                let rows = search.with_files(commands.clone(), query);
                let got: Vec<_> = filter_palette(&rows, query).into_iter().cloned().collect();
                assert_eq!(got, only(&ranked, group), "{name:?} {query:?} {group:?}");
                if group != All {
                    parts += got.len();
                }
            }
            assert_eq!(parts, ranked.len(), "{name:?} {query:?}");
        }
    }
    assert_eq!(cases, 6 * 16 * 4);
}

#[derive(Clone, Copy, Debug)]
enum Event {
    Open,
    Close,
    Choose(Group),
    Step(bool),
    List,
    Search,
    Answer,
}

#[test]
fn every_short_order_of_events_keeps_the_group_and_the_files() {
    use Event::*;
    const EVENTS: [Event; 10] = [
        Open,
        Close,
        Choose(Commands),
        Choose(Files),
        Step(false),
        Step(true),
        List,
        Search,
        Answer,
        Choose(All),
    ];
    const LENGTH: u32 = 4;
    let commands = build_palette_entries(&[]);
    for mut code in 0..EVENTS.len().pow(LENGTH) {
        let mut order = Vec::new();
        for _ in 0..LENGTH {
            order.push(EVENTS[code % EVENTS.len()]);
            code /= EVENTS.len();
        }
        // Each order starts in an open search, so lists and answers are reached.
        let mut search = FileSearch::default();
        let mut ticket = search.open();
        let (mut at, mut open, mut listed, mut found) = (0, true, false, false);
        let mut sent = None;
        for event in &order {
            match *event {
                Open => {
                    ticket = search.open();
                    (at, open, listed, found) = (0, true, false, false);
                    sent = None;
                }
                Close => {
                    search.close();
                    (at, open, listed, found) = (0, false, false, false);
                }
                Choose(group) => {
                    search.choose(group);
                    at = Group::EACH.iter().position(|g| *g == group).expect("group");
                }
                Step(back) => {
                    search.step(back);
                    at = (at + if back { 3 } else { 1 }) % 4;
                }
                List => {
                    assert_eq!(search.listed(ticket, listing(&["ab.rs"])), open);
                    listed |= open;
                }
                Search => {
                    let wanted = search.wanted("ab");
                    assert_eq!(wanted.is_some(), listed, "{order:?}");
                    sent = wanted.or(sent);
                }
                Answer => {
                    if let Some((of, root, files)) = sent.take() {
                        let rows = hits(&root, &files, "ab");
                        let taken = search.found(of, "ab".to_string(), "ab", rows);
                        // A list after a close makes no old answer current.
                        assert_eq!(taken, open && of == ticket, "{order:?}");
                        found |= taken;
                    }
                }
            }
            let group = Group::EACH[at];
            assert_eq!(search.group(), group, "{order:?}");
            let files = usize::from(found && (group == All || group == Files));
            let rest = only(&commands, group).len();
            let shown = search.with_files(commands.clone(), "ab").len();
            assert_eq!(shown, rest + files, "{order:?}");
        }
    }
}
