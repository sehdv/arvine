//! The local branches of the Overview panel, and switching to one. In memory only.
//! Texts from git are untrusted: they are only ever drawn as plain text.

use std::path::{Path, PathBuf};
use std::time::Instant;

use arvine_mux::branches::{local_branches, switch_branch, Branch};
use arvine_mux::workspace::{Workspace, WorkspaceId};
use gpui::{div, prelude::*, px, Context, MouseButton, PromptLevel, Window};

use super::commits::{self, age, clean};
use super::edits_rail::small;
use super::icons;
use super::overview::{overview_visible, rows_shown, OverviewPage, Section};
use super::tooltips::tip;
use super::ArvineView;
use crate::theme::{Radius, Space};

/// Branches listed before "Show all".
pub const PREVIEW: usize = 5;
const LIMIT: usize = 200;

/// The last git refresh, as the view keeps it.
type Signal = Option<(WorkspaceId, Instant)>;

/// A git run for off the UI thread.
pub enum Job {
    List { epoch: u64, cwd: PathBuf },
    Switch { cwd: PathBuf, name: String },
}

/// What a [`Job`] brought back.
pub enum Loaded {
    List(Result<Vec<Branch>, String>),
    Switch(Result<(), String>),
}

impl Job {
    /// Blocking.
    pub fn run(&self) -> Loaded {
        match self {
            Self::List { cwd, .. } => Loaded::List(local_branches(cwd, LIMIT)),
            Self::Switch { cwd, name } => Loaded::Switch(switch_branch(cwd, name)),
        }
    }
}

/// What to ask before a switch.
pub struct Question {
    pub cwd: PathBuf,
    /// As git has it.
    pub name: String,
    /// As it is shown.
    pub label: String,
}

/// A branch's row.
pub struct Row {
    /// As git has it.
    pub name: String,
    /// As it is shown.
    pub label: String,
    pub current: bool,
    /// The folder name of the other worktree that has it.
    pub elsewhere: Option<String>,
    /// Why a click does nothing, for a branch of another worktree.
    pub why: Option<String>,
    /// Ahead and behind, empty when both are 0.
    pub track: String,
    pub gone: bool,
    /// Empty when the time is unknown.
    pub age: String,
    pub switching: bool,
}

/// One row of the section.
pub enum Line {
    Branch(Row),
    Note { text: String, tip: Option<String> },
}

#[derive(Default)]
pub struct Branches {
    tab: Option<(WorkspaceId, PathBuf)>,
    /// Bumped with the tab, folder or a switch, so a list asked for before is dropped.
    epoch: u64,
    list: Option<Result<Vec<Branch>, String>>,
    /// The signal the last list load was started for.
    listed: Option<Signal>,
    listing: bool,
    /// A question is on screen.
    asking: bool,
    /// The folder and branch of the switch that runs.
    switching: Option<(PathBuf, String)>,
    /// Why the last switch in this folder failed.
    failed: Option<String>,
}

impl Branches {
    /// Drops what is stale and, while visible, returns the load to start.
    pub fn sync(
        &mut self,
        tab: Option<(WorkspaceId, &Path)>,
        signal: Signal,
        visible: bool,
    ) -> Option<Job> {
        if self.tab.as_ref().map(|(id, cwd)| (*id, cwd.as_path())) != tab {
            if self.folder() != tab.map(|(_, cwd)| cwd) {
                self.failed = None;
            }
            self.tab = tab.map(|(id, cwd)| (id, cwd.to_path_buf()));
            self.epoch += 1;
            (self.list, self.listed) = (None, None);
        }
        let (_, cwd) = self.tab.as_ref().filter(|_| visible)?;
        if self.listing || self.listed == Some(signal) {
            return None;
        }
        self.listing = true;
        self.listed = Some(signal);
        Some(Job::List {
            epoch: self.epoch,
            cwd: cwd.clone(),
        })
    }

