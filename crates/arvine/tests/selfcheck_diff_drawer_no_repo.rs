//! Regressions: without git state the diff drawer must not say the working tree is clean.
//! The drawer module is private, so it is compiled here against a stub of its parent module.
#![allow(dead_code)]

use arvine::{opener, theme};
use arvine_mux::git::GitSummary;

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

use gui::diff_view::drawer_note;

#[test]
fn the_note_claims_only_what_git_said() {
    let on = |branch: Option<&str>| GitSummary {
        branch: branch.map(str::to_string),
        insertions: 0,
        deletions: 0,
        files: Vec::new(),
        unified_diff: String::new(),
    };
    let clean = "Working tree clean";
    let table = [
        // No repository, or no workspace: both reach the drawer as no git state.
        (
            None,
            None,
            "No readable git repository",
            "Git could not read a repository in this folder.",
        ),
        (
            Some(on(Some("main"))),
            Some("main"),
            clean,
            "No modified or staged changes on main.",
        ),
        (
            Some(on(Some("feat/local"))),
            Some("feat/local"),
            clean,
            "No modified or staged changes on feat/local.",
        ),
        (
            Some(on(None)),
            Some("detached HEAD"),
            clean,
            "No modified or staged changes on detached HEAD.",
        ),
    ];
    for (git, branch, title, text) in table {
        let want = (branch.map(str::to_string), title, text.to_string());
        assert_eq!(drawer_note(git.as_ref()), want, "{git:?}");
    }
}

#[test]
fn the_drawer_draws_the_note_and_hides_the_tabs_without_a_repository() {
    let path = format!("{}/src/gui/diff_view.rs", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(path).expect("source");
    for wired in [
        "drawer_note(git)",
        ".child(clean_title)",
        ".child(clean_text)",
        ".when_some(branch,",
        ".when(repo, |row| row.child(",
        ".when(tab == DiffTab::PullRequests,",
        ".when(tab == DiffTab::Changes,",
    ] {
        assert!(src.contains(wired), "diff_view.rs misses `{wired}`");
    }
    assert!(!src.contains(r#""local""#), "no branch is called local");
}
