//! The staging page of the Overview: staged and unstaged files, the diff of the chosen one,
//! and the buttons that stage, unstage or discard a file, a hunk or marked lines.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Instant;

use arvine_mux::file_tree::FileStatus;
use arvine_mux::stage::{FileDiff, LineKind, Part, Seen};
use arvine_mux::stage_list::{changed_files, Changed, ChangedFile, Kind};
use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{
    canvas, div, prelude::*, px, uniform_list, AnyElement, Context, Div, MouseButton,
    MouseDownEvent, PromptLevel, Stateful, Subscription, Window,
};

use super::code_peek_diff::visible;
use super::diff_view::{render_diff_line, DiffLineKind, ParsedDiffLine};
use super::edits_rail::{pill_look, status_letter};
use super::tooltips::tip;
use super::ArvineView;
use crate::refresh::{git_refresh_due, GIT_REFRESH_INTERVAL};
use crate::theme::{Radius, Space, Theme};

/// Longer diffs are not drawn; the whole file can still be moved.
const MAX_LINES: usize = 20_000;
/// How much of one line is drawn.
const MAX_COLS: usize = 1000;
const ROW_H: f32 = 24.0;
/// Rows of a file list before it scrolls.
const LIST_ROWS: usize = 6;
/// The heading of a file list.
const HEAD_H: f32 = 20.0;
/// Rows the diff keeps while a file is chosen.
const DIFF_ROWS: f32 = 4.0;
/// Characters of a path in a row, without and with its buttons.
// shortcut: counts characters, not drawn width; measure the text if the drawer can be resized.
const NAME: usize = 56;
const NAME_BESIDE_BUTTONS: usize = 36;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Staged,
    Unstaged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub side: Side,
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Stage,
    Unstage,
    Discard,
}

impl Act {
    fn label(self) -> &'static str {
        match self {
            Act::Stage => "Stage",
            Act::Unstage => "Unstage",
            Act::Discard => "Discard",
        }
    }
}

/// What a button was pressed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    File,
    Hunk(usize),
    Marked,
}

/// One action, with everything it needs as the user saw it.
#[derive(Debug, Clone)]
pub struct Job {
    pub number: u64,
    pub cwd: PathBuf,
    pub act: Act,
    pub path: String,
    pub part: Part,
    pub seen: Seen,
    /// What to ask first; only an action that loses work has one.
    pub question: Option<String>,
}

/// What one reading of the repository found.
pub struct Loaded {
    pub lists: Result<Changed, String>,
    pub choice: Option<Choice>,
    pub diff: Option<Result<FileDiff, String>>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Hold {
    #[default]
    Free,
    /// A question or an action is open: nothing is read.
    Acting,
    /// The action is done; the buttons wait for the new lists.
    Rereading,
}

/// Marked lines of one hunk.
#[derive(Default)]
struct Marks {
    hunk: usize,
    anchor: usize,
    lines: BTreeSet<usize>,
}

/// What the page knows. Every change that makes an answer on its way untrue raises "request".
#[derive(Default)]
pub struct Page {
    place: Option<(WorkspaceId, PathBuf)>,
    lists: Changed,
    /// Whether "lists" were read for this place.
    read: bool,
    error: Option<String>,
    choice: Option<Choice>,
    diff: Option<Result<FileDiff, String>>,
    marks: Marks,
    /// Why the last action was refused.
    note: Option<String>,
    request: u64,
    loading: bool,
    /// When the latest load started; none: read as soon as possible.
    last: Option<(WorkspaceId, Instant)>,
    hold: Hold,
}

impl Page {
    pub fn go(&mut self, place: Option<(WorkspaceId, PathBuf)>) {
        if self.place == place {
            return;
        }
        *self = Page {
            place,
            request: self.request + 1,
            ..Page::default()
        };
    }

    pub fn refresh(&mut self) {
        self.last = None;
    }

    fn drop_answers(&mut self) {
        self.request += 1;
        self.loading = false;
        self.last = None;
    }

    pub fn due(&self, focus: bool, now: Instant) -> bool {
        let tab = self.place.as_ref().map(|p| p.0);
        self.hold != Hold::Acting
            && (self.last.is_none() || !self.loading)
            && git_refresh_due(self.last, tab, focus, now)
    }

    /// The number of a new load, and what to load it from.
    pub fn start_load(&mut self, now: Instant) -> Option<(u64, PathBuf, Changed, Option<Choice>)> {
        let (tab, cwd) = self.place.clone()?;
        self.request += 1;
        self.loading = true;
        self.last = Some((tab, now));
        Some((self.request, cwd, self.lists.clone(), self.choice.clone()))
    }

    /// False: the answer is late and was thrown away.
    pub fn loaded(&mut self, number: u64, loaded: Loaded) -> bool {
        if number != self.request {
            return false;
        }
        let seen = |d: &Option<Result<FileDiff, String>>| {
            d.as_ref().and_then(|d| d.as_ref().ok()).map(|d| d.seen)
        };
        if self.choice != loaded.choice || seen(&self.diff) != seen(&loaded.diff) {
            self.marks = Marks::default();
        }
        (self.lists, self.error) = match loaded.lists {
            Ok(lists) => (lists, None),
            Err(why) => (Changed::default(), Some(why)),
        };
        self.choice = loaded.choice;
        self.diff = loaded.diff;
        self.read = true;
        self.loading = false;
        self.hold = Hold::Free;
        true
    }

    pub fn choose(&mut self, choice: Choice) {
        if self.hold == Hold::Acting || self.choice.as_ref() == Some(&choice) {
            return;
        }
        self.choice = Some(choice);
        self.diff = None;
        self.marks = Marks::default();
        self.note = None;
        self.drop_answers();
    }