    pub fn finish(&mut self, job: &Job, loaded: Loaded) {
        match (job, loaded) {
            (Job::List { epoch, .. }, Loaded::List(mut result)) => {
                self.listing = false;
                if *epoch != self.epoch {
                    return;
                }
                if let Ok(list) = &mut result {
                    // The current branch first, the others as git has them.
                    list.sort_by_key(|b| !b.current);
                }
                self.list = Some(result);
            }
            (Job::Switch { cwd, .. }, Loaded::Switch(result)) => {
                self.switching = None;
                // Also a failed switch can have switched: load again.
                self.epoch += 1;
                self.listed = None;
                if self.folder() == Some(cwd) {
                    self.failed = result.err();
                }
            }
            _ => {}
        }
    }

    /// The question to ask, or nothing when this row does not react.
    pub fn click(&mut self, name: &str) -> Option<Question> {
        if self.asking || self.switching.is_some() {
            return None;
        }
        let Some(Ok(list)) = &self.list else {
            return None;
        };
        list.iter()
            .find(|b| b.name == name && !b.current && b.elsewhere.is_none())?;
        let cwd = self.folder()?.to_path_buf();
        self.asking = true;
        Some(Question {
            cwd,
            name: name.to_string(),
            label: safe(name),
        })
    }

    /// The switch to start, when the answer was yes.
    pub fn answer(&mut self, question: Question, yes: bool) -> Option<Job> {
        self.asking = false;
        if !yes {
            return None;
        }
        let Question { cwd, name, .. } = question;
        self.failed = None;
        self.switching = Some((cwd.clone(), name.clone()));
        Some(Job::Switch { cwd, name })
    }

    /// How many branches are loaded.
    pub fn count(&self) -> usize {
        match &self.list {
            Some(Ok(list)) => list.len(),
            _ => 0,
        }
    }

    /// The rows of the section, `expanded` after "Show all".
    pub fn lines(&self, expanded: bool) -> Vec<Line> {
        let mut lines: Vec<Line> = self.failed.iter().map(|why| error(why)).collect();
        match &self.list {
            _ if self.tab.is_none() => lines.push(note("No open tab")),
            None => lines.push(note("Loading branches...")),
            Some(Err(why)) => lines.push(error(why)),
            Some(Ok(list)) if list.is_empty() => lines.push(note("No branches yet")),
            Some(Ok(list)) => {
                let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
                let shown = list.iter().take(rows_shown(PREVIEW, expanded));
                lines.extend(shown.map(|b| Line::Branch(self.row(b, now.as_secs()))));
            }
        }
        lines
    }

    /// Whether a switch runs.
    fn busy(&self) -> bool {
        self.switching.is_some()
    }

    /// The folder shown.
    fn folder(&self) -> Option<&Path> {
        self.tab.as_ref().map(|(_, cwd)| cwd.as_path())
    }

    fn row(&self, branch: &Branch, now: u64) -> Row {
        let elsewhere = branch.elsewhere.as_deref();
        let folder = elsewhere.map(|dir| {
            let name = dir.file_name().unwrap_or(dir.as_os_str());
            safe(&name.to_string_lossy())
        });
        let why = elsewhere.map(|dir| {
            let dir = safe(&dir.to_string_lossy());
            format!("Checked out in another worktree: {dir}")
        });
        let count = |arrow: char, n: u32| (n > 0).then(|| format!("{arrow}{n}"));
        let track = [count('↑', branch.ahead), count('↓', branch.behind)];
        let switching = self.switching.as_ref().is_some_and(|(cwd, name)| {
            self.folder() == Some(cwd.as_path()) && *name == branch.name
        });
        Row {
            name: branch.name.clone(),
            label: safe(&branch.name),
            current: branch.current,
            elsewhere: folder,
            why,
            track: track.into_iter().flatten().collect::<Vec<_>>().join(" "),
            gone: branch.gone,
            age: age(branch.time, now),
            switching,
        }
    }
}

