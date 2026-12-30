//! Command search says "tab": the words changed, nothing else did, and names stay as given.
#![allow(clippy::all)]

use arvine::palette::{build_palette_entries, filter_palette, PaletteAction, PaletteEntry};
use arvine_mux::git::GitSummary;
use arvine_mux::workspace::{SplitAxis, Workspace, WorkspaceManager};

use PaletteAction as A;

type Row = (
    &'static str,
    &'static str,
    Option<&'static str>,
    PaletteAction,
);

#[rustfmt::skip]
fn commands() -> [Row; 15] {
    [
        ("New Tab", "Create a fresh tab in current directory", Some("Ctrl+Shift+N"), A::NewWorkspace),
        ("New Isolated Git Worktree", "Allocate sibling git worktree branch + tab", None, A::NewWorktree),
        ("Split Pane Right", "Split active pane horizontally", Some("Ctrl+Shift+D"), A::SplitRight),
        ("Split Pane Down", "Split active pane vertically", Some("Ctrl+Shift+E"), A::SplitDown),
        ("Toggle Barn", "Open in-memory shared scratchpad drawer", Some("Ctrl+Shift+B"), A::ToggleBarn),
        ("Toggle Git Diff Drawer", "Inspect live staged & unstaged diff against HEAD", Some("Ctrl+Shift+G"), A::ToggleDiff),
        ("Open Code Peek", "Read files whole, comment on lines, approve or deny commits", Some("Ctrl+Shift+R"), A::CodePeek),
        ("Toggle Frosted Glass / Solid Mode", "Switch between translucent Acrylic/Mica glass and solid black", Some("Ctrl+Shift+T"), A::ToggleGlass),
        ("Toggle Broadcast Sync Input", "Type simultaneously into every pane in the active tab", Some("Ctrl+Shift+S"), A::ToggleSync),
        ("Toggle Pane Zoom", "Expand active pane to 100% canvas without losing splits", Some("Ctrl+Space M"), A::ToggleZoom),
        ("Toggle Zen Focus Mode", "Hide drawers for full-bleed glass", Some("Ctrl+Shift+Z"), A::ToggleZen),
        ("Jump to Next Unread Pane", "Focus next pane with unread notification", Some("Ctrl+Space I"), A::NextUnread),
        ("Copy Active Terminal Buffer", "Copy visible terminal text to clipboard", Some("Ctrl+Shift+C"), A::CopyBuffer),
        ("Jump Terminal to Bottom", "Exit scrollback history and return to live output", None, A::ScrollBottom),
        ("Close Active Pane", "Close active pane (or tab if last pane)", Some("Ctrl+Shift+W"), A::ClosePane),
    ]
}

fn row(e: &PaletteEntry) -> (&str, &str, Option<&'static str>, PaletteAction) {
    (&e.title, &e.subtitle, e.shortcut, e.action.clone())
}

fn open(names: &[&str], panes: usize) -> Vec<Workspace> {
    let mut manager = WorkspaceManager::new();
    // A closed first tab leaves a gap, so an id is not its position.
    let (gone, _) = manager.create_workspace("gone", std::env::temp_dir());
    for name in names {
        let (id, first) = manager.create_workspace(*name, std::env::temp_dir());
        for _ in 1..panes {
            manager
                .split_pane(id, first, SplitAxis::Horizontal)
                .expect("split");
        }
    }
    manager.close_workspace(gone).expect("close");
    manager.workspaces().into_iter().cloned().collect()
}

fn git(branch: Option<&str>) -> GitSummary {
    GitSummary {
        branch: branch.map(String::from),
        insertions: 0,
        deletions: 0,
        files: Vec::new(),
        unified_diff: String::new(),
    }
}