    /// A click on a line marks it alone, or unmarks it; with Shift it marks the changed lines
    /// from the last click to this one.
    pub fn mark(&mut self, hunk: usize, line: usize, shift: bool) {
        let Some(Ok(diff)) = &self.diff else {
            return;
        };
        let Some(lines) = diff.hunks.get(hunk).map(|h| &h.lines) else {
            return;
        };
        let changed = |i: &usize| lines.get(*i).is_some_and(|l| l.kind != LineKind::Context);
        let marks = &mut self.marks;
        if shift && marks.hunk == hunk && !marks.lines.is_empty() {
            let range = marks.anchor.min(line)..=marks.anchor.max(line);
            marks.lines = range.filter(changed).collect();
        } else if changed(&line) {
            let only = marks.hunk == hunk && marks.lines.iter().eq([&line]);
            *marks = Marks {
                hunk,
                anchor: line,
                lines: BTreeSet::from([line]),
            };
            if only {
                marks.lines.clear();
            }
        }
    }

    fn file(&self) -> Option<&ChangedFile> {
        let choice = self.choice.as_ref()?;
        let list = side_of(&self.lists, choice.side);
        list.iter().find(|f| f.path == choice.path)
    }

    /// The job a button press asks for. None: the button is inert now.
    pub fn press(&mut self, act: Act, target: Target) -> Option<Job> {
        if self.hold != Hold::Free {
            return None;
        }
        let (_, cwd) = self.place.as_ref()?;
        let side = self.choice.as_ref()?.side;
        let file = self.file()?;
        let Some(Ok(diff)) = &self.diff else {
            return None;
        };
        if !offered(side, file.kind, target == Target::File).contains(&act)
            || (target != Target::File && unshown(diff).is_some())
        {
            return None;
        }
        let name = visible(&file.path);
        let (part, question) = match target {
            Target::File => (
                Part::File,
                match file.kind {
                    Kind::Untracked => format!("Delete the untracked file {name}?"),
                    Kind::Deleted => format!("Restore the deleted file {name}?"),
                    _ => format!("Discard all unstaged changes of {name}?"),
                },
            ),
            Target::Hunk(hunk) => {
                let lines = &diff.hunks.get(hunk)?.lines;
                let lost = lines.iter().filter(|l| l.kind != LineKind::Context);
                (
                    Part::Hunk(hunk),
                    format!("Discard {} changed lines of {name}?", lost.count()),
                )
            }
            Target::Marked => {
                let lines: Vec<usize> = self.marks.lines.iter().copied().collect();
                if lines.is_empty() {
                    return None;
                }
                let question = format!("Discard {} marked lines of {name}?", lines.len());
                let hunk = self.marks.hunk;
                (Part::Lines { hunk, lines }, question)
            }
        };
        let mut job = Job {
            number: 0,
            cwd: cwd.clone(),
            act,
            path: file.path.clone(),
            part,
            seen: diff.seen,
            question: (act == Act::Discard).then_some(question),
        };
        self.drop_answers();
        self.hold = Hold::Acting;
        self.note = None;
        job.number = self.request;
        Some(job)
    }

    /// Whether the job of this number still belongs to what the page shows.
    pub fn current(&self, number: u64) -> bool {
        self.hold == Hold::Acting && self.request == number
    }

    pub fn cancel(&mut self, number: u64) {
        if self.current(number) {
            self.hold = Hold::Free;
        }
    }

    pub fn acted(&mut self, number: u64, done: Result<(), String>) -> bool {
        if !self.current(number) {
            return false;
        }
        self.note = done.err();
        self.hold = Hold::Rereading;
        self.last = None;
        true
    }

    pub fn choice(&self) -> Option<&Choice> {
        self.choice.as_ref()
    }

    pub fn diff(&self) -> Option<&Result<FileDiff, String>> {
        self.diff.as_ref()
    }

    pub fn marks(&self) -> (usize, &BTreeSet<usize>) {
        (self.marks.hunk, &self.marks.lines)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }
}

fn side_of(lists: &Changed, side: Side) -> &[ChangedFile] {
    match side {
        Side::Staged => &lists.staged,
        Side::Unstaged => &lists.unstaged,
    }
}

/// The same file if it is still listed on its side, else the nearest one after or before it,
/// else the other list.
pub fn next_choice(old: &Changed, new: &Changed, choice: Option<&Choice>) -> Option<Choice> {
    let side = choice.map_or(Side::Unstaged, |c| c.side);
    let other = match side {
        Side::Staged => Side::Unstaged,
        Side::Unstaged => Side::Staged,
    };
    let list = side_of(new, side);
    let listed = |path: &str| list.iter().any(|f| f.path == path);
    let at = |side, file: &ChangedFile| Choice {
        side,
        path: file.path.clone(),
    };
    if let Some(choice) = choice {
        if listed(&choice.path) {
            return Some(choice.clone());
        }
        let before = side_of(old, side);
        let was = before.iter().position(|f| f.path == choice.path);
        let was = was.unwrap_or(0);
        let after = before.iter().skip(was + 1);
        let mut near = after.chain(before.iter().take(was).rev());
        if let Some(file) = near.find(|f| listed(&f.path)) {
            return Some(at(side, file));
        }
    }
    let first = list.first().map(|f| at(side, f));
    first.or_else(|| side_of(new, other).first().map(|f| at(other, f)))
}

/// The buttons of a file, or with "whole" false of a hunk or marked lines of it.
pub fn offered(side: Side, kind: Kind, whole: bool) -> &'static [Act] {
    match (side, kind) {
        (_, Kind::Conflicted) => &[],
        (Side::Staged, _) => &[Act::Unstage],
        // Git refuses to discard an intent-to-add file, and an untracked one only goes whole.
        (Side::Unstaged, Kind::Added) => &[Act::Stage],
        (Side::Unstaged, Kind::Untracked) if !whole => &[Act::Stage],
        (Side::Unstaged, _) => &[Act::Stage, Act::Discard],
    }
}

/// Reads both lists and the diff of the file then chosen. Starts git.
pub fn load(cwd: &Path, before: &Changed, choice: Option<Choice>) -> Loaded {
    // Git's reasons hold file names, which are untrusted text.
    let lists = changed_files(cwd).map_err(|why| visible(&why));
    let choice = match &lists {
        Ok(lists) => next_choice(before, lists, choice.as_ref()),
        Err(_) => choice,
    };
    let diff = choice
        .as_ref()
        .filter(|_| lists.is_ok())
        .map(|c| match c.side {
            Side::Staged => arvine_mux::stage::staged(cwd, &c.path),
            Side::Unstaged => arvine_mux::stage::unstaged(cwd, &c.path),
        });
    let diff = diff.map(|d| d.map_err(|why| visible(&why)));
    Loaded {
        lists,
        choice,
        diff,
    }
}

