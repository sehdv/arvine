//! The title over a file's diff: type icon, path and counts.

use arvine_mux::file_tree::{FileStatus, TreeFile};
use gpui::{div, prelude::*, px, Div, Rgba};

use super::CODE_FONT;
use crate::gui::code_peek_diff::visible;
use crate::gui::{edits_rail, icons};
use crate::theme::{Space, Theme};

/// Type icon, path in the colour of its status, and counts if it has lines.
pub(super) fn title<T>(file: &TreeFile<T>, lines: bool, t: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(Space::sm())
        .child(icons::file_icon(t, &file.path))
        .children(title_texts(file, lines, t))
}

/// The path, both of them if renamed, then the counts.
fn title_texts<T>(file: &TreeFile<T>, lines: bool, t: Theme) -> Vec<Div> {
    let path = div()
        .min_w(px(0.))
        .truncate()
        .font_family(CODE_FONT)
        .text_color(edits_rail::name_look(&file.status, t).0)
        .child(title_path(file));
    let mut texts = vec![path];
    if lines {
        let count =
            |colour: Rgba, text: String| div().flex_shrink_0().text_color(colour).child(text);
        texts.push(count(t.file_added(), format!("+{}", file.added)));
        texts.push(count(t.file_deleted(), format!("-{}", file.removed)));
    }
    texts
}

/// The path as the title draws it; a rename names both sides.
fn title_path<T>(file: &TreeFile<T>) -> String {
    match &file.status {
        FileStatus::Renamed { from } => visible(&format!("{from} → {}", file.path)),
        _ => visible(&file.path),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{All, NAMES};
    use super::*;

    #[test]
    fn the_title_has_the_list_colours_of_its_status_never_struck_through() {
        let renamed = FileStatus::Renamed { from: "a".into() };
        for light in [false, true] {
            let mut t = Theme::from_frosted(false);
            t.light = light;
            for status in [
                FileStatus::Added,
                FileStatus::Modified,
                FileStatus::Deleted,
                renamed.clone(),
            ] {
                let file = TreeFile {
                    repo: "repo".into(),
                    worktree: "main".into(),
                    path: "b".into(),
                    status,
                    added: 3,
                    removed: 2,
                    item: (),
                };
                let name = edits_rail::name_look(&file.status, t).0;
                for (lines, colours) in [
                    (false, vec![name]),
                    (true, vec![name, t.file_added(), t.file_deleted()]),
                ] {
                    let texts = title_texts(&file, lines, t).into_iter();
                    let got: Vec<_> = texts
                        .map(|mut text| {
                            let style = &text.style().text;
                            (style.color, style.strikethrough)
                        })
                        .collect();
                    let want: Vec<_> = colours
                        .into_iter()
                        .map(|c| (Some(c.into()), None))
                        .collect();
                    assert_eq!(got, want, "{:?} light={light} lines={lines}", file.status);
                }
            }
        }
    }

    #[test]
    fn the_title_marks_names_that_hide_or_reorder_text() {
        let mut all = All::new(&[1]);
        all.load();
        let mut file = all.review.pending[0].clone();
        for (name, drawn) in NAMES {
            (file.path, file.status) = (name.into(), FileStatus::Added);
            assert_eq!(title_path(&file), drawn);
            file.status = FileStatus::Renamed { from: name.into() };
            assert_eq!(title_path(&file), format!("{drawn} → {drawn}"));
        }
    }
}
