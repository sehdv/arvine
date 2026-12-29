//! The Code Peek workspace: held reviews on the left, the selected file's old and new side on the
//! right. Paths and contents are untrusted and only ever drawn as text.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use arvine_mux::file_tree::{tree_rows, FileStatus, NodeKind, TreeFile};
use arvine_mux::review::{FileVerdict, PendingReview, ReviewKind};
use gpui::{
    div, prelude::*, px, rgba, AnyElement, App, Context, Div, Entity, FontWeight, MouseButton,
    SharedString, Stateful, Window,
};

use super::code_peek::{Action, CodePeekState};
use super::code_peek_diff::{command_dir, visible, Cell, Change, Loaded, Row};
use super::diff_view::unquote;
use super::edits::PeekView;
use super::panels::{sidebar_card, sidebar_tile};
use super::sheen::sheen;
use super::tooltips::tip;
use super::ArvineView;
use super::{comment_messages, edits_diff, edits_rail, icons, pr_list, whole_file};
use crate::edit_review::root_names;
use crate::line_comments::{Comment, Side};
use crate::theme::{Radius, Space, Theme};

const RAIL_W_PX: f32 = 384.0;
/// Width of the line number cell of one side.
const NUMBER_PX: f32 = 40.;

pub(super) fn button(
    t: Theme,
    id: impl Into<gpui::ElementId>,
    label: impl IntoElement,
    press: impl Fn(&mut ArvineView, &mut Window, &mut Context<ArvineView>) + 'static,
    cx: &mut Context<ArvineView>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(Space::xs())
        .rounded(Radius::sm())
        .cursor_pointer()
        .hover(move |s| s.bg(t.bg_header()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, window, cx| {
                cx.stop_propagation();
                press(view, window, cx);
            }),
        )
        .child(label)
}

/// What a button of the PR view does.
fn act(action: Action) -> impl Fn(&mut ArvineView, &mut Window, &mut Context<ArvineView>) {
    move |view, window, cx| view.on_peek_action(action.clone(), window, cx)
}

/// The rail's first line: title and the Edits | PR switch.
fn view_switch(shown: PeekView, t: Theme, cx: &mut Context<ArvineView>) -> gpui::Div {
    let edits = button(
        t,
        "peek-edits",
        "Edits",
        |view, _, cx| view.open_edits(cx),
        cx,
    );
    let pr = button(t, "peek-pr", "PR", |view, _, cx| view.open_held(cx), cx);
    let buttons = [(edits, PeekView::Edits), (pr, PeekView::Pr)];
    let parts = buttons.map(|(el, view)| {
        el.px(Space::md())
            .py(px(2.))
            .rounded(Radius::pill())
            .text_color(t.text_muted())
            .when(view == shown, |el| {
                el.bg(t.bg_card_active()).text_color(t.text_primary())
            })
    });
    let switch = div()
        .flex()
        .gap(px(2.))
        .p(px(2.))
        .rounded(Radius::pill())
        .border_1()
        .border_color(t.border())
        .bg(t.bg_card())
        .children(parts);
    let title = div().text_sm().font_weight(FontWeight::SEMIBOLD);
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .px(Space::md())
        .pt(Space::md())
        .pb(Space::sm())
        .child(title.child("Code Peek"))
        .child(switch)
}

fn side(
    t: Theme,
    cell: Option<&Cell>,
    tint: (gpui::Rgba, gpui::Rgba),
    comment: Option<Stateful<Div>>,
) -> gpui::Div {
    let (bg, fg) = match cell {
        Some(c) if c.changed => tint,
        _ => (rgba(0x00000000), t.text_secondary()),
    };
    div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .gap(Space::sm())
        .bg(bg)
        .child(
            div()
                .flex_shrink_0()
                .w(px(NUMBER_PX))
                .text_color(t.text_muted())
                .children(cell.map(|c| c.line.to_string()))
                .when_some(comment, |el, button| el.relative().child(button)),
        )
        // No `whitespace_nowrap`: long lines wrap, and the row grows for both sides.
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_color(fg)
                .children(cell.map(|c| c.text.clone())),
        )
}

/// A row of the comparison, with the comment buttons of its old and new side.
fn row(
    t: Theme,
    (old, new): &Row,
    (on_old, on_new): (Option<Stateful<Div>>, Option<Stateful<Div>>),
) -> gpui::Div {
    let del = (t.diff_del_bg(), t.diff_del());
    let add = (t.diff_add_bg(), t.diff_add());
    div()
        .group(whole_file::ROW_GROUP)
        .flex()
        .gap(Space::sm())
        .child(side(t, old.as_ref(), del, on_old))
        .child(side(t, new.as_ref(), add, on_new))
}

/// The button that opens a comment on the line of a cell of row `at`.
fn comment_button(
    t: Theme,
    at: usize,
    side: Side,
    cell: &Cell,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    let press = act(Action::Comment {
        side,
        line: cell.line as usize,
        quoted: cell.text.clone(),
    });
    // At the right end of the number cell: the numbers start at the left.
    whole_file::plus_button(t, format!("peek-comment-{at}-{side:?}"))
        .left(px(NUMBER_PX - whole_file::BUTTON))
        .top(px(1.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, window, cx| {
                cx.stop_propagation();
                press(view, window, cx);
            }),
        )
}