/// Does what a button asked for. Starts git.
pub fn run(job: &Job) -> Result<(), String> {
    let act = match job.act {
        Act::Stage => arvine_mux::stage::stage,
        Act::Unstage => arvine_mux::stage::unstage,
        Act::Discard => arvine_mux::stage::discard,
    };
    act(&job.cwd, &job.path, &job.part, job.seen).map_err(|why| visible(&why))
}

/// Why the lines of a diff are not drawn.
pub fn unshown(diff: &FileDiff) -> Option<String> {
    let lines: usize = diff.hunks.iter().map(|h| h.lines.len()).sum();
    if diff.binary {
        Some("Binary file".into())
    } else if lines > MAX_LINES {
        Some(format!("Too large to show: {lines} lines"))
    } else if let (true, Some(old)) = (diff.hunks.is_empty(), &diff.old_path) {
        Some(format!("Renamed from {}", visible(old)))
    } else {
        (diff.hunks.is_empty()).then(|| "No lines to show".into())
    }
}

pub fn cut_middle(text: &str, max: usize) -> String {
    let length = text.chars().count();
    if length <= max {
        return text.to_string();
    }
    let Some(kept) = max.checked_sub(1) else {
        return String::new();
    };
    let head: String = text.chars().take(kept / 2).collect();
    let tail: String = text.chars().skip(length - (kept - kept / 2)).collect();
    format!("{head}…{tail}")
}

/// The heights of the two file lists, headings included, and of the diff, in "room". The diff
/// keeps "diff_min": the lists give way first, equally, down to one row each. Below that the sum
/// is larger than the room and the page scrolls. "fixed" is what other blocks between the
/// lists and the diff take, their gaps included.
fn split(room: f32, rows: [usize; 2], diff_min: f32, fixed: f32) -> ([f32; 2], f32) {
    let list = |n: usize| HEAD_H + ROW_H * n as f32;
    let least = rows.map(|n| list(n.min(1)));
    let want = rows.map(|n| list(n.min(LIST_ROWS)) - list(n.min(1)));
    let room = room - 2.0 * Space::XS - fixed;
    let extra = (room - diff_min - least[0] - least[1]).max(0.0);
    let first = want[0].min((extra / 2.0).max(extra - want[1]));
    let lists = [least[0] + first, least[1] + want[1].min(extra - first)];
    (lists, (room - lists[0] - lists[1]).max(diff_min))
}

/// One row of the diff: a hunk's header, or with "line" one of its lines.
struct DiffRow {
    hunk: usize,
    line: Option<usize>,
    old: Option<u32>,
    new: Option<u32>,
}

fn rows(diff: &FileDiff) -> Vec<DiffRow> {
    let mut rows = Vec::new();
    for (hunk, h) in diff.hunks.iter().enumerate() {
        rows.push(DiffRow {
            hunk,
            line: None,
            old: None,
            new: None,
        });
        let (mut old, mut new) = (h.old_start as u32, h.new_start as u32);
        for (line, l) in h.lines.iter().enumerate() {
            let in_old = (l.kind != LineKind::Added).then_some(old);
            let in_new = (l.kind != LineKind::Removed).then_some(new);
            old += u32::from(in_old.is_some());
            new += u32::from(in_new.is_some());
            rows.push(DiffRow {
                hunk,
                line: Some(line),
                old: in_old,
                new: in_new,
            });
        }
    }
    rows
}

/// The page as a view of its own: it reads git from its render only, so never while hidden.
pub(super) struct StagePage {
    /// The switch: this page in place of the diff page.
    on: bool,
    theme: Theme,
    page: Page,
    focus_gained: bool,
    /// The height the last frame gave to the lists and the diff.
    room: f32,
    watch: Option<Subscription>,
}

