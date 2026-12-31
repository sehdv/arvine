//! The recent commits of the Overview panel, and what the open one changed. In memory only.
//! Texts from git are untrusted: they are only ever drawn as plain text.

use std::path::{Path, PathBuf};
use std::time::Instant;

use arvine_mux::git::FileDiffStat;
use arvine_mux::history::{commit_changes, recent_commits, Commit, CommitChanges};
use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{div, prelude::*, px, turns, Context, MouseButton, Pixels, Transformation};

mod graph;
pub mod search;

use self::graph::Graph;
use self::search::Search;
use super::code_peek_diff::visible;
use super::edits_rail::{ago, small};
use super::icons;
use super::overview::{overview_visible, OverviewPage, Section};
use super::pr_diffs::{split_files, FileDiff};
use super::tooltips::tip;
use super::ArvineView;
use crate::theme::{Radius, Space};

/// Commits listed before "Show all".
pub(super) const PREVIEW: usize = 5;
const LIMIT: usize = 50;
/// Opened commits whose changes are kept.
const KEPT: usize = 8;
const MAX_BODY_LINES: usize = 8;
const MAX_FILES: usize = 100;
/// The most characters of one text from git that are drawn.
const MAX_CHARS: usize = 300;
const CHEVRON_PX: f32 = 10.0;

/// The last git refresh, as the view keeps it.
type Signal = Option<(WorkspaceId, Instant)>;

/// A git read to run off the UI thread.
pub enum Job {
    List {
        epoch: u64,
        cwd: PathBuf,
    },
    Changes {
        epoch: u64,
        cwd: PathBuf,
        id: String,
    },
}

/// What a [`Job`] brought back.
pub enum Loaded {
    List(Result<Vec<Commit>, String>),
    Changes(Result<CommitChanges, String>),
}

impl Job {
    /// Blocking.
    pub fn run(&self) -> Loaded {
        match self {
            Self::List { cwd, .. } => Loaded::List(recent_commits(cwd, LIMIT)),
            Self::Changes { cwd, id, .. } => Loaded::Changes(commit_changes(cwd, id)),
        }
    }
}

/// A commit's diff split into files, or why there is none.
type Patch = Result<Vec<FileDiff>, String>;

impl Job {
    /// Blocking. [`Job::run`], with a commit's diff split here, off the UI thread.
    pub(super) fn run_and_split(&self) -> (Loaded, Option<Patch>) {
        let loaded = self.run();
        let patch = match &loaded {
            Loaded::Changes(Ok(changes)) => {
                let diff = changes.diff.as_deref();
                Some(diff.map(split_files).map_err(String::from))
            }
            _ => None,
        };
        (loaded, patch)
    }
}

/// A commit's row.
pub struct Row {
    pub id: String,
    pub short_id: String,
    pub subject: String,
    /// Empty when the time is unknown.
    pub age: String,
    /// Author and full time.
    pub tip: String,
    pub merge: bool,
    pub open: bool,
}

/// One row of the section.
pub enum Line {
    Commit(Row),
    Note { text: String, tip: Option<String> },
    Message(String),
    File(FileDiffStat),
}

/// What is shown of an opened commit.
struct Shown {
    body: Vec<String>,
    more_lines: usize,
    files: Vec<FileDiffStat>,
    more_files: usize,
    /// The paths of `files` as git has them.
    paths: Vec<String>,
    patch: Patch,
}

#[derive(Default)]
pub struct Commits {
    pub search: Search,
    tab: Option<(WorkspaceId, PathBuf)>,
    /// Bumped with the tab or folder, so a result asked for before is dropped.
    epoch: u64,
    list: Option<Result<Vec<Commit>, String>>,
    /// The signal the last list load was started for.
    listed: Option<Signal>,
    /// Of the listed commits; kept and dropped with `list`.
    graph: Graph,
    signal: Signal,
    listing: bool,
    open: Option<String>,
    /// By commit id, the newest last. A commit's changes never change.
    kept: Vec<(String, Shown)>,
    /// The commit whose changes did not load, and why.
    failed: Option<(String, String)>,
    loading: bool,
}

