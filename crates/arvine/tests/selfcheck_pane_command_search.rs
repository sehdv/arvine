//! The command search finds panes: its commands, then one entry per pane.

use std::path::PathBuf;

use arvine::palette::{build_palette_entries, filter_palette, PaletteAction, PaletteEntry};
use arvine_mux::git::GitSummary;
use arvine_mux::workspace::{PaneId, SplitAxis, Workspace, WorkspaceManager};

fn open(mgr: &WorkspaceManager) -> Vec<Workspace> {
    mgr.workspaces().into_iter().cloned().collect()
}

fn folder(name: &str) -> PathBuf {
    PathBuf::from("top").join(name)
}

fn panes(entries: &[PaletteEntry]) -> Vec<(PaneId, &PaletteEntry)> {
    entries
        .iter()
        .filter_map(|e| match e.action {
            PaletteAction::FocusPane(_, pane) => Some((pane, e)),
            _ => None,
        })
        .collect()
}

#[test]
fn no_entry_says_workspace_for_any_number_of_panes() {
    let mut mgr = WorkspaceManager::new();
    for count in 0..6 {
        let entries = build_palette_entries(&open(&mgr));
        assert_eq!(panes(&entries).len(), count);
        for e in &entries {
            let text = format!("{} {}", e.title, e.subtitle).to_lowercase();
            assert!(!text.contains("workspace"), "{text}");
        }
        mgr.create_workspace("api", folder("repo"));
    }
}

/// Git's answer beats the branch the holder was made with, and only for its own folder.
#[test]
fn the_branch_is_the_one_git_reports_for_the_panes_folder() {
    let mut mgr = WorkspaceManager::new();
    let (_, pane) = mgr.create_workspace("repo", folder("repo"));
    let table = [
        (Some("main"), folder("repo"), "repo · main"),
        (None, folder("repo"), "repo"),
        (Some("main"), folder("other"), "other · repo"),
    ];
    for (branch, cwd, want) in table {
        let mut spaces = open(&mgr);
        spaces[0].worktree_branch = Some("made-with".into());
        spaces[0].git = Some(GitSummary {
            branch: branch.map(str::to_string),
            insertions: 0,
            deletions: 0,
            files: Vec::new(),
            unified_diff: String::new(),
        });
        spaces[0].panes.get_mut(&pane).expect("pane").cwd = cwd;
        let entries = build_palette_entries(&spaces);
        assert_eq!(panes(&entries)[0].1.subtitle, want, "{branch:?}");
    }
}

/// A pane moved out from the command line without a name gets "workspace" as its holder's name.
#[test]
fn the_stand_in_holder_name_is_not_shown() {
    let mut mgr = WorkspaceManager::new();
    mgr.create_workspace("repo", folder("repo"));
    let mut spaces = open(&mgr);
    spaces[0].name = "workspace".into();
    assert_eq!(panes(&build_palette_entries(&spaces))[0].1.subtitle, "repo");
}

#[test]
fn new_pane_is_the_first_command() {
    let first = build_palette_entries(&[]).swap_remove(0);
    assert_eq!(first.action, PaletteAction::NewPane);
    assert_eq!(first.title, "New Pane");
    assert_eq!(first.subtitle, "Open a pane in the focused pane's folder");
    assert_eq!(first.shortcut, Some("Ctrl+Shift+N"));
}

#[test]
fn panes_follow_the_commands_by_holder_then_pane_id() {
    let commands = build_palette_entries(&[]).len();
    let mut mgr = WorkspaceManager::new();
    let (one, a) = mgr.create_workspace("one", folder("one"));
    let (_, b) = mgr.create_workspace("two", folder("two"));
    let c = mgr.split_pane(one, a, SplitAxis::Vertical).expect("split");
    // Placed before `c` in the split tree, though made after it.
    let d = mgr.split_pane(one, a, SplitAxis::Vertical).expect("split");
    let entries = build_palette_entries(&open(&mgr));
    let listed = panes(&entries[commands..]);
    assert_eq!(listed.len(), entries.len() - commands);
    let ids: Vec<_> = listed.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [a, c, d, b]);
}

#[test]
fn a_pane_entry_names_the_folder_branch_and_other_name() {
    let root = PathBuf::from("/");
    // (holder name, its folder, branch, pane folder, subtitle)
    let table = [
        ("repo", folder("repo"), None, folder("repo"), "repo"),
        (
            "repo",
            folder("repo"),
            Some("feat/x"),
            folder("repo"),
            "repo · feat/x",
        ),
        (
            "billing",
            folder("repo"),
            Some("main"),
            folder("repo"),
            "repo · main · billing",
        ),
        (
            "billing",
            folder("repo"),
            None,
            folder("repo"),
            "repo · billing",
        ),
        (
            "repo",
            folder("repo"),
            Some("main"),
            folder("other"),
            "other · repo",
        ),
        ("проект", folder("проект"), None, folder("проект"), "проект"),
        ("/", root.clone(), None, root, "/"),
    ];
    for (name, dir, branch, cwd, want) in table {
        let mut mgr = WorkspaceManager::new();
        let (_, pane) = mgr.create_workspace(name, dir);
        let mut spaces = open(&mgr);
        spaces[0].worktree_branch = branch.map(str::to_string);
        spaces[0].panes.get_mut(&pane).expect("pane").cwd = cwd;
        let entries = build_palette_entries(&spaces);
        assert_eq!(panes(&entries)[0].1.subtitle, want, "{name} {branch:?}");
    }
}

#[test]
fn a_pane_is_found_by_its_own_name_and_a_renamed_holder_by_its_new_name() {
    let mut mgr = WorkspaceManager::new();
    let (ws, a) = mgr.create_workspace("repo", folder("repo"));
    let b = mgr.split_pane(ws, a, SplitAxis::Horizontal).expect("split");
    mgr.rename_workspace(ws, "qxj-billing").expect("rename");
    let mut spaces = open(&mgr);
    spaces[0].panes.get_mut(&b).expect("pane").name = Some("zvk-server".into());
    let entries = build_palette_entries(&spaces);

    let named = filter_palette(&entries, "zvk-server");
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].action, PaletteAction::FocusPane(ws, b));
    assert_eq!(named[0].title, format!("Focus Pane {b}: zvk-server"));

    assert_eq!(filter_palette(&entries, "qxj-billing").len(), 2);
}