impl StagePage {
    pub(super) fn new(theme: Theme) -> Self {
        Self {
            on: false,
            theme,
            page: Page::default(),
            focus_gained: false,
            room: 0.0,
            watch: None,
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some((number, cwd, before, choice)) = self.page.start_load(Instant::now()) else {
            return;
        };
        self.focus_gained = false;
        cx.spawn(async move |view, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { load(&cwd, &before, choice) })
                .await;
            let kept = view.update(cx, |this, cx| {
                let kept = this.page.loaded(number, loaded);
                if kept {
                    cx.notify();
                }
                kept
            });
            if kept.unwrap_or(false) {
                // Draws again when the lists are old; a hidden page is not drawn.
                cx.background_executor().timer(GIT_REFRESH_INTERVAL).await;
                let _ = view.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    fn act(&mut self, act: Act, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self.page.press(act, target) else {
            return;
        };
        cx.notify();
        let Some(question) = &job.question else {
            self.start(job, cx);
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            question,
            Some("This cannot be undone."),
            &["Cancel", "Discard"],
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            let yes = answer.await == Ok(1);
            let _ = view.update(cx, |this, cx| {
                if yes && this.page.current(job.number) {
                    this.start(job, cx);
                } else {
                    this.page.cancel(job.number);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start(&mut self, job: Job, cx: &mut Context<Self>) {
        let number = job.number;
        cx.spawn(async move |view, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { run(&job) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.page.acted(number, done) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn button(&self, act: Act, target: Target, cx: &mut Context<Self>) -> Stateful<Div> {
        pill_look(self.theme, act.label(), act.label(), false)
            .flex_shrink_0()
            .py(px(0.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.act(act, target, window, cx);
                }),
            )
    }

    fn file_row(&self, side: Side, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let file = side_of(&self.page.lists, side).get(at)?;
        let chosen = self
            .page
            .choice()
            .is_some_and(|c| c.side == side && c.path == file.path);
        let status = match file.kind {
            Kind::Added | Kind::Untracked => Some(FileStatus::Added),
            Kind::Modified | Kind::TypeChanged => Some(FileStatus::Modified),
            Kind::Deleted => Some(FileStatus::Deleted),
            Kind::Renamed => Some(FileStatus::Renamed {
                from: String::new(),
            }),
            Kind::Conflicted => None,
        };
        let letter = match &status {
            Some(status) => status_letter(status, t),
            None => div()
                .flex_shrink_0()
                .w(px(14.))
                .text_color(t.file_deleted())
                .child("!"),
        };
        let name = match &file.old_path {
            Some(old) => visible(&format!("{old} → {}", file.path)),
            None => visible(&file.path),
        };
        let max = if chosen { NAME_BESIDE_BUTTONS } else { NAME };
        let click = Choice {
            side,
            path: file.path.clone(),
        };
        let buttons = offered(side, file.kind, true).iter().filter(|_| chosen);
        let buttons: Vec<_> = buttons
            .map(|&act| self.button(act, Target::File, cx))
            .collect();
        let row = div()
            .id(("stage-file", at))
            .w_full()
            .h(px(ROW_H))
            .flex()
            .items_center()
            .gap(Space::xs())
            .px(Space::xs())
            .rounded(Radius::sm())
            .cursor_pointer()
            .when(chosen, |row| row.bg(t.bg_card_active()))
            .hover(move |s| s.bg(t.bg_card_active()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.page.choose(click.clone());
                    cx.notify();
                }),
            )
            .child(letter)
            .child(
                div()
                    .id("stage-name")
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(t.text_primary())
                    .tooltip(tip(t, name.clone()))
                    .child(cut_middle(&name, max)),
            )
            .children(buttons);
        Some(row.into_any_element())
    }

    fn file_list(&self, side: Side, height: f32, cx: &mut Context<Self>) -> Div {
        let (title, id, total) = match side {
            Side::Staged => ("Staged", "stage-staged", self.page.lists.staged_total),
            Side::Unstaged => ("Unstaged", "stage-unstaged", self.page.lists.unstaged_total),
        };
        let count = side_of(&self.page.lists, side).len();
        let heading = if total > count {
            format!("{title} {total} (first {count})")
        } else {
            format!("{title} {total}")
        };
        let draw = cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
            range
                .filter_map(|at| this.file_row(side, at, cx))
                .collect::<Vec<_>>()
        });
        div()
            .flex_shrink_0()
            .h(px(height))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .h(px(HEAD_H))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(self.theme.text_muted())
                    .child(heading),
            )
            .child(uniform_list(id, count, draw).h(px(height - HEAD_H)))
    }

    fn diff_row(&self, at: usize, row: &DiffRow, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let Some(Ok(diff)) = self.page.diff() else {
            return None;
        };
        let hunk = diff.hunks.get(row.hunk)?;
        let base = div()
            .id(("stage-line", at))
            .w_full()
            .h(px(ROW_H))
            .flex()
            .items_center()
            .overflow_hidden();
        let Some(line) = row.line else {
            let (side, kind) = (self.page.choice()?.side, self.page.file()?.kind);
            let at = format!("@@ -{} +{} @@", hunk.old_start, hunk.new_start);
            let buttons: Vec<_> = offered(side, kind, false)
                .iter()
                .map(|&act| self.button(act, Target::Hunk(row.hunk), cx))
                .collect();
            let header = base
                .gap(Space::xs())
                .px(Space::xs())
                .bg(t.bg_header())
                .child(div().flex_1().text_color(t.diff_hunk()).child(at))
                .children(buttons);
            return Some(header.into_any_element());
        };
        let (index, hunk_at) = (line, row.hunk);
        let line = hunk.lines.get(line)?;
        let text: String = line.text.chars().take(MAX_COLS).collect();
        let parsed = ParsedDiffLine {
            kind: match line.kind {
                LineKind::Context => DiffLineKind::Context,
                LineKind::Added => DiffLineKind::Added,
                LineKind::Removed => DiffLineKind::Removed,
            },
            old_line: row.old,
            new_line: row.new,
            text: visible(&text),
        };
        let (marked_hunk, marks) = self.page.marks();
        let marked = marked_hunk == hunk_at && marks.contains(&index);
        let edge = if marked {
            t.icon()
        } else {
            gpui::transparent_black().into()
        };
        let row = base
            .border_l_2()
            .border_color(edge)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.page.mark(hunk_at, index, event.modifiers.shift);
                    cx.notify();
                }),
            )
            .child(render_diff_line(t, parsed, false));
        Some(row.into_any_element())
    }

    fn diff_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let note = |text: String| {
            div()
                .text_color(self.theme.text_muted())
                .child(text)
                .into_any_element()
        };
        let diff = match self.page.diff() {
            Some(Ok(diff)) => diff,
            Some(Err(why)) => return note(why.clone()),
            None if self.page.choice().is_some() => return note("Reading...".into()),
            None => return note("No changes".into()),
        };
        if let Some(why) = unshown(diff) {
            return note(why);
        }
        let count = rows(diff).len();
        let draw = cx.processor(|this: &mut Self, range: Range<usize>, _, cx| {
            let Some(Ok(diff)) = this.page.diff() else {
                return Vec::new();
            };
            let rows = rows(diff);
            let shown = rows.iter().enumerate().skip(range.start).take(range.len());
            shown
                .filter_map(|(at, row)| this.diff_row(at, row, cx))
                .collect::<Vec<_>>()
        });
        uniform_list("stage-diff", count, draw)
            .flex_1()
            .min_h(px(0.))
            .into_any_element()
    }

    /// The buttons for the marked lines.
    fn marked_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.page.marks().1.len();
        let (side, kind) = (self.page.choice()?.side, self.page.file()?.kind);
        let buttons: Vec<_> = offered(side, kind, false)
            .iter()
            .map(|&act| self.button(act, Target::Marked, cx))
            .collect();
        let bar = div()
            .flex_shrink_0()
            .h(px(ROW_H))
            .flex()
            .items_center()
            .gap(Space::xs())
            .child(div().flex_1().child(format!("{count} marked")))
            .children(buttons);
        (count > 0).then_some(bar)
    }
}

impl Render for StagePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.watch.is_none() {
            self.watch = Some(cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.focus_gained = true;
                    cx.notify();
                }
            }));
        }
        if self.page.due(self.focus_gained, Instant::now()) {
            self.read(cx);
        }
        let t = self.theme;
        let page = div()
            .id("stage-page")
            .overflow_y_scroll()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap(Space::xs())
            .p(Space::sm())
            .text_color(t.text_primary());
        let line = |text: &str| {
            div()
                .flex_shrink_0()
                .text_color(t.diff_del())
                .child(text.to_string())
        };
        if let Some(why) = self.page.error() {
            return page.child(line(why));
        }
        if !self.page.read {
            return page.child("Reading...");
        }
        let bar = self.marked_bar(cx);
        let rows = [Side::Staged, Side::Unstaged].map(|side| side_of(&self.page.lists, side).len());
        let diff_min = ROW_H * self.page.choice().map_or(1.0, |_| DIFF_ROWS);
        let fixed = bar.as_ref().map_or(0.0, |_| ROW_H + Space::XS);
        let ([staged, unstaged], diff) = split(self.room, rows, diff_min, fixed);
        // The least height of the area below: what it takes with no room at all.
        let (least, least_diff) = split(0.0, rows, diff_min, fixed);
        let minimum = least[0] + least[1] + least_diff + fixed + 2.0 * Space::XS;
        // Its own height does not depend on what is in it, so one more frame settles it.
        let view = cx.entity();
        let probe = canvas(
            move |bounds, window, cx| {
                let room = f32::from(bounds.size.height);
                view.update(cx, |this, _| {
                    if this.room != room {
                        this.room = room;
                        window.request_animation_frame();
                    }
                });
            },
            |_, _, _, _| (),
        );
        let area = div()
            .relative()
            .flex_1()
            .min_h(px(minimum))
            .flex()
            .flex_col()
            .gap(Space::xs())
            .overflow_hidden()
            .child(probe.absolute().size_full())
            .child(self.file_list(Side::Staged, staged, cx))
            .child(self.file_list(Side::Unstaged, unstaged, cx))
            .children(bar)
            .child(
                div()
                    .flex_shrink_0()
                    .h(px(diff))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(self.diff_area(cx)),
            );
        page.children(self.page.note().map(line)).child(area)
    }
}

