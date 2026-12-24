//! Command search guards: every match is returned however many are open, the commands come
//! before the workspaces and panes, and text from outside is one line that keeps its label.
#![allow(warnings, clippy::all)]

use arvine::palette::{build_palette_entries, filter_palette, PaletteAction, PaletteEntry};
use arvine_mux::flatten_line;
use arvine_mux::workspace::{Workspace, WorkspaceManager};

fn open(count: usize) -> Vec<Workspace> {
    let mut manager = WorkspaceManager::new();
    for n in 0..count {
        manager.create_workspace(format!("qxj-{n:03}"), std::env::temp_dir());
    }
    manager.workspaces().into_iter().cloned().collect()
}

fn is_target(entry: &PaletteEntry) -> bool {
    matches!(
        entry.action,
        PaletteAction::FocusWorkspace(_) | PaletteAction::FocusPane(..)
    )
}

#[test]
fn keeps_every_match_for_any_number_of_open_workspaces() {
    let commands = build_palette_entries(&[]).len();
    let mut cases = 0;
    for count in [0, 1, 5, 6, 7, 12, 13, 40, 130] {
        let workspaces = open(count);
        let entries = build_palette_entries(&workspaces);
        assert_eq!(entries.len(), commands + 2 * count, "{count} workspaces");
        for blank in ["", " ", "   "] {
            let shown: Vec<_> = filter_palette(&entries, blank)
                .into_iter()
                .cloned()
                .collect();
            assert_eq!(shown, entries, "{count} workspaces, query {blank:?}");
            cases += 1;
        }
        // The name is in the workspace's title and in its pane's subtitle, in no command.
        for query in ["qxj-", "QXJ-", " qxj- "] {
            let shown = filter_palette(&entries, query);
            assert_eq!(shown.len(), 2 * count, "{count} workspaces, {query:?}");
            for entry in entries.iter().filter(|e| is_target(e)) {
                let hits = shown.iter().filter(|e| e.action == entry.action).count();
                assert_eq!(hits, 1, "{query:?} must list {:?} once", entry.action);
            }
            cases += 1;
        }
        assert!(filter_palette(&entries, "zzzzqqqqxxxx").is_empty());
    }
    assert_eq!(cases, 9 * 6);
}

#[test]
fn keeps_the_commands_before_every_workspace_and_pane() {
    for count in [0, 1, 13, 40] {
        let entries = build_palette_entries(&open(count));
        let first = entries.iter().position(is_target).unwrap_or(entries.len());
        assert_eq!(entries.len() - first, 2 * count, "{count} workspaces");
        assert!(entries[first..].iter().all(is_target), "{count} workspaces");
    }
}

#[test]
fn keeps_outside_text_on_one_line_behind_its_label() {
    let breaks = [
        "\n", "\r", "\r\n", "\t", "\0", "\u{b}", "\u{c}", "\u{1b}", "\u{7f}", "\u{85}", "\u{2028}",
        "\u{2029}",
    ];
    let texts = ["plain", "日本語", "שלום עולם", "e\u{301}"];
    let long = "w".repeat(20_000);
    let mut workspaces = open(1);
    let pane = *workspaces[0].panes.keys().next().expect("a pane");
    let label = format!("Focus Pane {pane}: ");
    let mut cases = 0;
    for text in texts.into_iter().chain([long.as_str()]) {
        for (title, want) in
            std::iter::once((text.to_string(), text.to_string())).chain(breaks.iter().map(|b| {
                let gap = " ".repeat(b.chars().count());
                (
                    format!("{b}{text}{b}{text}{b}"),
                    format!("{gap}{text}{gap}{text}{gap}"),
                )
            }))
        {
            workspaces[0].panes.get_mut(&pane).expect("the pane").title = title.clone();
            let entries = build_palette_entries(&workspaces);
            let row = entries
                .iter()
                .find(|e| matches!(e.action, PaletteAction::FocusPane(..)))
                .expect("a pane row");
            let short: String = title.chars().take(12).collect();
            assert_eq!(
                flatten_line(&row.title),
                format!("{label}{want}"),
                "pane title starting {short:?}"
            );
            cases += 1;
        }
    }
    assert_eq!(cases, 5 * 13);
}
