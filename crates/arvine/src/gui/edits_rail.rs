//! The Edits rail: tabs, the tree of changed files or the archives, and what acts on all of them.
//! Paths are untrusted and only ever drawn as text.

use std::cell::RefCell;
use std::ops::Range;
use std::time::{Duration, SystemTime};

use arvine_mux::file_tree::{FileStatus, NodeKind, TreeFile, TreeRow};
use gpui::{
    div, prelude::*, px, transparent_black, turns, uniform_list, AnyElement, Context, Div,
    FontWeight, MouseButton, MouseDownEvent, Pixels, Rgba, ScrollStrategy, SharedString, Stateful,
    Svg, Transformation, UniformListScrollHandle,
};

use super::code_peek_diff::visible;
use super::edits::{action_button, acts};
use super::tooltips::tip;
use super::{icons, ArvineView};
use crate::edit_review::{Act, Action, EditReview, File, Tab};
use crate::opener::shell_path;
use crate::theme::{Radius, Space, Theme};

pub(super) const ROW_H: f32 = 22.;
/// Name of the group on an element that holds tree rows; their indent lines show while the
/// pointer is over it.
pub(super) const TREE_GROUP: &str = "edit-tree";
/// Width of a tree row's first slot: a folder's arrow or a file's icon.
const SLOT: f32 = 16.;
/// Name of the group on an [`icon_button`], so that its glyph can follow the pointer over it.
const BUTTON_GROUP: &str = "row-button";

/// What the list last showed: tab, open archive, selected file.
type Shown = (Tab, Option<String>, Option<String>);

/// Scroll position of each tab's list and, last, of the open archive.
#[derive(Default)]
pub(super) struct Scroll {
    lists: [UniformListScrollHandle; 5],
    shown: RefCell<Shown>,
}

impl Scroll {
    /// The handle of the list to draw, moved so that a newly selected file is in view.
    fn list(&self, state: &EditReview, rows: &[TreeRow]) -> &UniformListScrollHandle {
        let archive = state.archive.as_ref().map(|a| a.id.clone());
        let [pending, accepted, rejected, history, opened] = &self.lists;
        let list = match state.tab {
            Tab::Pending => pending,
            Tab::Accepted => accepted,
            Tab::Rejected => rejected,
            Tab::History if archive.is_some() => opened,
            Tab::History => history,
        };
        let now = (state.tab, archive, state.selected.clone());
        let last = self.shown.replace(now.clone());
        if now.1.is_some() && now.1 != last.1 {
            list.scroll_to_item(0, ScrollStrategy::Top);
        } else if let Some(id) = newly_selected(&last, &now) {
            let files = state.files();
            let at = rows.iter().position(|row| {
                matches!(row.kind, NodeKind::File(i) if files.get(i).is_some_and(|f| f.item.id == id))
            });
            if let Some(at) = at {
                list.scroll_to_item(at, ScrollStrategy::Nearest);
            }
        }
        list
    }
}

/// The selected file if it changed within one list: another list keeps its own position.
fn newly_selected<'a>(last: &Shown, now: &'a Shown) -> Option<&'a str> {
    let same_list = last.0 == now.0 && last.1 == now.1;
    now.2.as_deref().filter(|_| same_list && last.2 != now.2)
}

fn act_icon(act: Act) -> &'static str {
    match act {
        Act::Accept => icons::LIST_CHECK,
        Act::Reject => icons::LIST_CLOSE,
        Act::Reapply => icons::LIST_REDO,
        Act::Revert => icons::LIST_UNDO,
    }
}

/// The glyph of an [`icon_button`] in a row.
pub(super) fn button_glyph(path: &'static str, t: Theme) -> Svg {
    icons::icon(path, 16., t.list_icon())
        .group_hover(BUTTON_GROUP, move |s| s.text_color(t.list_text()))
}

/// Colour of a file's name, and whether it is struck through.
pub(super) fn name_look(status: &FileStatus, t: Theme) -> (Rgba, bool) {
    match status {
        FileStatus::Added => (t.file_added(), false),
        FileStatus::Modified => (t.file_modified(), false),
        FileStatus::Renamed { .. } => (t.file_renamed(), false),
        FileStatus::Deleted => (t.file_deleted(), true),
    }
}

fn letter(status: &FileStatus) -> &'static str {
    match status {
        FileStatus::Added => "A",
        FileStatus::Modified => "M",
        FileStatus::Deleted => "D",
        FileStatus::Renamed { .. } => "R",
    }
}

/// What the open button of a file's row sends, its tooltip, and whether it shows as active:
/// pressed on the file that is on screen whole, it goes back to the changes.
fn open_button(state: &EditReview, id: &str) -> (Action, &'static str, bool) {
    let on = state.shows_whole(id);
    (Action::OpenWhole(id.into()), open_tooltip(on), on)
}

