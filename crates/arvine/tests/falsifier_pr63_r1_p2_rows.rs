//! Regressions: every Code Peek tree row of one depth has one indent and height, files line up
//! under the arrows of sibling folders, and only a selected file row is shaded.
//! The modules are private, so they are compiled here against a stub parent.
#![allow(warnings, clippy::all)]

use arvine::{edit_review, opener, theme, window_controls};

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

        pub struct Edits {
            pub review: crate::edit_review::EditReview,
        }

        pub struct Wiring {
            pub edits: Edits,
        }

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

    pub mod code_peek_view {
        use super::ArvineView;
        use gpui::{div, prelude::*, Context, Div, Stateful, Window};

        pub fn button(
            _: crate::theme::Theme,
            id: impl Into<gpui::ElementId>,
            label: impl IntoElement,
            _: impl Fn(&mut ArvineView, &mut Window, &mut Context<ArvineView>) + 'static,
            _: &mut Context<ArvineView>,
        ) -> Stateful<Div> {
            div().id(id).child(label)
        }
    }

    pub mod edits {
        use super::ArvineView;
        use crate::edit_review::{Act, Action, Tab};
        use gpui::{div, prelude::*, Context, Div, Stateful};

        pub mod menu {
            pub fn open_label(_: crate::window_controls::Os) -> &'static str {
                "Open file"
            }
        }

        pub fn action_button(
            _: crate::theme::Theme,
            id: impl Into<gpui::ElementId>,
            label: impl IntoElement,
            _: Action,
            _: &mut Context<ArvineView>,
        ) -> Stateful<Div> {
            div().id(id).child(label)
        }

        pub fn acts(tab: Tab) -> impl Iterator<Item = Act> {
            [Act::Reject, Act::Accept, Act::Reapply, Act::Revert]
                .into_iter()
                .filter(move |act| act.tab() == tab)
        }
    }

    pub struct ArvineView {
        pub theme: crate::theme::Theme,
        pub selected_diff_file: Option<String>,
        pub diff_tab: diff_view::DiffTab,
        pub wiring: wiring::Wiring,
    }

    impl ArvineView {
        pub fn on_edit_action(
            &mut self,
            _: crate::edit_review::Action,
            _: &mut gpui::Context<Self>,
        ) {
        }

        pub fn open_file(
            &mut self,
            _: &std::path::Path,
            _: &std::path::Path,
            _: &mut gpui::Context<Self>,
        ) {
        }

        pub fn open_file_menu(
            &mut self,
            _: &str,
            _: gpui::Point<gpui::Pixels>,
            _: &gpui::Window,
            _: &mut gpui::Context<Self>,
        ) {
        }
    }

    #[path = "../src/gui/icons.rs"]
    pub mod icons;

    #[path = "../src/gui/diff_view.rs"]
    pub mod diff_view;

    #[path = "../src/gui/code_peek_diff.rs"]
    pub mod code_peek_diff;

    #[path = "../src/gui/edits_rail.rs"]
    pub mod edits_rail;

    mod falsifier_rows {
        use super::edits_rail::{
            arrow, file_cells, file_cells_as, folder_row, icon_button, list_row, name_look,
            status_letter, ROW_H,
        };
        use super::icons::file_icon;
        use crate::theme::Theme;
        use arvine_mux::file_tree::{tree_rows, FileStatus, NodeKind, TreeFile};
        use gpui::{div, prelude::*, px, Overflow};
        use std::collections::{HashMap, HashSet};

        const DEEPEST: usize = 24;

        fn themes() -> [Theme; 2] {
            let dark = Theme::from_frosted(false);
            let mut light = dark;
            light.light = true;
            [dark, light]
        }

        fn statuses(n: usize) -> FileStatus {
            match n % 4 {
                0 => FileStatus::Added,
                1 => FileStatus::Modified,
                2 => FileStatus::Deleted,
                _ => FileStatus::Renamed {
                    from: "old\u{202e}.rs".into(),
                },
            }
        }

        /// Repositories with and without a worktree row, a file beside a folder at every level,
        /// so that no chain of folders is collapsed into one row.
        fn files() -> Vec<TreeFile<()>> {
            let roots = [("repo", "repo"), ("r\u{e9}po \u{2713}", "wt-\u{200b}x")];
            let mut files = Vec::new();
            for (repo, worktree) in roots {
                let mut folder = String::new();
                for level in 0..DEEPEST {
                    for name in ["a.rs", "Makefile", "b\u{2066}.ts", ".env"] {
                        let n = files.len();
                        files.push(TreeFile {
                            repo: repo.into(),
                            worktree: worktree.into(),
                            path: format!("{folder}{level}-{name}"),
                            status: statuses(n),
                            added: n % 3,
                            removed: n % 2,
                            item: (),
                        });
                    }
                    folder.push_str(&format!("d{level}/"));
                }
            }
            files
        }

        #[test]
        fn keeps_tree_rows_of_a_depth_lined_up_and_shaded_only_when_selected() {
            let files = files();
            let rows = tree_rows(&files, &HashSet::new());
            let mut slots: HashMap<usize, (bool, bool)> = HashMap::new();
            let mut checked = 0;
            for t in themes() {
                for row in &rows {
                    let left = px(8. + 8. * row.depth as f32);
                    let mut ways = Vec::new();
                    for selected in [false, true] {
                        for held in [false, true] {
                            ways.push((selected, held));
                        }
                    }
                    for (selected, held) in ways {
                        let file = match row.kind {
                            NodeKind::File(i) => Some(&files[i]),
                            _ => None,
                        };
                        let mut drawn = match file {
                            Some(file) if !held => {
                                let path = file.path.clone();
                                file_cells(row, file, &row.key, selected, path, t)
                            }
                            // The held review's way of drawing a file whose status is unknown.
                            Some(file) => {
                                let path = file.path.clone();
                                let look = (t.list_text(), false);
                                file_cells_as(row, file, &row.key, selected, path, look, t)
                            }
                            None => folder_row(row, t),
                        };
                        let style = drawn.style();
                        let name = &row.key;
                        assert_eq!(style.padding.left, Some(left.into()), "{name:?}");
                        assert_eq!(style.size.height, Some(px(ROW_H).into()), "{name:?}");
                        assert_eq!(style.size.height, Some(px(22.).into()), "{name:?}");
                        assert_eq!(style.gap.width, Some(px(6.).into()), "{name:?}");
                        assert_eq!(style.overflow.x, Some(Overflow::Hidden), "{name:?}");
                        assert_eq!(style.overflow.y, Some(Overflow::Hidden), "{name:?}");
                        assert_eq!(style.corner_radii.top_left, Some(px(3.).into()));
                        assert_eq!(style.text.color, Some(t.list_text().into()), "{name:?}");
                        let shade = (selected && file.is_some()).then(|| t.list_selected().into());
                        assert_eq!(style.background, shade, "{name:?} selected={selected}");
                        checked += 1;
                    }
                    let seen = slots.entry(row.depth).or_default();
                    match row.kind {
                        NodeKind::File(i) => {
                            let file = &files[i];
                            let mut icon = file_icon(t, &file.path);
                            assert_eq!(icon.style().size.width, Some(px(16.).into()));
                            assert_eq!(icon.style().flex_shrink, Some(0.));
                            let mut letter = status_letter(&file.status, t);
                            let style = letter.style();
                            assert_eq!(style.size.width, Some(px(14.).into()));
                            assert_eq!(style.flex_shrink, Some(0.));
                            assert_eq!(style.text.strikethrough, None);
                            let color = name_look(&file.status, t).0;
                            assert_eq!(style.text.color, Some(color.into()), "{}", row.key);
                            seen.0 = true;
                        }
                        _ => {
                            for open in [false, true] {
                                let mut glyph = arrow(open, t);
                                assert_eq!(glyph.style().size.width, Some(px(16.).into()));
                                assert_eq!(glyph.style().flex_shrink, Some(0.));
                            }
                            seen.1 = true;
                        }
                    }
                }
            }
            let siblings = slots.values().filter(|(file, folder)| *file && *folder);
            assert!(siblings.count() >= DEEPEST - 2, "{slots:?}");
            assert_eq!(checked, rows.len() * 8);
            assert!(rows.len() >= DEEPEST * 10, "{}", rows.len());
        }

        #[test]
        fn keeps_the_other_rows_and_the_row_buttons_inside_the_row_height() {
            for t in themes() {
                let mut row = list_row(t, "pr-1".into(), px(8.));
                let style = row.style();
                assert_eq!(style.size.height, Some(px(22.).into()));
                assert_eq!(style.padding.left, Some(px(8.).into()));
                assert_eq!(style.background, None);
                let mut button = icon_button(div().id("b"), t, "Accept");
                let style = button.style();
                assert!(
                    style.size.height == Some(px(21.).into()),
                    "{:?}",
                    style.size
                );
                assert_eq!(style.size.width, style.size.height);
                assert_eq!(style.flex_shrink, Some(0.));
            }
        }
    }
}
