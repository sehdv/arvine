//! The group chips of command search: what Tab does, what an empty list says and which rows
//! carry a heading.

use std::path::PathBuf;

use arvine_mux::workspace::WorkspaceManager;

use super::{chip_step, empty_text, palette_heading};
use crate::gui::file_search::Group;
use crate::palette::{build_palette_entries, PaletteAction};

#[test]
fn only_tab_and_shift_tab_step_the_groups() {
    for bits in 0..8u8 {
        let (control, alt, shift) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        // Some(true) steps back.
        let want = (!control && !alt).then_some(shift);
        assert_eq!(
            chip_step(control, alt, shift),
            want,
            "{control} {alt} {shift}"
        );
    }
}

#[test]
fn only_files_with_a_name_under_two_characters_asks_for_more() {
    const ASK: &str = "Type at least two letters of a file name";
    const NONE: &str = "No matching commands, tabs, panes, or files";
    let queries = [
        ("", true),
        ("   ", true),
        ("a", true),
        (" a ", true),
        ("é", true),
        ("a:12", true),
        ("ab", false),
        ("éé", false),
        ("ab:3", false),
        ("zzzz", false),
    ];
    for (query, short) in queries {
        for group in Group::EACH {
            let want = if short && group == Group::Files {
                ASK
            } else {
                NONE
            };
            assert_eq!(empty_text(group, query), want, "{group:?} {query:?}");
        }
    }
}

/// Every short and long name, padded, with and without a line to open at.
#[test]
fn padding_and_a_line_number_are_not_letters_of_the_name() {
    let names = [
        "", "a", ":", "é", "日", "😀", "ab", "éé", "日本", "a b", "abc", "a:", "a:0", "a:x",
    ];
    let pads = ["", " ", "\t", " \u{a0} "];
    let lines = ["", ":1", ":12", ":3:4"];
    let mut cases = 0;
    for name in names {
        for before in pads {
            for after in pads {
                for line in lines {
                    let query = format!("{before}{name}{line}{after}");
                    // With no name before it, a line number is itself what was typed.
                    let short = if name.is_empty() {
                        line.is_empty()
                    } else {
                        name.chars().count() < 2
                    };
                    let ask = empty_text(Group::Files, &query).starts_with("Type at least");
                    assert_eq!(ask, short, "{query:?}");
                    for group in [Group::All, Group::Commands, Group::Places] {
                        let text = empty_text(group, &query);
                        assert!(text.starts_with("No matching"), "{group:?} {query:?}");
                    }
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 14 * 4 * 4 * 4);
}

#[test]
fn a_heading_opens_each_group_and_only_files_while_searching() {
    let mut manager = WorkspaceManager::new();
    manager.create_workspace("qx".to_string(), std::env::temp_dir());
    let open: Vec<_> = manager.workspaces().into_iter().cloned().collect();
    let mut actions: Vec<_> = build_palette_entries(&open)
        .into_iter()
        .map(|entry| entry.action)
        .collect();
    actions.push(PaletteAction::OpenFile {
        root: PathBuf::from("root"),
        path: "a.rs".to_string(),
        line: None,
    });
    let name = |action: &PaletteAction| match action {
        PaletteAction::FocusWorkspace(_) | PaletteAction::FocusPane(..) => "Tabs and panes",
        PaletteAction::OpenFile { .. } => "Files",
        _ => "Commands",
    };
    for kind in ["Commands", "Tabs and panes", "Files"] {
        assert!(actions.iter().any(|a| name(a) == kind), "no {kind} row");
    }
    for action in &actions {
        for previous in std::iter::once(None).chain(actions.iter().map(Some)) {
            for query in ["", " ", "é", "ab", "ab:3"] {
                let opens = previous.map(name) != Some(name(action));
                let headed = query.is_empty() || name(action) == "Files";
                assert_eq!(
                    palette_heading(query, previous, action),
                    (opens && headed).then_some(name(action)),
                    "{query:?} {previous:?} {action:?}"
                );
            }
        }
    }
}
