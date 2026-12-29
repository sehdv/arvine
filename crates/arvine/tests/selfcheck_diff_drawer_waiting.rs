//! Regressions: before git has answered for a folder, the diff drawer must not say that there is
//! no repository. The drawer module is private, so it is compiled here against a stub of its parent.
#![allow(dead_code)]

use arvine::{opener, theme};
use arvine_mux::git::GitSummary;
use arvine_mux::workspace::{Workspace, WorkspaceManager};
use std::path::PathBuf;

#[path = "."]
mod gui {
    pub mod tooltips {
        use gpui::{AnyView, App, AppContext, Empty, Window};

        pub fn tip(_: crate::theme::Theme, _: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
            |_, cx| cx.new(|_| Empty).into()
        }
    }

    pub mod wiring {
        use super::diff_view::ParsedDiffLine;
        use gpui::{AnyView, App, Window};
        use std::rc::Rc;

        pub fn changed_lines(_: &[ParsedDiffLine]) -> Rc<Vec<ParsedDiffLine>> {
            Rc::default()
        }

        pub fn peek_tip(
            t: crate::theme::Theme,
            path: String,
            _: Rc<Vec<ParsedDiffLine>>,
        ) -> impl Fn(&mut Window, &mut App) -> AnyView {
            super::tooltips::tip(t, path)
        }
    }

    pub struct ArvineView {
        pub theme: crate::theme::Theme,
        pub selected_diff_file: Option<String>,
        pub diff_tab: diff_view::DiffTab,
    }

    #[allow(dead_code)] // only the icons this view draws are used here
    #[path = "../src/gui/icons.rs"]
    mod icons;

    #[path = "../src/gui/diff_view.rs"]
    pub mod diff_view;
}

use gui::diff_view::{drawer_note, waiting_note};

fn workspace(git: Option<GitSummary>, unreadable: bool, worktree: Option<&str>) -> Workspace {
    let mut manager = WorkspaceManager::new();
    let (id, _) = manager.create_workspace("w", PathBuf::from("repo"));
    let ws = manager.workspace_mut(id).expect("the new workspace");
    ws.git = git;
    ws.git_unreadable = unreadable;
    ws.worktree_branch = worktree.map(str::to_string);
    ws.clone()
}

#[test]
fn only_an_unanswered_folder_is_being_read() {
    let on_main = GitSummary {
        branch: Some("main".to_string()),
        insertions: 0,
        deletions: 0,
        files: Vec::new(),
        unified_diff: String::new(),
    };
    let none = "No readable git repository";
    let clean = "Working tree clean";
    // git, unreadable, worktree branch, then the branch chip and title shown.
    let table = [
        (None, false, None, None, "Reading git"),
        (None, false, Some("feat/x"), Some("feat/x"), "Reading git"),
        (None, true, None, None, none),
        (None, true, Some("feat/x"), None, none),
        (Some(on_main.clone()), false, None, Some("main"), clean),
        (
            Some(on_main.clone()),
            false,
            Some("feat/x"),
            Some("main"),
            clean,
        ),
        (Some(on_main), true, None, Some("main"), clean),
    ];
    for (git, unreadable, worktree, branch, title) in table {
        let ws = workspace(git, unreadable, worktree);
        let note = waiting_note(Some(&ws)).unwrap_or_else(|| drawer_note(ws.git.as_ref()));
        let case = format!("{:?} {unreadable} {worktree:?}", ws.git);
        assert_eq!((note.0.as_deref(), note.1), (branch, title), "{case}");
        let waiting = note.2 == "Waiting for git's answer for this folder.";
        assert_eq!(waiting, title == "Reading git", "{case}: {}", note.2);
    }
}

#[test]
fn without_a_workspace_nothing_is_being_read() {
    assert_eq!(waiting_note(None), None);
}

#[test]
fn the_drawer_asks_whether_git_has_answered_first() {
    let path = format!("{}/src/gui/diff_view.rs", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(path).expect("source");
    assert!(src.contains("waiting_note(active_ws).unwrap_or_else(|| drawer_note(git))"));
}