/// A comment, or the input when it has no place in the list, under its row or above them all.
fn comment_box(
    t: Theme,
    (comment, saved): (&Comment, Option<usize>),
    lost: bool,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    let mark = if lost { "line changed: " } else { "" };
    let caret = if saved.is_none() { "|" } else { "" };
    let text = format!("{mark}{}{caret}", visible(&comment.text));
    let empty = saved.is_none() && comment.text.is_empty();
    let id = saved.map_or("peek-draft".to_string(), |i| format!("peek-note-{i}"));
    let body = div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .px(Space::sm())
        .child(div().min_w(px(0.)).child(text))
        .when(empty, |el| {
            let hint = div().min_w(px(0.)).text_color(t.text_muted());
            el.child(hint.child(whole_file::HINT))
        });
    let out = whole_file::note_shell(t, id.into(), NUMBER_PX).child(body);
    let Some(index) = saved else {
        return out;
    };
    let press = act(Action::EditComment(index));
    out.cursor_pointer().on_mouse_down(
        MouseButton::Left,
        cx.listener(move |view, _, window, cx| {
            cx.stop_propagation();
            press(view, window, cx);
        }),
    )
}

/// Which comments stand above all rows, because their line has none, and which under each row.
/// Both are indices into `shown`, in its order. Without comments both are empty.
fn place(rows: &[Row], shown: &[(&Comment, Option<usize>)]) -> (Vec<usize>, Vec<Vec<usize>>) {
    let (mut top, mut under) = (Vec::new(), Vec::new());
    if shown.is_empty() {
        return (top, under);
    }
    let mut lines: HashMap<(bool, usize), Vec<usize>> = HashMap::new();
    for (i, (comment, _)) in shown.iter().enumerate() {
        if comment.lost {
            top.push(i);
        } else {
            let line = (comment.side == Side::New, comment.line);
            lines.entry(line).or_default().push(i);
        }
    }
    under.extend(rows.iter().map(|(old, new)| {
        // The old side of an unchanged line takes no comment.
        let old = old.as_ref().filter(|c| c.changed);
        let old = old.and_then(|c| lines.remove(&(false, c.line as usize)));
        let new = new
            .as_ref()
            .and_then(|c| lines.remove(&(true, c.line as usize)));
        old.into_iter().chain(new).flatten().collect()
    }));
    top.extend(lines.into_values().flatten());
    top.sort_unstable();
    (top, under)
}

/// What the loaded diff says about a held file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Known {
    /// False while the diff is not loaded or has nothing for the path: the status is a stand-in.
    status: bool,
    counts: Option<(usize, usize)>,
}

fn loaded(state: &CodePeekState) -> Option<&Loaded> {
    state.diff.as_ref()?.as_ref().ok()
}

/// Whether the entry stands for a command whose files are unknown, not for a file of that name.
fn stands_in(path: &str, loaded: Option<&Loaded>) -> bool {
    let file = loaded.and_then(|l| l.files.get(path));
    matches!(path, "(interactive)" | "(no file list)")
        && file.is_none_or(|f| f.counts.is_none() && !f.binary)
}

/// Says which changes of the loaded diff the review does not list.
fn unlisted(review: &PendingReview, loaded: &Loaded) -> Option<String> {
    let raw = || review.files.iter().map(|f| f.path.as_str());
    // Git separates by `/`, so among such paths a backslash is part of a name.
    let backslashes = !raw().any(|path| path.contains('/'));
    let listed = raw().map(|path| {
        let name = unquote(path);
        if loaded.files.contains_key(path) {
            path.to_string()
        } else if backslashes && name == path {
            name.replace('\\', "/")
        } else {
            name
        }
    });
    let listed: HashSet<String> = listed.collect();
    let files = loaded.files.iter();
    let missing = files.filter(|(path, file)| {
        // The new end of a rename speaks for both.
        file.moved_to.is_none() && !listed.contains(*path) && !stands_in(path, Some(loaded))
    });
    let names = missing.map(|(path, file)| match &file.from {
        Some(from) if !listed.contains(from) => format!("{} → {}", visible(from), visible(path)),
        _ => visible(path),
    });
    let names: Vec<String> = names.collect();
    let what = match names.len() {
        0 => return None,
        1 => "1 changed file is".to_string(),
        n => format!("{n} changed files are"),
    };
    let shown = names.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
    let more = names.len().saturating_sub(5);
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    Some(format!("{what} not in this list: {shown}{more}"))
}

/// A review's path as a file of the tree. The tree path is only for showing.
fn held_file(
    path: &str,
    loaded: Option<&Loaded>,
    (repo, worktree): &(String, String),
) -> TreeFile<Known> {
    let view = loaded.and_then(|l| l.files.get(path));
    let view = view.filter(|_| !stands_in(path, loaded));
    let status = match view.map(|v| (v.change, &v.from)) {
        Some((Change::Added, _)) => FileStatus::Added,
        Some((Change::Deleted, _)) => FileStatus::Deleted,
        Some((Change::Renamed, Some(from))) => FileStatus::Renamed {
            from: visible(from),
        },
        _ => FileStatus::Modified,
    };
    let counts = view.and_then(|v| v.counts);
    let (added, removed) = counts.unwrap_or_default();
    TreeFile {
        repo: repo.clone(),
        worktree: worktree.clone(),
        // `gh` lists odd names quoted and escaped.
        path: visible(&unquote(path)),
        status,
        added,
        removed,
        item: Known {
            status: view.is_some(),
            counts,
        },
    }
}