impl Commits {
    /// Drops what is stale and, while visible, returns the loads to start.
    pub fn sync(
        &mut self,
        tab: Option<(WorkspaceId, &Path)>,
        signal: Signal,
        visible: bool,
    ) -> Vec<Job> {
        if self.tab.as_ref().map(|(id, cwd)| (*id, cwd.as_path())) != tab {
            self.tab = tab.map(|(id, cwd)| (id, cwd.to_path_buf()));
            self.epoch += 1;
            (self.list, self.listed, self.open, self.failed) = (None, None, None, None);
            self.graph.clear();
            self.search.clear();
        }
        if !visible {
            self.search.release();
        }
        if self.signal != signal {
            self.signal = signal;
            self.failed = None;
        }
        let mut jobs = Vec::new();
        let Some((_, cwd)) = self.tab.as_ref().filter(|_| visible) else {
            return jobs;
        };
        let epoch = self.epoch;
        if !self.listing && self.listed != Some(signal) {
            self.listing = true;
            self.listed = Some(signal);
            let cwd = cwd.clone();
            jobs.push(Job::List { epoch, cwd });
        }
        let wanted = self.open.as_ref().filter(|id| {
            !self.loading
                && matches!(self.rows(), Some(Ok(list)) if list.iter().any(|c| c.id == **id))
                && !self.kept.iter().any(|(kept, _)| kept == *id)
                && self.failed.as_ref().map(|(failed, _)| failed) != Some(*id)
        });
        if let Some(id) = wanted {
            let (cwd, id) = (cwd.clone(), id.clone());
            jobs.push(Job::Changes { epoch, cwd, id });
            self.loading = true;
        }
        jobs
    }

    pub fn finish(&mut self, job: &Job, loaded: Loaded) {
        match (job, loaded) {
            (Job::List { epoch, .. }, Loaded::List(result)) => {
                self.listing = false;
                if *epoch != self.epoch {
                    return;
                }
                self.list = Some(result);
                self.graph.clear();
                self.close_unlisted();
            }
            (Job::Changes { epoch, id, .. }, Loaded::Changes(result)) => {
                self.loading = false;
                if *epoch != self.epoch {
                    return;
                }
                match result {
                    Ok(changes) => {
                        if self.kept.len() >= KEPT {
                            self.kept.remove(0);
                        }
                        self.kept.push((id.clone(), shown(changes)));
                    }
                    Err(why) => self.failed = Some((id.clone(), why)),
                }
            }
            _ => {}
        }
    }

    /// Opens the commit, or closes it when it is the open one.
    pub fn toggle(&mut self, id: &str) {
        self.open = (self.open.as_deref() != Some(id)).then(|| id.to_string());
        self.failed = None;
    }

    /// Keeps the split diff of the commit `job` loaded, after [`Commits::finish`].
    pub(super) fn keep_patch(&mut self, job: &Job, patch: Option<Patch>) {
        let (Job::Changes { id, .. }, Some(patch)) = (job, patch) else {
            return;
        };
        if let Some((_, shown)) = self.kept.iter_mut().find(|(kept, _)| kept == id) {
            shown.patch = patch;
        }
    }

    fn kept_commit(&self, id: &str) -> Option<&Shown> {
        let found = self.kept.iter().find(|(kept, _)| kept == id);
        found.map(|(_, shown)| shown)
    }

    pub(super) fn patch_of(&self, id: &str) -> Option<&Patch> {
        self.kept_commit(id).map(|shown| &shown.patch)
    }

    /// The commit id and path of file row `n` of the open commit.
    pub(super) fn file_row(&self, n: usize) -> Option<(&str, &str)> {
        let id = self.open.as_deref()?;
        let path = self.kept_commit(id)?.paths.get(n)?;
        Some((id, path))
    }

    /// Whether the row of this file is one of [`Commits::lines`] for this tab.
    pub(super) fn shows_file(
        &self,
        tab: (WorkspaceId, &Path),
        expanded: bool,
        id: &str,
        path: &str,
    ) -> bool {
        let same_tab = self.tab.as_ref().map(|(ws, cwd)| (*ws, cwd.as_path())) == Some(tab);
        let listed = matches!(self.rows(), Some(Ok(list))
            if list.iter().take(self.row_limit(expanded)).any(|c| c.id == id));
        same_tab
            && listed
            && self.open.as_deref() == Some(id)
            && self
                .kept_commit(id)
                .is_some_and(|shown| shown.paths.iter().any(|p| p == path))
    }

    /// How many commits the list in use has.
    pub fn count(&self) -> usize {
        match self.rows() {
            Some(Ok(list)) => list.len(),
            _ => 0,
        }
    }

    /// The rows of the section, `expanded` after "Show all".
    pub fn lines(&self, expanded: bool) -> Vec<Line> {
        let list = match self.rows() {
            _ if self.tab.is_none() => return vec![note("No open tab")],
            None => return vec![note("Loading commits...")],
            Some(Err(why)) => return vec![error(why)],
            Some(Ok(list)) if list.is_empty() && self.shows_hits() => {
                return vec![note("No commits found")]
            }
            Some(Ok(list)) if list.is_empty() => return vec![note("No commits yet")],
            Some(Ok(list)) => list,
        };
        let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
        let mut lines = Vec::new();
        for commit in list.iter().take(self.row_limit(expanded)) {
            let open = self.open.as_ref() == Some(&commit.id);
            lines.push(Line::Commit(row(commit, now.as_secs(), open)));
            if open {
                self.push_open(&commit.id, &mut lines);
            }
        }
        lines
    }