pub(super) fn open_tooltip(on: bool) -> &'static str {
    if on {
        "Back to changes only"
    } else {
        "Show the whole file"
    }
}

pub(super) fn open_glyph(on: bool, t: Theme) -> Svg {
    button_glyph(icons::LIST_OPEN, t).when(on, |glyph| glyph.text_color(t.list_text()))
}

/// Names a file's status at the end of its row.
pub(super) fn status_letter(status: &FileStatus, t: Theme) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .justify_center()
        .w(px(14.))
        .text_size(px(12.))
        .text_color(name_look(status, t).0)
        .child(letter(status))
}

fn file_label(name: &str, status: &FileStatus) -> String {
    match status {
        FileStatus::Renamed { from } => {
            let old = from.rsplit(['/', '\\']).next().unwrap_or(from);
            visible(&format!("{old} → {name}"))
        }
        _ => visible(name),
    }
}

fn ago(ms: u64) -> String {
    let then = SystemTime::UNIX_EPOCH + Duration::from_millis(ms);
    let minutes = then.elapsed().unwrap_or_default().as_secs() / 60;
    match minutes {
        0 => "Just now".into(),
        1..=59 => format!("{minutes} min ago"),
        60..=1439 => format!("{} h ago", minutes / 60),
        _ => format!("{} d ago", minutes / 1440),
    }
}

/// A row of either list; all have the same height.
pub(super) fn list_row(t: Theme, id: String, indent: Pixels) -> Stateful<Div> {
    shaded_row(t, id, indent, t.list_hover())
}

/// [`list_row`] with another shade under the pointer.
fn shaded_row(t: Theme, id: String, indent: Pixels, hover: Rgba) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .w_full()
        .h(px(ROW_H))
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(indent)
        .pr(Space::xs())
        .rounded(px(3.))
        .overflow_hidden()
        .cursor_pointer()
        .text_color(t.list_text())
        .hover(move |s| s.bg(hover))
}

pub(super) fn small(t: Theme, text: impl IntoElement) -> Div {
    div()
        .flex_shrink_0()
        .text_size(px(10.))
        .text_color(t.text_muted())
        .child(text)
}

/// Makes a button an icon button.
pub(super) fn icon_button(el: Stateful<Div>, t: Theme, tooltip: &str) -> Stateful<Div> {
    el.size(px(21.))
        .px(px(0.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .group(BUTTON_GROUP)
        .tooltip(tip(t, tooltip.into()))
}

fn pill(
    t: Theme,
    id: &'static str,
    label: impl Into<SharedString>,
    action: Action,
    primary: bool,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    on_press(pill_look(t, id, label, primary), action, cx)
}

/// A pill button that does nothing yet.
pub(super) fn pill_look(
    t: Theme,
    id: &'static str,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    // Dark text reads on the accent in both themes.
    let on_accent = if t.light {
        t.text_primary()
    } else {
        t.bg_dropdown()
    };
    let (bg, border, text) = if primary {
        (t.icon(), t.icon(), on_accent)
    } else {
        (t.bg_card(), t.border(), t.text_primary())
    };
    div()
        .id(id)
        .px(Space::md())
        .py(Space::xs())
        .rounded(Radius::pill())
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(text)
        .cursor_pointer()
        .hover(move |s| {
            if primary {
                s.opacity(0.9)
            } else {
                s.bg(t.bg_card_active())
            }
        })
        .child(label.into())
}

fn on_press(row: Stateful<Div>, action: Action, cx: &mut Context<ArvineView>) -> Stateful<Div> {
    row.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |view, _, _, cx| view.on_edit_action(action.clone(), cx)),
    )
}

/// The arrow of a folder or pull request row, pointing down when `open`.
pub(super) fn arrow(open: bool, t: Theme) -> Svg {
    icons::icon(icons::LIST_ARROW, SLOT, t.list_icon()).when(open, |glyph| {
        glyph.with_transformation(Transformation::rotate(turns(0.25)))
    })
}

/// The text of a folder row's name.
fn folder_label(row: &TreeRow) -> String {
    visible(&row.name)
}

/// A folder's name, in the colour of the changes below it and never struck through.
fn folder_name(row: &TreeRow, t: Theme) -> Div {
    div()
        .min_w(px(0.))
        .truncate()
        .text_size(px(13.))
        .text_color(name_look(&row.status, t).0)
        .when(row.kind == NodeKind::Repo, |el| {
            el.font_weight(FontWeight::SEMIBOLD)
        })
        .child(folder_label(row))
}

pub(super) fn folder_row(row: &TreeRow, t: Theme) -> Stateful<Div> {
    list_row(t, format!("edit-folder-{}", row.key), indent(row.depth))
        .children(guides(row.depth, t))
        .child(arrow(row.open, t))
        .child(folder_name(row, t))
        .when(row.kind == NodeKind::Worktree, |el| {
            el.child(small(t, "worktree"))
        })
}