/// One per entry of the review, in its order, so an index is valid in both.
fn held_files(
    review: &PendingReview,
    loaded: Option<&Loaded>,
    names: &(String, String),
) -> Vec<TreeFile<Known>> {
    let files = review.files.iter();
    files.map(|f| held_file(&f.path, loaded, names)).collect()
}

fn held_look(file: &TreeFile<Known>, t: Theme) -> (gpui::Rgba, bool) {
    if file.item.status {
        edits_rail::name_look(&file.status, t)
    } else {
        (t.list_text(), false)
    }
}

/// None for a file whose status is unknown.
fn held_letter(file: &TreeFile<Known>, t: Theme) -> Option<Div> {
    file.item
        .status
        .then(|| edits_rail::status_letter(&file.status, t))
}

/// Repository and worktree name of a directory, without running git.
fn lineage(dir: &Path) -> (String, String) {
    let dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.into());
    let mut above = dir.ancestors();
    root_names(above.find(|d| d.join(".git").exists()).unwrap_or(&dir))
}

/// View state of the shown review's tree.
#[derive(Default)]
struct Folders {
    review: Option<u64>,
    /// Repository and worktree.
    names: (String, String),
    closed: HashSet<String>,
}

impl Folders {
    /// Another review starts with all folders open.
    fn show(&mut self, review: &PendingReview) {
        if self.review != Some(review.id) {
            *self = Self {
                review: Some(review.id),
                names: lineage(&command_dir(&review.cwd, &review.argv)),
                closed: HashSet::new(),
            };
        }
    }

    fn toggle(&mut self, key: &str) {
        if !self.closed.remove(key) {
            self.closed.insert(key.into());
        }
    }
}

/// The files of the shown review. An element of its own because its state needs the window.
/// `active` is false while a pull request's file is selected instead of a held one.
#[derive(IntoElement)]
struct HeldTree {
    view: Entity<ArvineView>,
    review: PendingReview,
    active: bool,
}

impl RenderOnce for HeldTree {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let folders = window.use_keyed_state("held-folders", cx, |_, _| Folders::default());
        folders.update(cx, |folders, _| folders.show(&self.review));
        self.view.clone().update(cx, |view, cx| {
            let (t, state) = (view.theme, &view.wiring.code_peek);
            let shown = folders.read(cx);
            let files = held_files(&self.review, loaded(state), &shown.names);
            let rows = tree_rows(&files, &shown.closed);
            let selected = state.selected.as_ref().filter(|_| self.active);
            let rows = rows.iter().map(|row| {
                let file = match row.kind {
                    NodeKind::File(i) => files.get(i).zip(self.review.files.get(i)).zip(Some(i)),
                    _ => None,
                };
                if let Some(((file, entry), i)) = file {
                    let verdict = self.review.verdicts.get(&entry.path);
                    let selected = selected == Some(&entry.path);
                    let cells = edits_rail::file_cells_as(
                        row,
                        file,
                        &row.key,
                        selected,
                        entry.path.clone(),
                        held_look(file, t),
                        t,
                    );
                    let count = state.comments(&entry.path).map_or(0, |c| c.count());
                    let el = held_row(cells, i, &entry.path, verdict, count, t, cx);
                    return el.children(held_letter(file, t));
                }
                let (folders, key) = (folders.clone(), row.key.clone());
                edits_rail::folder_row(row, t).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    folders.update(cx, |folders, cx| {
                        folders.toggle(&key);
                        cx.notify();
                    });
                })
            });
            let tree = div().group(edits_rail::TREE_GROUP).px(px(6.));
            tree.children(rows.collect::<Vec<_>>())
        })
    }
}

/// The tooltip of a held file's comment count; a file without comments has none.
fn held_tip(count: usize) -> Option<String> {
    let s = if count == 1 { "" } else { "s" };
    (count > 0).then(|| format!("{count} comment{s}, sent with your verdict"))
}

/// Adds the comment count, the verdict given and the buttons to a file's cells.
fn held_row(
    cells: Stateful<Div>,
    i: usize,
    path: &str,
    verdict: Option<&FileVerdict>,
    comments: usize,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    let mark = verdict.map(|verdict| match verdict {
        FileVerdict::Approved => icons::icon(icons::LIST_CHECK, 12., t.file_added()),
        FileVerdict::Denied { .. } => icons::icon(icons::LIST_CLOSE, 12., t.file_deleted()),
    });
    let approve = edits_rail::button_glyph(icons::LIST_CHECK, t);
    let approve = button(
        t,
        ("peek-ok", i),
        approve,
        act(Action::Approve(path.into())),
        cx,
    );
    let deny = edits_rail::button_glyph(icons::LIST_CLOSE, t);
    let deny = button(t, ("peek-no", i), deny, act(Action::Deny(path.into())), cx);
    let select = act(Action::Select(path.into()));
    let id = format!("held-{i}");
    let comments = held_tip(comments).map(|text| edits_rail::comment_badge(t, &id, comments, text));
    cells
        .children(comments)
        .children(mark)
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .child(edits_rail::icon_button(approve, t, "Approve"))
                .child(edits_rail::icon_button(deny, t, "Deny")),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, window, cx| select(view, window, cx)),
        )
}

/// A labelled button for an action of a held review.
fn pill(
    t: Theme,
    id: &'static str,
    label: &'static str,
    primary: bool,
    action: Action,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    let press = act(action);
    edits_rail::pill_look(t, id, label, primary)
        .flex_shrink_0()
        .py(px(1.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, window, cx| press(view, window, cx)),
        )
}