    fn push_open(&self, id: &str, lines: &mut Vec<Line>) {
        let Some((_, shown)) = self.kept.iter().find(|(kept, _)| kept == id) else {
            lines.push(match &self.failed {
                Some((failed, why)) if failed == id => error(why),
                _ => note("Loading changes..."),
            });
            return;
        };
        lines.extend(shown.body.iter().cloned().map(Line::Message));
        if shown.more_lines > 0 {
            let more = format!("{} more message lines not shown", shown.more_lines);
            lines.push(note(&more));
        }
        lines.extend(shown.files.iter().cloned().map(Line::File));
        if shown.files.is_empty() {
            lines.push(note("No changed files"));
        }
        if shown.more_files > 0 {
            let more = format!("{} more files not shown", shown.more_files);
            lines.push(note(&more));
        }
    }
}

fn note(text: &str) -> Line {
    Line::Note {
        text: text.to_string(),
        tip: None,
    }
}

/// A git error on one line, with the whole of it in the tooltip.
pub(super) fn error(why: &str) -> Line {
    // shortcut: git's English wording; any other shows as the error itself.
    if why.contains("not a git repository") {
        return note("Not a git repository");
    }
    let why = arvine_feed::redact_output(why);
    Line::Note {
        text: clean(why.lines().next().unwrap_or_default()),
        tip: Some(why.lines().map(plain).collect::<Vec<_>>().join("\n")),
    }
}

/// The text on one line, with a mark for what would be invisible.
fn plain(text: &str) -> String {
    visible(&text.replace(|c: char| c.is_control(), " "))
}

/// The end of a long path, which has the file's name.
pub(super) fn clean_path(path: &str) -> String {
    match path.char_indices().rev().nth(MAX_CHARS) {
        Some((at, c)) => format!("…{}", plain(&path[at + c.len_utf8()..])),
        None => plain(path),
    }
}

/// One line of at most [`MAX_CHARS`] characters, with nothing invisible in it.
pub(super) fn clean(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(MAX_CHARS).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    plain(&out)
}

/// The message without its subject, which is everything up to the first blank line.
fn shown(changes: CommitChanges) -> Shown {
    // What git calls blank; Unicode knows more spaces.
    let blank = |line: &&str| line.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r'));
    let mut body: Vec<&str> = changes
        .message
        .lines()
        .skip_while(blank)
        .skip_while(|line| !blank(line))
        .skip_while(blank)
        .collect();
    while body.last().is_some_and(blank) {
        body.pop();
    }
    let more_lines = body.len().saturating_sub(MAX_BODY_LINES);
    body.truncate(MAX_BODY_LINES);
    let mut files = changes.files;
    let more_files = files.len().saturating_sub(MAX_FILES);
    files.truncate(MAX_FILES);
    let paths = files.iter().map(|file| file.path.clone()).collect();
    for file in &mut files {
        file.path = clean_path(&file.path);
    }
    Shown {
        body: body.into_iter().map(clean).collect(),
        more_lines,
        files,
        more_files,
        paths,
        // Until `keep_patch`, no file has a diff to match.
        patch: Ok(Vec::new()),
    }
}

/// 0 is a date git could not read.
fn known(time: i64) -> Option<u64> {
    u64::try_from(time).ok().filter(|t| *t > 0)
}

/// How long before `now`, both in unix seconds; empty when the time is unknown.
pub(super) fn age(time: i64, now: u64) -> String {
    // A time ahead of the clock counts as now; a huge one would overflow.
    known(time).map_or_else(String::new, |t| ago(t.min(now) * 1000))
}

fn row(commit: &Commit, now: u64, open: bool) -> Row {
    let time = known(commit.time);
    let subject = match clean(&commit.subject) {
        s if s.trim().is_empty() => "(no subject)".to_string(),
        s => s,
    };
    let date = time.map_or_else(|| "unknown date".to_string(), utc);
    Row {
        id: commit.id.clone(),
        short_id: commit.short_id.clone(),
        subject,
        age: age(commit.time, now),
        tip: format!("{}\n{date}", clean(&commit.author)),
        merge: commit.merge,
        open,
    }
}