fn indent(depth: usize) -> Pixels {
    Space::sm() + px(8.) * depth as f32
}

/// A line for each level above a row, at the middle of that level's first slot.
fn guides(depth: usize, t: Theme) -> impl Iterator<Item = Div> {
    (0..depth).map(move |level| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(indent(level) + px(SLOT / 2.))
            .w(px(1.))
            .bg(t.list_guide())
            .invisible()
            .group_hover(TREE_GROUP, |s| s.visible())
    })
}

/// A file's row up to its counts; `path` is for the tooltip.
pub(super) fn file_cells<T>(
    row: &TreeRow,
    file: &TreeFile<T>,
    id: &str,
    selected: bool,
    path: String,
    t: Theme,
) -> Stateful<Div> {
    file_cells_as(row, file, id, selected, path, name_look(&file.status, t), t)
}

/// [`file_cells`] with another look of the name than its status gives.
pub(super) fn file_cells_as<T>(
    row: &TreeRow,
    file: &TreeFile<T>,
    id: &str,
    selected: bool,
    path: String,
    (color, struck): (Rgba, bool),
    t: Theme,
) -> Stateful<Div> {
    name_cells(row, file, id, selected, path, (color, struck), t).children(counts(
        file.added,
        file.removed,
        t,
    ))
}

/// A file's row up to its name, for what goes before the counts.
fn name_cells<T>(
    row: &TreeRow,
    file: &TreeFile<T>,
    id: &str,
    selected: bool,
    path: String,
    (color, struck): (Rgba, bool),
    t: Theme,
) -> Stateful<Div> {
    let name = div()
        .id(SharedString::from(format!("edit-name-{id}")))
        .flex_1()
        .min_w(px(0.))
        .truncate()
        .text_size(px(13.))
        .text_color(color)
        .when(struck, |el| el.line_through())
        .tooltip(tip(t, visible(&path)))
        .child(file_label(&row.name, &file.status));
    // A selected row keeps its shade under the pointer.
    let shade = if selected {
        t.list_selected()
    } else {
        t.list_hover()
    };
    shaded_row(t, format!("edit-file-{id}"), indent(row.depth), shade)
        .when(selected, |el| el.bg(shade))
        .children(guides(row.depth, t))
        .child(icons::file_icon(t, &file.path))
        .child(name)
}

/// The tooltip of a file row's comment count: only pending files with comments show one.
fn comment_tip(tab: Tab, count: usize) -> Option<String> {
    let s = if count == 1 { "" } else { "s" };
    (tab == Tab::Pending && count > 0)
        .then(|| format!("{count} comment{s}, sent when you accept or reject"))
}

pub(super) fn comment_badge(t: Theme, id: &str, count: usize, text: String) -> Stateful<Div> {
    small(t, count.to_string())
        .id(SharedString::from(format!("edit-comments-{id}")))
        .px(px(4.))
        .border_1()
        .border_color(t.border())
        .rounded(px(3.))
        .tooltip(tip(t, text))
}

/// The lines added and removed, where there are any.
fn counts(added: usize, removed: usize, t: Theme) -> impl Iterator<Item = Div> {
    [
        (added, '+', t.file_added()),
        (removed, '-', t.file_deleted()),
    ]
    .into_iter()
    .filter(|&(n, ..)| n > 0)
    .map(|(n, sign, color)| {
        let text = div().flex_shrink_0().text_color(color);
        text.child(format!("{sign}{n}"))
    })
}

fn file_row(
    row: &TreeRow,
    file: &File,
    state: &EditReview,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    let id = &file.item.id;
    let path = shell_path(&file.item.path).display().to_string();
    let selected = state.selected.as_ref() == Some(id);
    let look = name_look(&file.status, t);
    let count = state.comment_count(id);
    let comments = comment_tip(state.tab, count).map(|text| comment_badge(t, id, count, text));
    let el = name_cells(row, file, id, selected, path, look, t)
        .children(comments)
        .children(counts(file.added, file.removed, t));
    let mut acts: Vec<Act> = acts(state.tab).collect();
    acts.reverse(); // Accept first
    let el = if acts.is_empty() {
        let was = format!("{:?}", file.item.state).to_lowercase();
        el.child(small(t, was))
    } else {
        let buttons = acts.into_iter().map(|act| {
            let button = SharedString::from(format!("edit-{act:?}-{id}"));
            let glyph = button_glyph(act_icon(act), t);
            let button = action_button(t, button, glyph, Action::Act(act, id.clone()), cx);
            icon_button(button, t, act.label())
        });
        let buttons: Vec<_> = buttons.collect();
        let (action, tooltip, on) = open_button(state, id);
        let button = SharedString::from(format!("edit-open-{id}"));
        let open = action_button(t, button, open_glyph(on, t), action, cx)
            .when(on, |el| el.bg(t.list_selected()));
        el.child(
            div()
                .flex()
                .flex_shrink_0()
                .children(buttons)
                .child(icon_button(open, t, tooltip)),
        )
    };
    let el = el.child(status_letter(&file.status, t));
    let menu = id.clone();
    on_press(el, Action::Select(id.clone()), cx).on_mouse_down(
        MouseButton::Right,
        cx.listener(move |view, ev: &MouseDownEvent, window, cx| {
            view.open_file_menu(&menu, ev.position, window, cx);
        }),
    )
}

