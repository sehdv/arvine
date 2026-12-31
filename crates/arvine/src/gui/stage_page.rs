//! The staging page of the Overview: staged and unstaged files, the diff of the chosen one,
//! and the buttons that stage, unstage or discard a file, a hunk or marked lines.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Instant;

use arvine_mux::commit::Committed;
use arvine_mux::file_tree::FileStatus;
use arvine_mux::stage::{FileDiff, LineKind, Part, Seen};
use arvine_mux::stage_list::{changed_files, Changed, ChangedFile, Kind};
use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{
    canvas, div, prelude::*, px, uniform_list, AnyElement, Context, Div, Entity, MouseButton,
    MouseDownEvent, PromptLevel, ScrollHandle, Stateful, Subscription, Window,
};

use super::code_peek_diff::visible;
use super::diff_view::{render_diff_line, DiffLineKind, ParsedDiffLine};
use super::edits_rail::{pill_look, status_letter};
use super::stage_commit::{Messages, Sent};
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

pub mod undo;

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
    /// The last commit or discard, while it can be taken back.
    undo: Option<undo::Offer>,
    request: u64,
    loading: bool,
    /// When the latest load started; none: read as soon as possible.
    last: Option<(WorkspaceId, Instant)>,
    hold: Hold,
    /// The commit messages; unlike the rest they stay when the tab or folder changes.
    pub messages: Messages,
}

impl Page {
    pub fn go(&mut self, place: Option<(WorkspaceId, PathBuf)>) {
        if self.place == place {
            return;
        }
        *self = Page {
            place,
            request: self.request + 1,
            messages: std::mem::take(&mut self.messages),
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

    /// Whether the stage, unstage and discard buttons work now.
    fn ready(&self) -> bool {
        self.hold == Hold::Free && !self.committing() && matches!(self.diff, Some(Ok(_)))
    }

    /// The job a button press asks for. None: the button is inert now.
    pub fn press(&mut self, act: Act, target: Target) -> Option<Job> {
        if !self.ready() {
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
        self.undo = None;
        self.hold = Hold::Rereading;
        self.last = None;
        true
    }

    pub fn tab(&self) -> Option<WorkspaceId> {
        self.place.as_ref().map(|p| p.0)
    }

    pub fn committing(&self) -> bool {
        let place = self.place.as_ref();
        place.is_some_and(|(tab, cwd)| self.messages.busy(*tab, cwd))
    }

    /// Whether the Commit button works now.
    pub fn can_commit(&self) -> bool {
        self.hold == Hold::Free
            && !self.committing()
            && !self.lists.staged.is_empty()
            && self
                .tab()
                .is_some_and(|tab| !self.messages.text(tab).trim().is_empty())
    }

    /// The commit the button asks for. None: the button is inert now.
    pub fn start_commit(&mut self) -> Option<Sent> {
        if !self.can_commit() {
            return None;
        }
        let (tab, cwd) = self.place.clone()?;
        self.note = None;
        self.undo = None;
        Some(self.messages.send(tab, cwd))
    }

    pub fn committed(&mut self, sent: &Sent, done: Result<Committed, String>) {
        self.messages.answer(sent, done);
        let place = self.place.as_ref();
        if place.is_some_and(|(tab, cwd)| *tab == sent.tab || *cwd == sent.cwd) {
            // Lists read before the commit ended are old.
            self.drop_answers();
            self.hold = Hold::Rereading;
        }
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

/// What the blocks between the lists and the diff take, their gaps included: the commit block
/// and the bar of the marked lines.
fn fixed_height(commit: f32, marked: bool) -> f32 {
    let block = |height: f32| {
        if height > 0.0 {
            height + Space::XS
        } else {
            0.0
        }
    };
    block(commit) + block(if marked { ROW_H } else { 0.0 })
}

/// Fills its parent and keeps the parent's height in "kept". That height must not depend on
/// "kept", so one more frame settles it.
fn probe(view: Entity<StagePage>, kept: fn(&mut StagePage) -> &mut f32) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let height = f32::from(bounds.size.height);
            view.update(cx, |this, _| {
                if *kept(this) != height {
                    *kept(this) = height;
                    window.request_animation_frame();
                }
            });
        },
        |_, _, _, _| (),
    )
    .absolute()
    .size_full()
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
    pub(super) on: bool,
    theme: Theme,
    pub(super) page: Page,
    pub(super) message_scroll: ScrollHandle,
    focus_gained: bool,
    /// The height the last frame gave to the lists and the diff.
    room: f32,
    /// The height the last frame gave to the commit field, its button and its answer.
    commit: f32,
    watch: Option<Subscription>,
}

impl StagePage {
    pub(super) fn new(theme: Theme) -> Self {
        Self {
            on: false,
            theme,
            page: Page::default(),
            message_scroll: ScrollHandle::new(),
            focus_gained: false,
            room: 0.0,
            commit: 0.0,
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
            Some(&undo::warning()),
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
                .spawn(async move { undo::run_keeping(&job) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.page.acted_keeping(number, done) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn button(&self, act: Act, target: Target, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        pill_look(t, act.label(), act.label(), false)
            // Muted like the Commit button while a press would do nothing.
            .when(!self.page.ready(), |b| {
                b.text_color(t.text_muted()).opacity(0.5).cursor_default()
            })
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
            let page = page.child(line(why));
            return page.children(self.commit_area(t, cx));
        }
        if !self.page.read {
            let page = page.child("Reading...");
            return page.children(self.commit_area(t, cx));
        }
        let bar = self.marked_bar(cx);
        let rows = [Side::Staged, Side::Unstaged].map(|side| side_of(&self.page.lists, side).len());
        let diff_min = ROW_H * self.page.choice().map_or(1.0, |_| DIFF_ROWS);
        let fixed = fixed_height(self.commit, bar.is_some());
        let ([staged, unstaged], diff) = split(self.room, rows, diff_min, fixed);
        // The least height of the area below: what it takes with no room at all.
        let (least, least_diff) = split(0.0, rows, diff_min, fixed);
        let minimum = least[0] + least[1] + least_diff + fixed + 2.0 * Space::XS;
        let commit = self.commit_area(t, cx).map(|commit| {
            let height = probe(cx.entity(), |this| &mut this.commit);
            div().relative().flex_shrink_0().child(commit).child(height)
        });
        let room = probe(cx.entity(), |this| &mut this.room);
        let area = div()
            .relative()
            .flex_1()
            .min_h(px(minimum))
            .flex()
            .flex_col()
            .gap(Space::xs())
            .overflow_hidden()
            .child(room)
            .child(self.file_list(Side::Staged, staged, cx))
            .child(self.file_list(Side::Unstaged, unstaged, cx))
            .children(commit)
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
        // The button first: the reason of a refusal appears and goes without moving it.
        let page = page.children(self.undo_line(t, cx));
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
mod selfcheck_stage_heights;
#[cfg(test)]
#[path = "../../tests/unit/selfcheck_stage_ready.rs"]
mod selfcheck_stage_ready;
#[cfg(test)]
mod tests;