/// Unix seconds, not negative, as a UTC date and time.
fn utc(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // The civil calendar from a day count, in eras of 400 years from 0000-03-01.
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    let (hour, minute) = (rest / 3600, rest % 3600 / 60);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

/// Where a commit's subject starts; what is below it is padded to there.
fn subject_start() -> Pixels {
    Space::xs() + px(CHEVRON_PX) + Space::xs()
}

impl ArvineView {
    /// Called from render: loads what is on screen and drops what is stale.
    pub(super) fn sync_commits(&mut self, ws: Option<&Workspace>, cx: &mut Context<Self>) {
        let visible = self.commits_on_screen();
        let tab = ws.map(|w| (w.id, w.cwd.as_path()));
        for job in self.commits.sync(tab, self.git_last, visible) {
            let task = cx.background_executor().spawn(async move {
                let (loaded, patch, graph) = job.run_with_graph();
                (job, loaded, patch, graph)
            });
            cx.spawn(async move |view, cx| {
                let (job, loaded, patch, graph) = task.await;
                let _ = view.update(cx, |this, cx| {
                    this.commits.finish(&job, loaded);
                    this.commits.keep_patch(&job, patch);
                    this.commits.keep_graph(&job, graph);
                    cx.notify();
                });
            })
            .detach();
        }
        self.run_search(visible, cx);
    }

    /// Whether the Overview home page, which has the section, is visible.
    fn commits_on_screen(&self) -> bool {
        overview_visible(self.overview_mode, self.overview_hover)
            && self.overview_page == OverviewPage::Home
    }

    pub(super) fn render_commit_rows(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let t = self.theme;
        let expanded = self.overview_expanded.contains(&Section::Commits);
        let lines = self.commits.lines(expanded);
        let column = self.commits.column(&lines);
        // The room for the graph, inside each row so that all of it stays one target.
        let shift = px(column.as_ref().map_or(0.0, |column| column.width()));
        let indented = || div().pl(subject_start() + shift).pr(Space::xs());
        let mut file_rows = 0;
        let search_line = std::iter::once(self.render_search_line(cx));
        let rows = lines.into_iter().enumerate().map(|(i, line)| {
            let element = match line {
                Line::Commit(row) => {
                    let id = row.id;
                    let angle = turns(if row.open { 0.25 } else { 0.0 });
                    div()
                        .id(("ov-commit", i))
                        .px(Space::xs())
                        .pl(Space::xs() + shift)
                        .py(px(3.))
                        .rounded(Radius::sm())
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(Space::xs())
                        .cursor_pointer()
                        .hover(|s| s.bg(t.bg_card_active()))
                        .tooltip(tip(t, row.tip))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.commits.toggle(&id);
                                cx.notify();
                            }),
                        )
                        .child(
                            icons::icon(icons::CHEVRON_RIGHT, CHEVRON_PX, t.icon())
                                .with_transformation(Transformation::rotate(angle)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_color(t.text_primary())
                                .child(row.subject),
                        )
                        .when(row.merge, |el| el.child(small(t, "merge")))
                        .child(small(t, row.short_id).font_family("Consolas"))
                        .child(small(t, row.age))
                        .into_any_element()
                }
                Line::Note { text, tip: whole } => indented()
                    .id(("ov-commit-note", i))
                    .py(px(3.))
                    .truncate()
                    .text_color(t.text_muted())
                    .when_some(whole, |el, whole| el.tooltip(tip(t, whole)))
                    .child(text)
                    .into_any_element(),
                Line::Message(text) => indented()
                    .overflow_hidden()
                    .text_color(t.text_secondary())
                    .child(text)
                    .into_any_element(),
                Line::File(file) => indented()
                    .py(px(2.))
                    .rounded(Radius::sm())
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(Space::xs())
                    .hover(|s| s.bg(t.bg_card_active()))
                    .map(|el| {
                        let row = self.commits.file_row(file_rows);
                        file_rows += 1;
                        let Some((id, path)) = row else { return el };
                        let active = self.pr_diffs.peeks_commit_file(id, path);
                        let (id, path) = (id.to_string(), path.to_string());
                        el.when(active, |el| el.bg(t.bg_card_active()))
                            .on_mouse_move(cx.listener(move |this, _, _, _| {
                                this.pr_diffs.over_commit_file(&id, &path);
                            }))
                    })
                    .child(icons::file_icon(t, &file.path))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .font_family("Consolas")
                            .text_color(t.text_primary())
                            .child(file.path),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .gap(px(4.))
                            .font_family("Consolas")
                            .child(
                                div()
                                    .text_color(t.diff_add())
                                    .child(format!("+{}", file.insertions)),
                            )
                            .child(
                                div()
                                    .text_color(t.diff_del())
                                    .child(format!("-{}", file.deletions)),
                            ),
                    )
                    .into_any_element(),
            };
            match &column {
                Some(column) => column.beside(i, element, t),
                None => element,
            }
        });
        search_line.chain(rows).collect()
    }
}