fn archive_rows(
    state: &EditReview,
    range: Range<usize>,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> Vec<Stateful<Div>> {
    let archives = state.archives.iter().skip(range.start).take(range.len());
    let row = |archive: &arvine_mux::edits::Archive| {
        let id = &archive.id;
        let when = div().flex_1().min_w(px(0.)).truncate();
        let delete = action_button(
            t,
            SharedString::from(format!("edit-archive-del-{id}")),
            button_glyph(icons::LIST_CLOSE, t),
            Action::DeleteArchive(id.clone()),
            cx,
        );
        let el = list_row(t, format!("edit-archive-{id}"), Space::md())
            .child(icons::icon(icons::FILE_TEXT, 14., t.list_icon()))
            .child(when.child(ago(archive.cleared_ms)))
            .child(small(t, format!("{} file(s)", archive.entries)))
            .child(icon_button(delete, t, "Delete this archive"));
        on_press(el, Action::OpenArchive(id.clone()), cx)
    };
    archives.map(row).collect()
}

/// Line above an open archive's files.
fn archive_head(state: &EditReview, t: Theme, cx: &mut Context<ArvineView>) -> Option<Div> {
    let open = state.archive.as_ref()?;
    let archive = state.archives.iter().find(|a| a.id == open.id);
    let icon = icons::icon(icons::ARROW_LEFT, 13., t.icon());
    let back = action_button(t, "edit-back", icon, Action::CloseArchive, cx);
    Some(
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(Space::sm())
            .px(Space::sm())
            .pt(Space::sm())
            .child(icon_button(back, t, "Back"))
            .child(div().flex_1().children(archive.map(|a| ago(a.cleared_ms))))
            .child(small(t, "view only")),
    )
}

fn empty_text(state: &EditReview) -> Option<&'static str> {
    let none = state.files().is_empty();
    match state.tab {
        Tab::History if state.archive.as_ref().is_some_and(|a| a.files.is_none()) => {
            Some("Loading...")
        }
        // The status line above the diff says why there may be more than is listed.
        _ if !state.status().is_empty() => None,
        Tab::Pending if none => Some(
            "Nothing to review. Files an agent edits appear here. This needs the arvine-feed \
             plugin in Claude Code; the README says how to install it. Changes made by shell \
             commands are not captured.",
        ),
        Tab::Accepted if none => Some("Files you accept appear here."),
        Tab::Rejected if none => Some("Files you reject appear here, so you can re-apply them."),
        Tab::History if state.archive.is_none() && state.archives.is_empty() => {
            Some(if state.keep_history {
                "No archives yet. Clearing a session saves one here."
            } else {
                "History is off. Turn it on in View Settings."
            })
        }
        _ => None,
    }
}

fn tabs(state: &EditReview, t: Theme, cx: &mut Context<ArvineView>) -> Div {
    let tabs = [
        ("Pending", Tab::Pending, state.pending.len()),
        ("Accepted", Tab::Accepted, state.accepted.len()),
        ("Rejected", Tab::Rejected, state.rejected.len()),
        ("History", Tab::History, state.archives.len()),
    ];
    let tabs = tabs.map(|(name, tab, count)| {
        let (text, line) = if state.tab == tab {
            (t.text_primary(), t.icon().into())
        } else {
            (t.text_muted(), transparent_black())
        };
        let label = div()
            .flex()
            .items_center()
            .gap(Space::xs())
            .child(name)
            .child(small(t, count.to_string()));
        action_button(t, name, label, Action::Tab(tab), cx)
            .px(px(6.))
            .py(px(6.))
            .rounded(px(0.))
            .whitespace_nowrap()
            .border_b_2()
            .border_color(line)
            .text_color(text)
    });
    div()
        .flex()
        .flex_shrink_0()
        .gap(px(2.))
        .px(Space::sm())
        .border_b_1()
        .border_color(t.border())
        .children(tabs)
}