impl ArvineView {
    /// The diff page under the switch "All changes / Staging"; "all" draws today's page.
    pub(super) fn with_stage_switch(
        &self,
        active_ws: Option<&Workspace>,
        cx: &mut Context<Self>,
        all: impl FnOnce(&mut Context<Self>) -> AnyElement,
    ) -> AnyElement {
        let (t, on) = (self.theme, self.stage.read(cx).on);
        let pill = |id, label: &'static str, stage: bool, cx: &mut Context<Self>| {
            pill_look(t, id, label, on == stage).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.stage.update(cx, |view, _| {
                        view.on = stage;
                        view.page.refresh();
                    });
                    cx.notify();
                }),
            )
        };
        let switch = div()
            .flex_shrink_0()
            .flex()
            .gap(Space::xs())
            .px(Space::sm())
            .pt(Space::xs())
            .child(pill("stage-off", "All changes", false, cx))
            .child(pill("stage-on", "Staging", true, cx));
        let body = if on {
            let place = active_ws.map(|w| (w.id, w.cwd.clone()));
            self.stage.update(cx, |view, _| {
                view.theme = t;
                view.page.go(place);
            });
            self.stage.clone().into_any_element()
        } else {
            all(cx)
        };
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(switch)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn put(dir: &Path, name: &str, text: &str) {
        std::fs::write(dir.join(name), text).expect("write");
    }

    fn got(dir: &Path, name: &str) -> String {
        std::fs::read_to_string(dir.join(name)).expect("read")
    }

    /// Lines 1 to 30, with the named ones changed.
    fn numbered(changed: &[usize]) -> String {
        let line = |i| match changed.contains(&i) {
            true => format!("new {i}\n"),
            false => format!("{i}\n"),
        };
        (1..=30).map(line).collect()
    }

    /// "a" has changes in two places, "b" and "c" one each, "d" is untracked.
    fn repo() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        git(dir, &["init", "-q"]);
        git(dir, &["config", "core.autocrlf", "false"]);
        for name in ["a", "b", "c"] {
            put(dir, name, &numbered(&[]));
        }
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "base"]);
        put(dir, "a", &numbered(&[2, 4, 20]));
        put(dir, "b", &numbered(&[5]));
        put(dir, "c", &numbered(&[6]));
        put(dir, "d", "one\ntwo\n");
        tmp
    }

    fn read(page: &mut Page) {
        let (number, cwd, before, choice) = page.start_load(Instant::now()).expect("a place");
        assert!(page.loaded(number, load(&cwd, &before, choice)));
    }

    fn open(dir: &Path) -> Page {
        let mut page = Page::default();
        page.go(Some((1, dir.to_path_buf())));
        read(&mut page);
        page
    }

    fn choice(side: Side, path: &str) -> Choice {
        Choice {
            side,
            path: path.into(),
        }
    }

    fn pick(page: &mut Page, side: Side, path: &str) {
        page.choose(choice(side, path));
        read(page);
    }

    fn act(page: &mut Page, act: Act, target: Target) -> Result<(), String> {
        let job = page.press(act, target).expect("offered");
        let done = run(&job);
        assert!(page.acted(job.number, done.clone()));
        read(page);
        done
    }

    fn lists(staged: &[&str], unstaged: &[&str]) -> Changed {
        let files = |names: &[&str]| {
            let file = |n: &&str| ChangedFile {
                path: n.to_string(),
                old_path: None,
                kind: Kind::Modified,
            };
            names.iter().map(file).collect::<Vec<_>>()
        };
        Changed {
            staged: files(staged),
            unstaged: files(unstaged),
            staged_total: staged.len(),
            unstaged_total: unstaged.len(),
        }
    }

    #[test]
    fn the_choice_stays_or_goes_to_its_neighbour() {
        use Side::{Staged as S, Unstaged as U};
        let old = lists(&["s"], &["a", "b", "c"]);
        type Case<'a> = (
            Option<(Side, &'a str)>,
            &'a [&'a str],
            &'a [&'a str],
            Option<(Side, &'a str)>,
        );
        let cases: [Case; 10] = [
            (None, &["s"], &["a"], Some((U, "a"))),
            (None, &["s"], &[], Some((S, "s"))),
            (None, &[], &[], None),
            (Some((U, "b")), &["s"], &["a", "b", "c"], Some((U, "b"))),
            (Some((U, "b")), &["b"], &["a", "c"], Some((U, "c"))),
            (Some((U, "c")), &["c"], &["a", "b"], Some((U, "b"))),
            (Some((U, "a")), &[], &["c"], Some((U, "c"))),
            (Some((U, "a")), &["a", "s"], &[], Some((S, "a"))),
            (Some((S, "s")), &[], &["s"], Some((U, "s"))),
            (Some((U, "a")), &[], &[], None),
        ];
        for (before, staged, unstaged, want) in cases {
            let to = |c: Option<(Side, &str)>| c.map(|(side, path)| choice(side, path));
            let new = lists(staged, unstaged);
            let next = next_choice(&old, &new, to(before).as_ref());
            assert_eq!(next, to(want), "{before:?} {staged:?} {unstaged:?}");
        }
    }

    #[test]
    fn what_each_row_offers() {
        use Act::{Discard, Stage, Unstage};
        use Kind::*;
        for kind in [Added, Deleted, Modified, Renamed, TypeChanged, Untracked] {
            for whole in [true, false] {
                assert_eq!(offered(Side::Staged, kind, whole), [Unstage]);
                let want: &[Act] = match (kind, whole) {
                    (Added, _) | (Untracked, false) => &[Stage],
                    _ => &[Stage, Discard],
                };
                assert_eq!(
                    offered(Side::Unstaged, kind, whole),
                    want,
                    "{kind:?} {whole}"
                );
            }
        }
        for side in [Side::Staged, Side::Unstaged] {
            assert!(offered(side, Conflicted, true).is_empty());
        }
    }

    #[test]
    fn marks_take_changed_lines_of_one_hunk() {
        let tmp = repo();
        let mut page = open(tmp.path());
        // Hunk 0 is "1 -2 +new2 3 -4 +new4 5 6 7": changed at 1, 2, 4 and 5.
        type Click = (usize, usize, bool);
        type Marking = (&'static [Click], usize, &'static [usize]);
        let cases: [Marking; 9] = [
            (&[(0, 1, false)], 0, &[1]),
            (&[(0, 1, false), (0, 1, false)], 0, &[]),
            (&[(0, 1, false), (0, 5, true)], 0, &[1, 2, 4, 5]),
            (&[(0, 5, false), (0, 0, true)], 0, &[1, 2, 4, 5]),
            (&[(0, 4, false), (0, 6, true)], 0, &[4, 5]),
            (&[(0, 0, false)], 0, &[]),
            (&[(0, 3, true)], 0, &[]),
            (&[(0, 1, false), (1, 3, true)], 1, &[3]),
            (&[(0, 1, false), (7, 1, false), (0, 99, false)], 0, &[1]),
        ];
        for (clicks, hunk, lines) in cases {
            pick(&mut page, Side::Unstaged, "b");
            pick(&mut page, Side::Unstaged, "a");
            for &(h, l, shift) in clicks {
                page.mark(h, l, shift);
            }
            let (got_hunk, got) = page.marks();
            let got: Vec<usize> = got.iter().copied().collect();
            assert_eq!(got, lines, "{clicks:?}");
            if !lines.is_empty() {
                assert_eq!(got_hunk, hunk, "{clicks:?}");
            }
        }
        page.mark(0, 2, false);
        read(&mut page);
        assert_eq!(page.marks().1.len(), 1, "an unchanged diff keeps the marks");
        put(tmp.path(), "a", &numbered(&[2, 4]));
        read(&mut page);
        assert!(page.marks().1.is_empty(), "a changed diff drops them");
    }

    #[test]
    fn late_answers_are_thrown_away() {
        let (one, two) = (repo(), repo());
        let at = |id, dir: &tempfile::TempDir| Some((id, dir.path().to_path_buf()));
        type Change = Box<dyn Fn(&mut Page)>;
        type Named = (&'static str, Change);
        let changes: [Named; 4] = [
            (
                "tab",
                Box::new(move |p| p.go(Some((2, PathBuf::from("x"))))),
            ),
            ("folder", Box::new(|p| p.go(Some((1, PathBuf::from("y")))))),
            (
                "choice",
                Box::new(|p| p.choose(choice(Side::Unstaged, "c"))),
            ),
            (
                "newer load",
                Box::new(|p| drop(p.start_load(Instant::now()))),
            ),
        ];
        for (what, change) in changes {
            let mut page = Page::default();
            page.go(at(1, &one));
            let (number, cwd, before, choice) = page.start_load(Instant::now()).expect("place");
            change(&mut page);
            assert!(!page.loaded(number, load(&cwd, &before, choice)), "{what}");
            assert!(page.diff().is_none(), "{what}");
        }
        // There and back again.
        let mut page = Page::default();
        page.go(at(1, &one));
        let (number, cwd, before, chosen) = page.start_load(Instant::now()).expect("place");
        page.go(at(2, &two));
        page.go(at(1, &one));
        assert!(!page.loaded(number, load(&cwd, &before, chosen)));
    }

    #[test]
    fn a_second_click_does_nothing_until_the_page_is_read_again() {
        let tmp = repo();
        let mut page = open(tmp.path());
        let job = page.press(Act::Stage, Target::File).expect("first click");
        let inert = |page: &mut Page| {
            assert!(page.press(Act::Stage, Target::File).is_none());
            assert!(page.press(Act::Discard, Target::Hunk(0)).is_none());
        };
        inert(&mut page);
        page.choose(choice(Side::Unstaged, "c"));
        assert_eq!(page.choice(), Some(&choice(Side::Unstaged, "a")));
        assert!(
            !page.due(true, Instant::now()),
            "nothing is read while acting"
        );
        assert!(page.acted(job.number, run(&job)));
        inert(&mut page);
        assert!(page.due(false, Instant::now()));
        read(&mut page);
        assert!(page.press(Act::Stage, Target::File).is_some());
    }

    #[test]
    fn only_discard_asks_and_a_late_yes_is_dropped() {
        let tmp = repo();
        let dir = tmp.path();
        let mut page = open(dir);
        page.mark(0, 1, false);
        page.mark(0, 2, true);
        let cases = [
            (Target::File, "all"),
            (Target::Hunk(1), "2 changed lines"),
            (Target::Marked, "2 marked lines"),
        ];
        for (target, lost) in cases {
            let job = page.press(Act::Discard, target).expect("offered");
            let question = job.question.clone().expect("asks");
            assert!(
                question.contains(lost) && question.contains(" a"),
                "{question}"
            );
            page.cancel(job.number);
            read(&mut page);
            page.mark(0, 1, false);
            page.mark(0, 1, false);
            page.mark(0, 1, false);
            page.mark(0, 2, true);
        }
        assert_eq!(got(dir, "a"), numbered(&[2, 4, 20]));
        let job = page.press(Act::Stage, Target::File).expect("offered");
        assert_eq!(job.question, None);
        page.cancel(job.number);
        read(&mut page);
        let job = page.press(Act::Discard, Target::File).expect("offered");
        page.go(Some((2, dir.to_path_buf())));
        assert!(!page.current(job.number));
        pick(&mut page, Side::Unstaged, "d");
        let job = page.press(Act::Discard, Target::File).expect("offered");
        assert!(job.question.is_some_and(|q| q.starts_with("Delete")));
        assert!(page.press(Act::Discard, Target::Hunk(0)).is_none());
    }

    #[test]
    fn stage_unstage_and_discard_in_a_real_repository() {
        let tmp = repo();
        let dir = tmp.path();
        let index = |path: &str| {
            let diff = arvine_mux::stage::staged(dir, path).expect("staged");
            let lines = diff.hunks.iter().flat_map(|h| &h.lines);
            let added = lines.filter(|l| l.kind == LineKind::Added);
            added.map(|l| l.text.clone()).collect::<Vec<_>>()
        };
        let mut page = open(dir);
        page.mark(0, 2, false);
        act(&mut page, Act::Stage, Target::Marked).expect("lines");
        assert_eq!(index("a"), ["new 2"]);
        act(&mut page, Act::Stage, Target::Hunk(1)).expect("hunk");
        assert_eq!(index("a"), ["new 2", "new 20"]);
        act(&mut page, Act::Stage, Target::File).expect("file");
        assert_eq!(index("a"), ["new 2", "new 4", "new 20"]);
        assert_eq!(
            page.choice(),
            Some(&choice(Side::Unstaged, "b")),
            "the neighbour"
        );

        pick(&mut page, Side::Staged, "a");
        act(&mut page, Act::Unstage, Target::Hunk(1)).expect("hunk");
        assert_eq!(index("a"), ["new 2", "new 4"]);
        act(&mut page, Act::Unstage, Target::File).expect("file");
        assert!(index("a").is_empty());

        pick(&mut page, Side::Unstaged, "a");
        page.mark(0, 1, false);
        page.mark(0, 2, true);
        act(&mut page, Act::Discard, Target::Marked).expect("lines");
        assert_eq!(got(dir, "a"), numbered(&[4, 20]));
        act(&mut page, Act::Discard, Target::Hunk(1)).expect("hunk");
        assert_eq!(got(dir, "a"), numbered(&[4]));

        // The file changes after it was shown.
        put(dir, "a", &numbered(&[4, 9]));
        assert!(act(&mut page, Act::Discard, Target::File).is_err());
        assert!(page.note().is_some());
        assert_eq!(got(dir, "a"), numbered(&[4, 9]));
        act(&mut page, Act::Discard, Target::File).expect("file");
        assert_eq!(got(dir, "a"), numbered(&[]));
        assert_eq!(page.note(), None);
        pick(&mut page, Side::Unstaged, "d");
        act(&mut page, Act::Discard, Target::File).expect("untracked");
        assert!(!dir.join("d").exists());
    }

    #[test]
    fn when_the_page_reads_again() {
        let now = Instant::now();
        let later = |s| now + std::time::Duration::from_secs(s);
        let mut page = Page::default();
        assert!(!page.due(true, now), "no tab");
        page.go(Some((1, PathBuf::from("x"))));
        assert!(page.due(false, now));
        let (number, ..) = page.start_load(now).expect("place");
        assert!(!page.due(true, later(60)), "one load at a time");
        let failed = Loaded {
            lists: Err("no repository".into()),
            choice: None,
            diff: None,
        };
        assert!(page.loaded(number, failed));
        assert_eq!(page.error(), Some("no repository"));
        for (focus, seconds, want) in [(false, 1, false), (true, 1, true), (false, 30, true)] {
            assert_eq!(page.due(focus, later(seconds)), want, "{focus} {seconds}");
        }
        page.go(Some((1, PathBuf::from("y"))));
        assert!(page.due(false, now), "another folder");
    }

    #[test]
    fn files_that_cannot_be_shown_say_why() {
        let tmp = repo();
        let dir = tmp.path();
        std::fs::write(dir.join("bin"), [0u8, 1, 2]).expect("write");
        put(dir, "big", &"x\n".repeat(MAX_LINES + 1));
        put(dir, "fits", &"x\n".repeat(MAX_LINES));
        put(dir, "empty", "");
        let mut page = open(dir);
        for (path, shown) in [
            ("bin", false),
            ("big", false),
            ("fits", true),
            ("empty", false),
            ("a", true),
        ] {
            pick(&mut page, Side::Unstaged, path);
            let diff = page.diff().and_then(|d| d.as_ref().ok()).expect(path);
            assert_eq!(unshown(diff).is_none(), shown, "{path}");
            if !shown {
                assert!(page.press(Act::Stage, Target::Hunk(0)).is_none(), "{path}");
            }
        }
        pick(&mut page, Side::Unstaged, "big");
        act(&mut page, Act::Stage, Target::File).expect("the whole file still moves");
    }

    #[test]
    fn heights_give_the_diff_its_rows_and_shrink_the_lists_first() {
        // Room, rows of both lists, least diff, fixed blocks; then both lists and the diff.
        for (room, rows, diff_min, fixed, lists, diff) in [
            (0.0, [6, 6], 96.0, 0.0, [44.0, 44.0], 96.0),
            (192.0, [6, 6], 96.0, 0.0, [44.0, 44.0], 96.0),
            (193.0, [6, 6], 96.0, 0.0, [44.5, 44.5], 96.0),
            (292.0, [6, 6], 96.0, 0.0, [94.0, 94.0], 96.0),
            (392.0, [6, 6], 96.0, 0.0, [144.0, 144.0], 96.0),
            (432.0, [6, 6], 96.0, 0.0, [164.0, 164.0], 96.0),
            (1000.0, [6, 6], 96.0, 0.0, [164.0, 164.0], 664.0),
            (432.0, [500, 500], 96.0, 0.0, [164.0, 164.0], 96.0),
            (0.0, [0, 0], 96.0, 0.0, [20.0, 20.0], 96.0),
            (500.0, [0, 0], 96.0, 0.0, [20.0, 20.0], 356.0 + 96.0),
            (300.0, [1, 6], 96.0, 0.0, [44.0, 152.0], 96.0),
            (300.0, [6, 1], 96.0, 0.0, [152.0, 44.0], 96.0),
            (150.0, [0, 3], 96.0, 0.0, [20.0, 44.0], 96.0),
            (180.0, [0, 3], 96.0, 0.0, [20.0, 56.0], 96.0),
            (320.0, [3, 6], 96.0, 0.0, [92.0, 124.0], 96.0),
            (420.0, [6, 6], 96.0, 28.0, [144.0, 144.0], 96.0),
            (492.0, [6, 6], 96.0, 60.0, [164.0, 164.0], 96.0),
            (360.0, [6, 6], 24.0, 0.0, [164.0, 164.0], 24.0),
            (-50.0, [1, 1], 96.0, 0.0, [44.0, 44.0], 96.0),
            (f32::NAN, [1, 1], 96.0, 0.0, [44.0, 44.0], 96.0),
        ] {
            let got = split(room, rows, diff_min, fixed);
            assert_eq!(got, (lists, diff), "{room} {rows:?} {diff_min} {fixed}");
        }
    }

    #[test]
    fn heights_fill_the_room_and_never_shrink_as_it_grows() {
        let counts = [0, 1, 3, 6, usize::MAX];
        let mut ran = 0;
        for rows in counts.iter().flat_map(|&a| counts.map(|b| [a, b])) {
            let least = rows.map(|n| if n == 0 { 20.0 } else { 44.0 });
            let natural = rows.map(|n| 20.0 + 24.0 * n.min(6) as f32);
            for (diff_min, fixed) in [(24.0, 0.0), (96.0, 0.0), (96.0, 28.0), (96.0, 60.0)] {
                let minimum = least[0] + least[1] + 8.0 + fixed + diff_min;
                let mut before = ([0.0f32; 2], 0.0f32);
                for room in 0..2000 {
                    let room = room as f32;
                    let (lists, diff) = split(room, rows, diff_min, fixed);
                    let at = format!("{room} {rows:?} {diff_min} {fixed}");
                    let used = lists[0] + lists[1] + diff + 8.0 + fixed;
                    assert!((used - room.max(minimum)).abs() < 0.01, "{at}: {used}");
                    let both = lists.iter().zip(before.0).zip(least.iter().zip(&natural));
                    for ((&now, was), (&low, &high)) in both {
                        assert!(now >= low && now <= high && now >= was, "{at}");
                    }
                    assert_eq!(
                        lists,
                        shared_by_hand(room - 8.0 - fixed - diff_min, rows),
                        "{at}"
                    );
                    ran += 1;
                    assert!(diff >= diff_min && diff >= before.1, "{at}");
                    assert!(diff == diff_min || lists == natural, "{at}");
                    before = (lists, diff);
                }
            }
        }
        assert_eq!(ran, 5 * 5 * 4 * 2000);
    }

    /// The same sharing done the slow way: half a pixel to the list that has got less.
    fn shared_by_hand(room: f32, rows: [usize; 2]) -> [f32; 2] {
        let natural = rows.map(|n| 20.0 + 24.0 * n.min(6) as f32);
        let least = rows.map(|n| if n == 0 { 20.0 } else { 44.0 });
        let [mut a, mut b] = least;
        let mut left = room - a - b;
        while left >= 0.5 && (a < natural[0] || b < natural[1]) {
            if a < natural[0] && (b >= natural[1] || a - least[0] <= b - least[1]) {
                a += 0.5;
            } else {
                b += 0.5;
            }
            left -= 0.5;
        }
        [a, b]
    }

    #[test]
    fn names_are_cut_in_the_middle() {
        let cases = [
            ("short", 8, "short"),
            ("exactly8", 8, "exactly8"),
            ("src/very/long/name.rs", 9, "src/…e.rs"),
            ("äöüäöüäöü", 5, "äö…öü"),
            ("abc", 1, "…"),
            ("abc", 0, ""),
        ];
        for (text, max, want) in cases {
            assert_eq!(cut_middle(text, max), want);
        }
    }

    #[test]
    fn rows_number_both_sides() {
        let tmp = repo();
        let page = open(tmp.path());
        let diff = page.diff().and_then(|d| d.as_ref().ok()).expect("diff");
        let rows = rows(diff);
        let lines: usize = diff.hunks.iter().map(|h| h.lines.len()).sum();
        assert_eq!(rows.len(), diff.hunks.len() + lines);
        assert_eq!(rows[0].line, None);
        let numbers: Vec<_> = rows[1..4].iter().map(|r| (r.old, r.new)).collect();
        assert_eq!(
            numbers,
            [(Some(1), Some(1)), (Some(2), None), (None, Some(2))]
        );
    }
}