/// A text from git as it is drawn: redacted, one bounded line, nothing invisible.
fn safe(text: &str) -> String {
    clean(&arvine_feed::redact_output(text))
}

fn note(text: &str) -> Line {
    Line::Note {
        text: text.to_string(),
        tip: None,
    }
}

/// A git error, as the commits section shows it.
fn error(why: &str) -> Line {
    match commits::error(why) {
        commits::Line::Note { text, tip } => Line::Note { text, tip },
        _ => note("git failed"),
    }
}

impl ArvineView {
    /// Called from render: loads the list while it is on screen.
    pub(super) fn sync_branches(&mut self, ws: Option<&Workspace>, cx: &mut Context<Self>) {
        let visible = overview_visible(self.overview_mode, self.overview_hover)
            && self.overview_page == OverviewPage::Home;
        let tab = ws.map(|w| (w.id, w.cwd.as_path()));
        if let Some(job) = self.branches.sync(tab, self.git_last, visible) {
            self.run_branches(job, cx);
        }
    }

    fn run_branches(&mut self, job: Job, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async move {
            let loaded = job.run();
            (job, loaded)
        });
        cx.spawn(async move |view, cx| {
            let (job, loaded) = task.await;
            let _ = view.update(cx, |this, cx| {
                this.branches.finish(&job, loaded);
                if matches!(job, Job::Switch { .. }) {
                    // Makes the git refresh due, so the tab and the commits follow.
                    this.git_last = None;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_switch(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = self.branches.click(name) else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Switch this folder to {}?", question.label),
            Some(
                "Programs in this folder see its files change. \
                 Changes that are not committed stay, or git refuses.",
            ),
            &["Switch", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            let yes = answer.await == Ok(0);
            let _ = view.update(cx, |this, cx| {
                if let Some(job) = this.branches.answer(question, yes) {
                    this.run_branches(job, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_branch_rows(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let t = self.theme;
        let expanded = self.overview_expanded.contains(&Section::Branches);
        let busy = self.branches.busy();
        let lines = self.branches.lines(expanded).into_iter().enumerate();
        lines
            .map(|(i, line)| match line {
                Line::Branch(row) => {
                    let reacts = !busy && !row.current && row.why.is_none();
                    let name = row.name;
                    let mark = div().w(px(12.)).flex_shrink_0();
                    div()
                        .id(("ov-branch", i))
                        .px(Space::xs())
                        .py(px(3.))
                        .rounded(Radius::sm())
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(Space::xs())
                        .when(reacts, |el| {
                            el.cursor_pointer()
                                .hover(|s| s.bg(t.bg_card_active()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        this.ask_switch(&name, window, cx);
                                        cx.notify();
                                    }),
                                )
                        })
                        .when_some(row.why, |el, why| el.tooltip(tip(t, why)))
                        .child(mark.when(row.current, |el| {
                            el.child(icons::icon(icons::CHECK, 12., t.icon()))
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_color(t.text_primary())
                                .child(row.label),
                        )
                        .when(row.switching, |el| el.child(small(t, "switching…")))
                        .when(!row.track.is_empty(), |el| el.child(small(t, row.track)))
                        .when(row.gone, |el| el.child(small(t, "gone")))
                        .when_some(row.elsewhere, |el, folder| {
                            let text = small(t, format!("in {folder}"));
                            el.child(div().max_w(px(100.)).truncate().child(text))
                        })
                        .child(small(t, row.age))
                        .into_any_element()
                }
                Line::Note { text, tip: whole } => div()
                    .id(("ov-branch-note", i))
                    .px(Space::xs())
                    .py(px(3.))
                    .truncate()
                    .text_color(t.text_muted())
                    .when_some(whole, |el, whole| el.tooltip(tip(t, whole)))
                    .child(text)
                    .into_any_element(),
            })
            .collect()
    }
}