fn footer(state: &EditReview, t: Theme, cx: &mut Context<ArvineView>) -> Option<Div> {
    let mut pills = Vec::new();
    if state.tab == Tab::History {
        if !state.archives.is_empty() {
            let delete = Action::DeleteAllArchives;
            pills.push(pill(t, "edit-del-all", "Delete all", delete, false, cx));
        }
    } else {
        if !state.pending.is_empty() {
            let label = if state.review_all {
                "Close review all".to_string()
            } else {
                format!("Review all ({})", state.pending.len())
            };
            let toggle = Action::ToggleReviewAll;
            pills.push(pill(t, "edit-all", label, toggle, !state.review_all, cx));
        }
        if state.pending.len() + state.accepted.len() + state.rejected.len() > 0 {
            let clear = Action::ClearSession;
            pills.push(pill(t, "edit-clear", "Clear session", clear, false, cx));
        }
    }
    let line = div()
        .flex()
        .flex_shrink_0()
        .gap(Space::sm())
        .px(Space::md())
        .py(Space::sm())
        .border_t_1()
        .border_color(t.border());
    (!pills.is_empty()).then(|| line.children(pills))
}

pub(super) fn render(
    state: &EditReview,
    scroll: &Scroll,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> AnyElement {
    let rows = state.rows();
    let count = rows.len();
    let handle = scroll.list(state, &rows);
    let list = if state.tab == Tab::History && state.archive.is_none() {
        let draw = cx.processor(move |view: &mut ArvineView, range, _, cx| {
            archive_rows(&view.wiring.edits.review, range, t, cx)
        });
        uniform_list("edit-archives", state.archives.len(), draw)
    } else {
        let draw = move |view: &mut ArvineView, range: Range<usize>, cx: &mut Context<_>| {
            let state = &view.wiring.edits.review;
            let files = state.files();
            let rows = rows.iter().skip(range.start).take(range.len());
            let row = |row: &TreeRow| match row.kind {
                NodeKind::File(i) => match files.get(i) {
                    Some(file) => file_row(row, file, state, t, cx),
                    None => list_row(t, row.key.clone(), px(0.)),
                },
                _ => on_press(
                    folder_row(row, t),
                    Action::ToggleFolder(row.key.clone()),
                    cx,
                ),
            };
            rows.map(row).collect::<Vec<_>>()
        };
        let draw = cx.processor(move |view, range, _, cx| draw(view, range, cx));
        uniform_list("edit-files", count, draw)
    };
    let note = |text| {
        div()
            .px(Space::md())
            .pt(Space::sm())
            .text_color(t.text_muted())
            .child(text)
    };
    div()
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .child(tabs(state, t, cx))
        .children(archive_head(state, t, cx))
        .children(empty_text(state).map(note))
        .child(
            div()
                .group(TREE_GROUP)
                .flex_1()
                .min_h(px(0.))
                .px(px(6.))
                .py(Space::sm())
                .child(list.size_full().track_scroll(handle)),
        )
        .children(footer(state, t, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{JustifyContent, Visibility};

    /// The dark and the light theme.
    fn themes() -> [Theme; 2] {
        let dark = Theme::from_frosted(false);
        let mut light = dark;
        light.light = true;
        [dark, light]
    }

    #[test]
    fn status_sets_the_name_colour_and_strike() {
        for t in themes() {
            let renamed = FileStatus::Renamed { from: "a".into() };
            for (status, look) in [
                (FileStatus::Added, (t.file_added(), false)),
                (FileStatus::Modified, (t.file_modified(), false)),
                (renamed, (t.file_renamed(), false)),
                (FileStatus::Deleted, (t.file_deleted(), true)),
            ] {
                assert_eq!(name_look(&status, t), look, "{status:?}");
            }
        }
    }

    #[test]
    fn a_folder_name_has_the_colour_of_its_status_and_no_strike() {
        for t in themes() {
            let renamed = FileStatus::Renamed { from: "a".into() };
            for (status, color) in [
                (FileStatus::Added, t.file_added()),
                (FileStatus::Modified, t.file_modified()),
                (renamed, t.file_renamed()),
                (FileStatus::Deleted, t.file_deleted()),
            ] {
                for kind in [NodeKind::Repo, NodeKind::Worktree, NodeKind::Folder] {
                    let row = TreeRow {
                        status: status.clone(),
                        ..tree_row(kind, 1)
                    };
                    let mut name = folder_name(&row, t);
                    let style = name.style();
                    assert_eq!(style.text.color, Some(color.into()), "{kind:?} {status:?}");
                    assert_eq!(style.text.strikethrough, None, "{kind:?} {status:?}");
                }
            }
        }
    }

    #[test]
    fn the_open_button_shows_a_file_whole_and_is_active_while_it_is_on_screen() {
        use crate::edit_review::run;

        for compare in [false, true] {
            let (dir, store, mut review) = made(&["a".into()]);
            let id = review.files()[0].item.id.clone();
            if compare {
                // Changed on disk, so a reject asks first.
                std::fs::write(dir.path().join("repo").join("a"), "mine\n").unwrap();
                for job in review.handle(Action::Act(Act::Reject, id.clone())) {
                    review.finish(run(job, &store));
                }
                review.handle(Action::Compare);
                assert!(review.compare.is_some());
            }
            for selected in [None, Some(id.as_str()), Some("other")] {
                for (whole, all) in [(false, false), (false, true), (true, false), (true, true)] {
                    let what = format!("{selected:?} whole={whole} all={all} compare={compare}");
                    if review.is_whole(&id) != whole {
                        review.handle(Action::ToggleWhole(id.clone()));
                    }
                    review.selected = selected.map(Into::into);
                    review.review_all = all;
                    let on = selected == Some(id.as_str()) && whole && !all && !compare;
                    let (action, tooltip, active) = open_button(&review, &id);
                    assert!(
                        matches!(action, Action::OpenWhole(sent) if sent == id),
                        "{what}"
                    );
                    assert_eq!(active, on, "{what}");
                    let want = if on {
                        "Back to changes only"
                    } else {
                        "Show the whole file"
                    };
                    assert_eq!(tooltip, want, "{what}");
                }
            }
        }
        for t in themes() {
            for (on, color) in [(false, t.list_icon()), (true, t.list_text())] {
                let mut glyph = open_glyph(on, t);
                assert_eq!(glyph.style().text.color, Some(color.into()), "{on}");
            }
        }
    }

    #[test]
    fn each_status_has_its_letter_in_the_colour_of_its_name() {
        for t in themes() {
            let renamed = FileStatus::Renamed { from: "a".into() };
            for (status, text, color) in [
                (FileStatus::Added, "A", t.file_added()),
                (FileStatus::Modified, "M", t.file_modified()),
                (renamed, "R", t.file_renamed()),
                (FileStatus::Deleted, "D", t.file_deleted()),
            ] {
                assert_eq!(letter(&status), text);
                let mut element = status_letter(&status, t);
                let style = element.style();
                assert_eq!(style.text.color, Some(color.into()), "{text}");
                assert_eq!(style.text.strikethrough, None, "{text}");
                assert_eq!(style.text.font_size, Some(px(12.).into()), "{text}");
                assert_eq!(style.size.width, Some(px(14.).into()), "{text}");
                assert_eq!(style.flex_shrink, Some(0.), "{text}");
                assert_eq!(style.justify_content, Some(JustifyContent::Center));
            }
        }
    }

    #[test]
    fn a_renamed_file_shows_both_names_without_folders() {
        for from in ["old.rs", "src/old.rs", r"src\deep\old.rs"] {
            let status = FileStatus::Renamed { from: from.into() };
            assert_eq!(file_label("new.rs", &status), "old.rs → new.rs");
        }
        assert_eq!(file_label("a.rs", &FileStatus::Deleted), "a.rs");
    }

    #[test]
    fn both_names_of_a_rename_are_marked_once() {
        // The held list hands over names that are marked already.
        let marked = "a⟨U+202E⟩.rs";
        for (from, name) in [("src/a\u{202e}.rs", "a\u{202e}.rs"), (marked, marked)] {
            let status = FileStatus::Renamed { from: from.into() };
            assert_eq!(file_label(name, &status), format!("{marked} → {marked}"));
        }
    }

    #[test]
    fn an_empty_tab_says_why() {
        let mut review = EditReview::new(true, true);
        let text = empty_text(&review).unwrap();
        for part in ["arvine-feed plugin", "README", "shell commands"] {
            assert!(text.contains(part), "{part}");
        }
        review.say("message".into());
        assert_eq!(empty_text(&review), None);
    }

    #[test]
    fn a_loading_archive_says_so_even_under_a_status_line() {
        let mut review = EditReview::new(true, true);
        review.handle(Action::OpenArchive("1-a".into()));
        assert_eq!(empty_text(&review), Some("Loading..."));
        review.say("message".into());
        assert_eq!(empty_text(&review), Some("Loading..."));
    }

    #[test]
    fn archived_files_offer_no_actions() {
        assert_eq!(acts(Tab::History).count(), 0);
        for tab in [Tab::Pending, Tab::Accepted, Tab::Rejected] {
            assert!(acts(tab).count() > 0, "{tab:?}");
        }
    }

    #[test]
    fn only_a_new_selection_in_the_same_list_scrolls() {
        let shown = |tab, archive: Option<&str>, file: Option<&str>| -> Shown {
            (tab, archive.map(Into::into), file.map(Into::into))
        };
        let last = shown(Tab::Pending, None, Some("a"));
        for (now, want) in [
            (shown(Tab::Pending, None, Some("b")), Some("b")),
            (shown(Tab::Pending, None, Some("a")), None),
            (shown(Tab::Pending, None, None), None),
            (shown(Tab::Accepted, None, Some("b")), None),
            (shown(Tab::Pending, Some("x"), Some("b")), None),
        ] {
            assert_eq!(newly_selected(&last, &now), want, "{now:?}");
        }
    }

    fn tree_row(kind: NodeKind, depth: usize) -> TreeRow {
        TreeRow {
            key: "k".into(),
            depth,
            name: "n".into(),
            kind,
            added: 0,
            removed: 0,
            status: FileStatus::Modified,
            open: true,
        }
    }

    fn drawn_file(selected: bool, depth: usize, t: Theme) -> Stateful<Div> {
        let row = tree_row(NodeKind::File(0), depth);
        let file = TreeFile {
            repo: "r".into(),
            worktree: String::new(),
            path: "a.rs".into(),
            status: FileStatus::Modified,
            added: 1,
            removed: 1,
            item: (),
        };
        file_cells(&row, &file, "f", selected, "a.rs".into(), t)
    }

    fn drawn(kind: NodeKind, depth: usize, t: Theme) -> Stateful<Div> {
        if kind != NodeKind::File(0) {
            return folder_row(&tree_row(kind, depth), t);
        }
        drawn_file(false, depth, t)
    }

    #[test]
    fn every_row_of_a_depth_has_one_indent_and_the_height_the_lists_count_on() {
        let t = Theme::from_frosted(false);
        assert_eq!(ROW_H, 22.);
        for (depth, left) in [(0, 8.), (1, 16.), (3, 32.)] {
            let kinds = [
                NodeKind::Repo,
                NodeKind::Worktree,
                NodeKind::Folder,
                NodeKind::File(0),
            ];
            for kind in kinds {
                let mut row = drawn(kind, depth, t);
                let style = row.style();
                assert_eq!(
                    style.padding.left,
                    Some(px(left).into()),
                    "{kind:?} {depth}"
                );
                assert_eq!(
                    style.size.height,
                    Some(px(ROW_H).into()),
                    "{kind:?} {depth}"
                );
            }
        }
    }

    #[test]
    fn each_level_above_a_row_has_a_hidden_full_height_line_in_its_first_slot() {
        for t in themes() {
            for (depth, xs) in [(0, &[][..]), (1, &[16.]), (3, &[16., 24., 32.])] {
                let lines: Vec<Div> = guides(depth, t).collect();
                assert_eq!(lines.len(), xs.len(), "depth {depth}");
                for (mut line, x) in lines.into_iter().zip(xs) {
                    let style = line.style();
                    assert_eq!(style.inset.left, Some(px(*x).into()), "depth {depth}");
                    assert_eq!(style.inset.top, Some(px(0.).into()));
                    assert_eq!(style.inset.bottom, Some(px(0.).into()));
                    assert_eq!(style.size.width, Some(px(1.).into()));
                    assert_eq!(style.background, Some(t.list_guide().into()));
                    assert_eq!(style.visibility, Some(Visibility::Hidden));
                }
            }
        }
    }

    #[test]
    fn rows_have_the_list_text_colour_and_corners_and_shade_only_when_selected() {
        for t in themes() {
            for (mut row, background) in [
                (drawn(NodeKind::Folder, 1, t), None),
                (drawn_file(false, 1, t), None),
                (drawn_file(true, 1, t), Some(t.list_selected().into())),
            ] {
                let style = row.style();
                assert_eq!(style.text.color, Some(t.list_text().into()));
                assert_eq!(style.corner_radii.top_left, Some(px(3.).into()));
                assert_eq!(style.corner_radii.bottom_right, Some(px(3.).into()));
                assert_eq!(style.background, background);
            }
        }
    }

    #[test]
    fn the_folder_arrow_and_the_row_buttons_are_16px_in_the_list_tint() {
        for t in themes() {
            let button = button_glyph(icons::LIST_OPEN, t);
            for mut glyph in [arrow(false, t), arrow(true, t), button] {
                let style = glyph.style();
                assert_eq!(style.text.color, Some(t.list_icon().into()));
                assert_eq!(style.size.width, Some(px(16.).into()));
                assert_eq!(style.size.height, Some(px(16.).into()));
            }
        }
    }

    #[test]
    fn each_action_has_its_list_icon() {
        for (act, icon) in [
            (Act::Accept, icons::LIST_CHECK),
            (Act::Reject, icons::LIST_CLOSE),
            (Act::Reapply, icons::LIST_REDO),
            (Act::Revert, icons::LIST_UNDO),
        ] {
            assert_eq!(act_icon(act), icon, "{act:?}");
        }
    }

    #[test]
    fn only_a_pending_file_with_comments_has_a_count() {
        for (count, want) in [
            (0, None),
            (1, Some("1 comment, sent when you accept or reject")),
            (2, Some("2 comments, sent when you accept or reject")),
            (11, Some("11 comments, sent when you accept or reject")),
        ] {
            assert_eq!(comment_tip(Tab::Pending, count).as_deref(), want, "{count}");
            for tab in [Tab::Accepted, Tab::Rejected, Tab::History] {
                assert_eq!(comment_tip(tab, count), None, "{tab:?} {count}");
            }
        }
    }

    #[test]
    fn the_comment_count_is_a_small_muted_badge_that_keeps_its_width() {
        for t in themes() {
            let mut badge = comment_badge(t, "f", 2, "2 comments".into());
            let style = badge.style();
            assert_eq!(style.text.color, Some(t.text_muted().into()));
            assert_eq!(style.text.font_size, Some(px(10.).into()));
            assert_eq!(style.border_color, Some(t.border().into()));
            assert_eq!(style.flex_shrink, Some(0.));
        }
    }

    #[test]
    fn line_counts_are_added_then_removed_in_their_status_colours() {
        for t in themes() {
            for (added, removed, colors) in [
                (3, 2, vec![t.file_added(), t.file_deleted()]),
                (3, 0, vec![t.file_added()]),
                (0, 2, vec![t.file_deleted()]),
                (0, 0, vec![]),
            ] {
                let got: Vec<_> = counts(added, removed, t)
                    .map(|mut count| count.style().text.color)
                    .collect();
                let want: Vec<_> = colors.into_iter().map(|c| Some(c.into())).collect();
                assert_eq!(got, want, "+{added} -{removed}");
            }
        }
    }

    /// A review of the files an agent has made, with the store and its folder.
    fn made(files: &[String]) -> (tempfile::TempDir, arvine_mux::edits::EditStore, EditReview) {
        use crate::edit_review::run;
        use arvine_mux::edits::{EditContext, EditStore};

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let pane = EditContext {
            agent: "agent".into(),
            workspace: 1,
            pane: 1,
        };
        for name in files {
            let path = repo.join(name);
            store.begin_edit(&pane, &path).unwrap();
            std::fs::write(&path, "new\n").unwrap();
            store.finish_edit(&pane, &path).unwrap();
        }
        let mut review = EditReview::new(true, true);
        for job in review.handle(Action::Reload) {
            review.finish(run(job, &store));
        }
        (dir, store, review)
    }

    /// The names the rail draws once an agent has made these files.
    fn drawn_names(files: &[String]) -> Vec<String> {
        let (_dir, _store, review) = made(files);
        let rows = review.rows();
        let names = rows.iter().filter_map(|row| match row.kind {
            NodeKind::File(i) => Some(file_label(&row.name, &review.files()[i].status)),
            _ => None,
        });
        names.collect()
    }

    #[test]
    fn a_name_that_reorders_its_letters_is_marked() {
        // Drawn unmarked, this reads as "bill_exe.pdf".
        let drawn = drawn_names(&["bill_\u{202e}fdp.exe".into()]);
        assert!(drawn[0].contains("U+202E"), "{drawn:?}");
    }

    #[test]
    fn no_name_is_drawn_with_a_character_that_hides_or_reorders() {
        use crate::gui::code_peek_diff::hidden_char;

        let hidden = "\u{ad}\u{61c}\u{200b}\u{200e}\u{202e}\u{2060}\u{2066}\u{3164}\u{feff}";
        let mut files = Vec::new();
        for c in hidden.chars() {
            let at = u32::from(c);
            files.extend([
                format!("{c}a{at}"),
                format!("a{c}{at}"),
                format!("a{at}{c}"),
            ]);
        }
        let drawn = drawn_names(&files);
        assert_eq!(drawn.len(), files.len());
        let raw: Vec<_> = drawn.iter().filter(|n| n.contains(hidden_char)).collect();
        assert!(raw.is_empty(), "drawn as they are: {raw:?}");
    }

    #[test]
    fn a_folder_rows_name_is_marked_like_a_files() {
        for (name, drawn) in [
            ("src/gui", "src/gui"),
            ("fdp_\u{202e}exe", "fdp_⟨U+202E⟩exe"),
            ("\u{200b}a\u{2066}", "⟨U+200B⟩a⟨U+2066⟩"),
            ("a\nb\tc", "a⟨U+000A⟩b→   c"),
            // The held list hands over names that are marked already.
            ("a⟨U+202E⟩", "a⟨U+202E⟩"),
        ] {
            let row = TreeRow {
                name: name.into(),
                ..tree_row(NodeKind::Folder, 1)
            };
            assert_eq!(folder_label(&row), drawn, "{name:?}");
        }
    }
}