/// One review's header and, for the shown one, its files.
fn rail_review(
    state: &CodePeekState,
    review: &PendingReview,
    active: bool,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> Div {
    let id = review.id;
    let shown = state.review_id == Some(id);
    let (decided, total) = review.progress();
    let kind = match review.kind {
        ReviewKind::GitCommit => "git commit",
        ReviewKind::GhPrMerge => "gh pr merge",
    };
    let header = div()
        .flex()
        .items_center()
        .gap(Space::sm())
        .px(Space::md())
        .py(Space::xs())
        .child(
            div()
                .id(("peek-review", id))
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, _, cx| view.open_review(id, cx)),
                )
                .child(format!("Review #{id} · {kind} · {decided}/{total}")),
        )
        .when(shown, |el| {
            let all = Action::AcceptAll;
            el.child(pill(t, "peek-all", "Accept all", false, all, cx))
        });
    div().flex().flex_col().child(header).when(shown, |el| {
        el.child(HeldTree {
            view: cx.entity(),
            review: review.clone(),
            active,
        })
    })
}

/// The selected file as the tool line names it, and whether it has lines to compare. None for an
/// entry that is no file.
fn compared(state: &CodePeekState) -> Option<(TreeFile<Known>, bool)> {
    let (path, loaded) = (state.selected.as_deref()?, loaded(state));
    let file = loaded.and_then(|l| l.files.get(path));
    let lines = file.is_none_or(|f| !f.binary);
    (!stands_in(path, loaded)).then(|| (held_file(path, loaded, &Default::default()), lines))
}

/// The tool line and the column headers above [`compare`].
fn compare_head(state: &CodePeekState, t: Theme, cx: &mut Context<ArvineView>) -> Option<Div> {
    let ((file, lines), path) = (compared(state)?, state.selected.clone()?);
    let (color, _) = held_look(&file, t);
    let name = match &file.status {
        FileStatus::Renamed { from } => format!("{from} → {}", file.path),
        _ => file.path.clone(),
    };
    let count = |color, text: String| div().flex_shrink_0().text_color(color).child(text);
    let counts = file.item.counts.map(|(added, removed)| {
        [
            count(t.diff_add(), format!("+{added}")),
            count(t.diff_del(), format!("-{removed}")),
        ]
    });
    let title = div()
        .flex_1()
        .min_w(px(0.))
        .flex()
        .items_center()
        .gap(Space::sm())
        .child(icons::file_icon(t, &file.path))
        .child(
            div()
                .min_w(px(0.))
                .truncate()
                .font_family("Consolas")
                .text_color(color)
                .child(name),
        )
        .children(counts.into_iter().flatten());
    let (deny, approve) = (Action::Deny(path.clone()), Action::Approve(path));
    let line = div()
        .flex()
        .items_center()
        .gap(Space::sm())
        .px(Space::md())
        .py(Space::sm())
        .border_b_1()
        .border_color(t.border())
        .child(title)
        .child(pill(t, "peek-deny", "Deny", false, deny, cx))
        .child(pill(t, "peek-approve", "Approve", true, approve, cx));
    let side = |name| div().flex_1().px(Space::md()).py(px(3.)).child(name);
    let sides = div()
        .flex()
        .text_size(px(11.))
        .text_color(t.text_muted())
        .border_b_1()
        .border_color(t.border())
        .child(side("Original"))
        .child(side("Proposed").border_l_1().border_color(t.border()));
    let head = div().flex_shrink_0().child(line);
    Some(head.when(lines, |el| el.child(sides)))
}