#[test]
fn the_commands_are_the_same_whatever_is_open() {
    for count in [0, 1, 3, 40] {
        let names = vec!["qx"; count];
        let entries = build_palette_entries(&open(&names, 1));
        assert_eq!(entries.len(), 15 + 2 * count, "{count} tabs");
        let got: Vec<_> = entries.iter().take(15).map(row).collect();
        assert_eq!(got, commands(), "{count} tabs");
    }
}

#[test]
fn every_tab_and_pane_row_says_tab_and_keeps_the_names_as_given() {
    // (git summary, worktree branch, branch shown)
    let branches: [(Option<GitSummary>, Option<&str>, &str); 6] = [
        (None, None, "local"),
        (None, Some("wt/a"), "wt/a"),
        (Some(git(Some("main"))), None, "main"),
        (Some(git(Some("main"))), Some("wt/a"), "main"),
        (Some(git(None)), Some("wt/a"), "wt/a"),
        (Some(git(None)), None, "local"),
    ];
    // What the user typed is shown unchanged, also when it says workspace.
    let names = [
        "api",
        "workspace",
        "My Workspace ws",
        "WORKSPACE-7",
        "日本語",
        "a (b) · {c}",
    ];
    let mut cases = 0;
    for (summary, worktree, shown) in &branches {
        for panes in [1, 2, 4] {
            let mut tabs = open(&names, panes);
            for tab in &mut tabs {
                tab.git = summary.clone();
                tab.worktree_branch = worktree.map(String::from);
            }
            let entries = build_palette_entries(&tabs);
            let mut rest = entries.iter().skip(15).map(row);
            for (tab, name) in tabs.iter().zip(names) {
                let id = tab.id;
                let title = format!("Switch Tab: {name}");
                let sub = format!("tab {id} · {shown} · {panes} pane(s)");
                let want = (title.as_str(), sub.as_str(), None, A::FocusWorkspace(id));
                assert_eq!(rest.next(), Some(want), "{name}, {panes} panes, {shown}");
                for pane in tab.panes.values() {
                    let title = format!("Focus Pane {}: {}", pane.id, pane.title);
                    let sub = format!("tab {id} ({name})");
                    let want = (
                        title.as_str(),
                        sub.as_str(),
                        None,
                        A::FocusPane(id, pane.id),
                    );
                    assert_eq!(rest.next(), Some(want), "{name}, {panes} panes, {shown}");
                    cases += 1;
                }
            }
            assert_eq!(rest.next(), None);
        }
    }
    assert_eq!(cases, 6 * 6 * (1 + 2 + 4));
}

#[test]
fn the_new_words_are_searchable_and_the_old_one_finds_only_names() {
    let entries = build_palette_entries(&open(&["qx"], 2));
    let tab = entries[15].action.clone();
    for (query, first) in [
        ("new tab", A::NewWorkspace),
        ("NEW TAB", A::NewWorkspace),
        ("switch tab", tab.clone()),
        ("barn", A::ToggleBarn),
        ("toggle barn", A::ToggleBarn),
        ("close active", A::ClosePane),
        ("hide drawers", A::ToggleZen),
    ] {
        let found = filter_palette(&entries, query);
        assert_eq!(found.first().map(|e| &e.action), Some(&first), "{query}");
    }
    let found = filter_palette(&entries, "tab");
    for action in [
        A::NewWorkspace,
        A::NewWorktree,
        A::ToggleSync,
        A::ClosePane,
        tab,
    ] {
        assert!(found.iter().any(|e| e.action == action), "{action:?}");
    }
    for query in ["workspace", "Workspace", " WORKSPACE "] {
        assert!(filter_palette(&entries, query).is_empty(), "{query}");
    }
    // A name that says workspace is still found by it: the tab row and its pane row.
    let named = build_palette_entries(&open(&["my workspace"], 1));
    let found = filter_palette(&named, "workspace");
    assert_eq!(found.len(), 2);
    assert!(found
        .iter()
        .all(|e| { matches!(e.action, A::FocusWorkspace(_) | A::FocusPane(..)) }));
}