/// The selected file, or why there is nothing to compare.
fn compare(
    state: &CodePeekState,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> gpui::Stateful<gpui::Div> {
    let body = div()
        .id(SharedString::from(format!(
            "peek-diff-{:?}-{:?}",
            state.review_id, state.selected
        )))
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .font_family("Consolas")
        .text_size(px(11.));
    let note = |text: String| div().p(Space::sm()).text_color(t.text_muted()).child(text);
    // Entries that stand for a command whose files are unknown, unless a file has that name.
    let real = |p: &str| {
        let loaded = state.diff.as_ref().and_then(|d| d.as_ref().ok());
        loaded.is_some_and(|l| l.files.contains_key(p))
    };
    let unknown = match state.selected.as_deref().filter(|p| !real(p)) {
        Some("(interactive)") => Some(
            "Interactive commit: what it takes is only chosen while it runs, so there is \
             nothing to compare.",
        ),
        Some("(no file list)") => Some(
            "The files of this merge could not be listed, so there is nothing to compare. \
             Check the pull request before approving.",
        ),
        _ => None,
    };
    if let Some(text) = unknown {
        return body.child(note(text.into()));
    }
    let loaded = match &state.diff {
        None => return body.child(note("Loading...".into())),
        Some(Err(e)) => {
            let retry = button(t, "peek-retry", "Retry", act(Action::Retry), cx);
            return body.child(note(e.clone())).child(div().flex().child(retry));
        }
        Some(Ok(loaded)) => loaded,
    };
    let comments = state.selected.as_deref().and_then(|p| state.comments(p));
    let shown = comments.map(whole_file::shown).unwrap_or_default();
    let file = state.selected.as_ref().and_then(|p| loaded.files.get(p));
    let Some(file) = file else {
        let lost = shown.iter().map(|&c| comment_box(t, c, true, cx));
        let text = "No preview: the diff has no change for this path";
        return body
            .child(note(text.into()))
            .children(lost.collect::<Vec<_>>());
    };
    let (top, under) = place(&file.rows, &shown);
    let mut lines: Vec<AnyElement> = Vec::new();
    for i in top {
        lines.push(comment_box(t, shown[i], true, cx).into_any_element());
    }
    for (at, cells) in file.rows.iter().enumerate() {
        let (old, new) = cells;
        let old = old.as_ref().filter(|c| c.changed);
        let buttons = (
            old.map(|c| comment_button(t, at, Side::Old, c, cx)),
            new.as_ref()
                .map(|c| comment_button(t, at, Side::New, c, cx)),
        );
        lines.push(row(t, cells, buttons).into_any_element());
        for &i in under.get(at).into_iter().flatten() {
            lines.push(comment_box(t, shown[i], false, cx).into_any_element());
        }
    }
    body.when(loaded.partial, |el| {
        el.child(note(
            "Partial context: the PR is not available locally, so only the lines around each \
             change are shown."
                .into(),
        ))
    })
    .when(file.binary, |el| {
        el.child(note("Binary file, no text to compare".into()))
    })
    .children(file.notes.iter().map(|n| note(n.clone())))
    .children(lines)
    .when(file.hidden > 0, |el| {
        el.child(note(format!("{} more rows not shown", file.hidden)))
    })
}

impl ArvineView {
    pub(super) fn render_code_peek(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.wiring.edits.view == PeekView::Pr {
            self.sync_prs(cx);
        }
        let t = self.theme;
        let state = &self.wiring.code_peek;
        let reviews: Vec<PendingReview> = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.reviews().cloned().collect()
        };
        let shown = reviews.iter().find(|r| state.review_id == Some(r.id));
        let rail = div()
            .w(px(RAIL_W_PX))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(t.bg_sidebar())
            .border_r_1()
            .border_color(t.border())
            .child(sheen(px(0.), t.light))
            .child(view_switch(self.wiring.edits.view, t, cx));
        let page = |rail: gpui::Div, right: AnyElement| {
            div()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex()
                .bg(t.bg_pane())
                .text_xs()
                // GPUI text defaults to black; names, buttons and notes inherit this.
                .text_color(t.text_primary())
                .child(rail)
                .child(right)
                .into_any_element()
        };
        if self.wiring.edits.view == PeekView::Edits {
            let edits = &self.wiring.edits;
            let rail = rail
                .child(edits_rail::render(&edits.review, &edits.scroll, t, cx))
                .children(self.render_file_menu(cx));
            return page(rail, edits_diff::render(&edits.review, t, cx));
        }
        let prs = &self.wiring.pr_list;
        let pr_file = prs.selected.is_some();
        let held = reviews.iter();
        let held = held.map(|r| rail_review(state, r, !pr_file, t, cx));
        let held: Vec<_> = held.collect();
        let none = div().px(Space::md()).text_color(t.text_muted());
        let rail = rail
            .child(pr_list::heading(t, "Pull requests"))
            .child(pr_list::render(prs, !held.is_empty(), t, cx))
            .child(pr_list::heading(t, "Held commits and merges"))
            .when(held.is_empty(), |el| {
                el.child(none.flex_shrink_0().child("No held reviews."))
            })
            .when(!held.is_empty(), |el| {
                el.child(
                    div()
                        .id("peek-rail")
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .children(held),
                )
            });
        let reason = state.reason.as_ref().map(|(path, text)| {
            div()
                .flex()
                .gap(Space::sm())
                .p(Space::sm())
                .border_b_1()
                .border_color(t.border_focus())
                .child(format!("Why deny {path}? {text}_"))
                .child(button(
                    t,
                    "peek-send",
                    "Deny",
                    act(Action::SubmitReason),
                    cx,
                ))
                .child(button(
                    t,
                    "peek-cancel",
                    "Cancel",
                    act(Action::CancelReason),
                    cx,
                ))
        });
        let right = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .children(
                state
                    .status
                    .clone()
                    .map(|s| div().px(Space::sm()).text_color(t.text_muted()).child(s)),
            )
            // Whatever is below: it owns the keyboard.
            .children(reason)
            .map(|el| {
                if pr_file {
                    return el.child(edits_diff::Pane(cx.entity()));
                }
                // The pull request's pane has its own; here they stay after the review is gone.
                let messages = &self.wiring.edits.messages;
                let el = el.children(comment_messages::render(messages, t, cx));
                let Some(review) = shown else {
                    let text = "Only the files a pull request changes are listed.";
                    return el.child(edits_diff::nothing("Pick a file", text, t));
                };
                let unlisted = loaded(state).and_then(|l| unlisted(review, l));
                el.children(compare_head(state, t, cx))
                    // Outside of the comparison, so that it does not scroll away.
                    .children(unlisted.map(|text| {
                        let line = div().flex_shrink_0().px(Space::md()).py(Space::sm());
                        line.text_color(t.diff_del()).child(text)
                    }))
                    .child(compare(state, t, cx))
            });
        page(rail, right.into_any_element())
    }

    /// The workspace's sidebar button. It never carries a status ring or dot.
    pub(super) fn render_peek_entry(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = self.theme;
        let tab = &self.wiring.tab;
        if !tab.listed {
            return None;
        }
        let shown = tab.shown();
        let open = cx.listener(|this, _, _, cx| this.open_peek(cx));
        let pending = Some(self.pending_number()).filter(|n| *n > 0);
        let entry = if compact {
            div()
                .id("peek-tab")
                .relative()
                .size(px(32.))
                .flex_shrink_0()
                .rounded(Radius::sm())
                .bg(if shown {
                    t.bg_card_active()
                } else {
                    t.bg_card()
                })
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(tip(t, "Code Peek".to_string()))
                .on_mouse_down(MouseButton::Left, open)
                .child(icons::code_peek(20., t))
                .children(pending.map(|n| {
                    div()
                        .absolute()
                        .bottom(px(0.))
                        .right(px(2.))
                        .text_size(px(9.))
                        .text_color(t.text_primary())
                        .child(n.to_string())
                }))
        } else {
            sidebar_card(t, shown)
                .id("peek-tab")
                .on_mouse_down(MouseButton::Left, open)
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(sidebar_tile(t).child(icons::code_peek(16., t)))
                        .child("Code Peek"),
                )
                .children(pending.map(|n| {
                    div()
                        .text_color(t.text_muted())
                        .child(format!("{n} pending"))
                }))
                .child(
                    div()
                        .id("peek-tab-close")
                        .px(px(3.))
                        .text_color(t.text_muted())
                        .cursor_pointer()
                        .tooltip(tip(t, "Close Code Peek".to_string()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_peek_tab(cx);
                            }),
                        )
                        .child(icons::icon(icons::CLOSE, 12., t.icon())),
                )
        };
        Some(entry.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use arvine_mux::review::ReviewFile;

    use super::super::code_peek_diff::FileView;
    use super::*;

    fn review(id: u64, paths: &[&str]) -> PendingReview {
        let file = |path: &&str| ReviewFile {
            path: (*path).into(),
        };
        PendingReview {
            id,
            ws_id: 1,
            pane_id: 2,
            cwd: "repo".into(),
            kind: ReviewKind::GitCommit,
            argv: vec!["git".into(), "commit".into()],
            files: paths.iter().map(file).collect(),
            snapshot: String::new(),
            verdicts: BTreeMap::new(),
        }
    }

    fn names() -> (String, String) {
        ("repo".into(), "tree".into())
    }

    fn diff(files: Vec<(&str, FileView)>) -> Loaded {
        let files = files.into_iter().map(|(path, view)| (path.into(), view));
        Loaded {
            files: files.collect(),
            partial: false,
        }
    }

    fn view(change: Change, counts: Option<(usize, usize)>) -> FileView {
        FileView::stub(change, counts)
    }

    #[test]
    fn every_entry_has_one_row_that_leads_back_to_its_exact_path() {
        let paths = [
            "src/a.rs",
            r"src\b.rs",
            r".\src\deep\c.rs",
            "a.rs",
            "a.rs",
            "(interactive)",
            "(no file list)",
            "old name.rs",
            "new name.rs",
            r#""dir/\303\251\t.txt""#,
            "",
        ];
        let review = review(1, &paths);
        let mut renamed = view(Change::Renamed, Some((0, 0)));
        renamed.from = Some("old name.rs".into());
        let loaded = diff(vec![
            ("new name.rs", renamed),
            ("old name.rs", view(Change::Deleted, None)),
        ]);
        for loaded in [None, Some(&loaded)] {
            let files = held_files(&review, loaded, &names());
            let rows = tree_rows(&files, &HashSet::new());
            let mut found: Vec<&str> = rows
                .iter()
                .filter_map(|row| match row.kind {
                    NodeKind::File(i) => Some(review.files[i].path.as_str()),
                    _ => None,
                })
                .collect();
            let mut want = paths.to_vec();
            found.sort_unstable();
            want.sort_unstable();
            assert_eq!(found, want);
            // Element ids are made of the keys, and one path is listed twice.
            let keys: HashSet<&str> = rows.iter().map(|r| r.key.as_str()).collect();
            assert_eq!(keys.len(), rows.len());
            // Both separators end up in one folder, and an escaped name is readable.
            assert_eq!(rows.iter().filter(|r| r.name == "src").count(), 1);
            assert!(rows.iter().any(|r| r.name == "é→   .txt"), "{rows:?}");
        }
    }

    #[test]
    fn status_and_counts_follow_the_loaded_diff() {
        let t = Theme::from_frosted(false);
        let mut renamed = view(Change::Renamed, Some((1, 2)));
        renamed.from = Some("was".into());
        let loaded = diff(vec![
            ("add", view(Change::Added, Some((3, 0)))),
            ("del", view(Change::Deleted, Some((0, 4)))),
            ("new", renamed),
            ("unsure", view(Change::Modified, None)),
        ]);
        let from = FileStatus::Renamed { from: "was".into() };
        for (path, status, counts) in [
            ("add", FileStatus::Added, Some((3, 0))),
            ("del", FileStatus::Deleted, Some((0, 4))),
            ("new", from, Some((1, 2))),
            ("unsure", FileStatus::Modified, None),
        ] {
            let file = held_file(path, Some(&loaded), &names());
            assert_eq!((&file.status, file.item.counts), (&status, counts));
            assert_eq!((file.added, file.removed), counts.unwrap_or_default());
            assert_eq!(held_look(&file, t), edits_rail::name_look(&status, t));
            assert!(held_letter(&file, t).is_some(), "{path}");
        }
        // Not loaded yet, failed, or missing from the diff.
        for (path, loaded) in [("del", None), ("gone", Some(&loaded))] {
            let file = held_file(path, loaded, &names());
            assert_eq!(held_look(&file, t), (t.list_text(), false), "{path}");
            assert!(held_letter(&file, t).is_none(), "{path}");
            assert_eq!(file.item.counts, None, "{path}");
        }
    }

    #[test]
    fn files_get_a_tool_line_and_only_those_with_lines_get_headers() {
        let interactive = || view(Change::Modified, None);
        let real = || view(Change::Modified, Some((1, 0)));
        let binary = || {
            let mut file = view(Change::Modified, None);
            file.binary = true;
            file
        };
        for (path, diff, want) in [
            ("a", None, Some(true)),
            ("a", Some(Err("failed".into())), Some(true)),
            ("a", Some(Ok(diff(vec![]))), Some(true)),
            ("a", Some(Ok(diff(vec![("a", real())]))), Some(true)),
            ("a", Some(Ok(diff(vec![("a", binary())]))), Some(false)),
            ("(interactive)", None, None),
            ("(no file list)", Some(Err("failed".into())), None),
            (
                "(interactive)",
                Some(Ok(diff(vec![("(interactive)", interactive())]))),
                None,
            ),
            // Files that really have that name.
            (
                "(interactive)",
                Some(Ok(diff(vec![("(interactive)", binary())]))),
                Some(false),
            ),
            (
                "(interactive)",
                Some(Ok(diff(vec![("(interactive)", real())]))),
                Some(true),
            ),
        ] {
            let state = CodePeekState {
                selected: Some(path.into()),
                diff,
                ..CodePeekState::default()
            };
            let lines = compared(&state).map(|(_, lines)| lines);
            assert_eq!(lines, want, "{path} {:?}", state.diff);
        }
        assert!(compared(&CodePeekState::default()).is_none());
    }

    fn section(path: &str, lines: &str) -> String {
        format!("diff --git a/{path} b/{path}\n{lines}")
    }

    #[test]
    fn changes_the_review_does_not_list_are_named() {
        let edit = "@@ -1 +1 @@\n-a\n+b\n";
        let rename = "diff --git a/o b/r\nrename from o\nrename to r\n";
        let quoted = "diff --git \"a/d/\\303\\251\" \"b/d/\\303\\251\"\n@@ -1 +1 @@\n-a\n+b\n";
        let slash = "diff --git \"a/d\\\\f\" \"b/d\\\\f\"\n@@ -1 +1 @@\n-a\n+b\n";
        let marks = "diff --git \"a/\\\"q\\\"\" \"b/\\\"q\\\"\"\n@@ -1 +1 @@\n-a\n+b\n";
        let bidi =
            "diff --git \"a/\\342\\200\\256x\" \"b/\\342\\200\\256x\"\n@@ -1 +1 @@\n-a\n+b\n";
        let kind = section("t", "deleted file mode 100644\n@@ -1 +0,0 @@\n-x\n")
            + &section("t", "new file mode 120000\n@@ -0,0 +1 @@\n+y\n");
        let gone = section("g", "deleted file mode 100644\n@@ -1 +0,0 @@\n-x\n");
        let module = section(
            "s",
            "index 1..2 160000\n@@ -1 +1 @@\n-Subproject commit 1\n",
        );
        let deep = section("d/f", edit);
        let many: String = (1..=7).map(|n| section(&format!("f{n}"), edit)).collect();
        let one = |name: &str| format!("1 changed file is not in this list: {name}");
        for (raw, listed, want) in [
            // Nothing is missing.
            (rename, &["r"][..], None),
            (rename, &["o", "r"], None),
            (gone.as_str(), &["g"], None),
            (module.as_str(), &["s"], None),
            (kind.as_str(), &["t"], None),
            (quoted, &["d/é"], None),
            (quoted, &[r#""d/\303\251""#], None),
            (marks, &[r#""q""#], None),
            (marks, &[r#""\"q\"""#], None),
            (slash, &[r"d\f"], None),
            (deep.as_str(), &[r"d\f"], None),
            (deep.as_str(), &["d/f", "also/this"], None),
            // Something is.
            (rename, &["o"], Some(one("r"))),
            (rename, &["x"], Some(one("o → r"))),
            (gone.as_str(), &["x"], Some(one("g"))),
            (module.as_str(), &["x"], Some(one("s"))),
            (kind.as_str(), &["x"], Some(one("t"))),
            (quoted, &["x"], Some(one("d/é"))),
            (bidi, &["x"], Some(one("⟨U+202E⟩x"))),
            // Here the backslash is part of a name.
            (deep.as_str(), &[r"d\f", "x/y"], Some(one("d/f"))),
            (deep.as_str(), &[r#""d\\f""#], Some(one("d/f"))),
            (slash, &["d/f"], Some(one(r"d\f"))),
            (deep.as_str(), &["(no file list)"], Some(one("d/f"))),
            (
                many.as_str(),
                &["f1"],
                Some("6 changed files are not in this list: f2, f3, f4, f5, f6 and 1 more".into()),
            ),
        ] {
            for partial in [false, true] {
                let loaded = Loaded::parsed(raw, partial);
                let got = unlisted(&review(1, listed), &loaded);
                assert_eq!(got, want, "{listed:?} {raw}");
            }
        }
    }

    #[test]
    fn an_interactive_commit_is_not_a_changed_file() {
        let stand_in = || ("(interactive)", view(Change::Modified, None));
        for listed in ["(interactive)", "(no file list)", "a"] {
            let loaded = diff(vec![stand_in()]);
            assert_eq!(unlisted(&review(1, &[listed]), &loaded), None, "{listed}");
        }
    }

    #[test]
    fn a_comment_stands_under_the_row_of_its_side_and_line_or_on_top() {
        let cell = |line, changed| {
            Some(Cell {
                line,
                text: String::new(),
                changed,
                cut: false,
            })
        };
        // A changed pair, an unchanged one with other numbers, a removed and an added line.
        let rows: Vec<Row> = vec![
            (cell(1, true), cell(1, true)),
            (cell(2, false), cell(3, false)),
            (cell(4, true), None),
            (None, cell(5, true)),
        ];
        let comment = |side, line, lost| Comment {
            side,
            line,
            quoted: String::new(),
            text: "c".into(),
            lost,
        };
        let old = |line| comment(Side::Old, line, false);
        let new = |line| comment(Side::New, line, false);
        type Under<'a> = [&'a [usize]; 4];
        let table: [(Vec<Comment>, &[usize], Under); 7] = [
            (vec![old(1)], &[], [&[0], &[], &[], &[]]),
            (vec![new(1)], &[], [&[0], &[], &[], &[]]),
            // Equal numbers on both sides: both under the one row, the old one first.
            (vec![old(1), new(1)], &[], [&[0, 1], &[], &[], &[]]),
            (vec![new(3), old(4), new(5)], &[], [&[], &[0], &[1], &[2]]),
            // The other side's number, and the old side of an unchanged line, are no row.
            (
                vec![old(2), new(2), old(5), new(4)],
                &[0, 1, 2, 3],
                [&[]; 4],
            ),
            // Hidden rows, and a line that changed although its number has a row.
            (
                vec![comment(Side::New, 1, true), new(5), new(900)],
                &[0, 2],
                [&[], &[], &[], &[1]],
            ),
            // Two on one line: the saved one and the input.
            (vec![new(5), new(5)], &[], [&[], &[], &[], &[0, 1]]),
        ];
        for (comments, top, under) in table {
            let shown: Vec<_> = comments.iter().map(|c| (c, None)).collect();
            let (got_top, got_under) = place(&rows, &shown);
            assert_eq!(got_top, top, "{comments:?}");
            assert_eq!(got_under, under, "{comments:?}");
            // Without rows every comment is on top.
            let all: Vec<usize> = (0..comments.len()).collect();
            assert_eq!(place(&[], &shown).0, all, "{comments:?}");
        }
        assert_eq!(place(&rows, &[]), (vec![], vec![]));
    }

    #[test]
    fn a_comparison_row_grows_with_its_text_with_and_without_comment_buttons() {
        let t = Theme::from_frosted(false);
        let cell = || {
            Some(Cell {
                line: 1,
                text: "long ".repeat(100),
                changed: true,
                cut: false,
            })
        };
        let button = |id| Some(div().id(id));
        let lines: [Row; 4] = [
            (cell(), cell()),
            (cell(), None),
            (None, cell()),
            (None, None),
        ];
        for cells in &lines {
            for buttons in [(None, None), (button("old"), button("new"))] {
                let mut drawn = row(t, cells, buttons);
                let style = drawn.style();
                assert_eq!(style.display, Some(gpui::Display::Flex), "{cells:?}");
                // Side by side, and as high as the taller side.
                assert_eq!(style.flex_direction, None, "{cells:?}");
                assert_eq!(style.size.height, None, "{cells:?}");
                assert_eq!(style.max_size.height, None, "{cells:?}");
            }
        }
    }

    #[test]
    fn a_held_file_counts_its_comments_in_the_tooltip() {
        for (count, want) in [
            (0, None),
            (1, Some("1 comment, sent with your verdict")),
            (2, Some("2 comments, sent with your verdict")),
        ] {
            assert_eq!(held_tip(count).as_deref(), want, "{count}");
        }
    }

    #[test]
    fn closed_folders_last_until_another_review_is_shown() {
        let (first, second) = (review(1, &["src/a"]), review(2, &["src/a"]));
        let mut folders = Folders::default();
        folders.show(&first);
        folders.toggle("src");
        folders.show(&first);
        assert!(folders.closed.contains("src"));
        folders.toggle("src");
        assert!(folders.closed.is_empty());
        folders.toggle("src");
        folders.show(&second);
        assert!(folders.closed.is_empty());
        folders.show(&first);
        assert!(folders.closed.is_empty());
    }

    #[test]
    fn a_directory_is_named_by_its_repository_and_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        for path in ["main/.git/worktrees/x", "main/sub", "linked/sub", "module"] {
            fs::create_dir_all(at(path)).unwrap();
        }
        let link = at("main/.git/worktrees/x");
        fs::write(at("linked/.git"), format!("gitdir: {}\n", link.display())).unwrap();
        fs::write(at("module/.git"), "gitdir: ../main/.git/modules/m\n").unwrap();
        for (path, repo, worktree) in [
            ("main", "main", "main"),
            ("main/sub", "main", "main"),
            ("main/sub/..", "main", "main"),
            ("linked/sub", "main", "linked"),
            ("module", "module", "module"),
        ] {
            assert_eq!(lineage(&at(path)), (repo.into(), worktree.into()), "{path}");
        }
    }
}
