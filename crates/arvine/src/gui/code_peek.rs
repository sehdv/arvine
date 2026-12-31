//! Code Peek: per-file approve/deny of a queued `git commit` / `gh pr merge`, and what follows.
//!
//! State changes happen in [`CodePeekState::handle`]; everything that blocks is a [`Job`] the
//! caller runs off the UI thread with [`run_job`] and hands back to [`CodePeekState::finish`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// `arvine::`, not `crate::`: tests include this file by path.
use arvine::edit_review::Message;
use arvine::line_comments::{message_line, Comment, LineComments, Side};
use arvine_mux::commit_tree::CommitTree;
use arvine_mux::flatten_line;
use arvine_mux::review::{FileVerdict, Outcome, PendingReview, ReviewKind};
use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};
use gpui::{div, prelude::*, px, rgba, AnyElement};

use super::code_peek_diff::{load, Loaded};
use super::diff_view::{DiffLineKind, ParsedDiffLine};
use super::icons;
use crate::shim::{find_real, program_name, APPROVED_ENV};
use crate::terminal_input::{type_key, AppShortcut, Typed};
use crate::theme::{Radius, Space, Theme};

pub(super) const PEEK_LINES: usize = 30;
const MOVED: &str = "changes moved since review, run the command again";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Action {
    Select(String),
    Approve(String),
    /// Opens the reason input for the file.
    Deny(String),
    SubmitReason,
    CancelReason,
    /// Opens the comment input of a line of the selected file.
    Comment {
        side: Side,
        line: usize,
        quoted: String,
    },
    /// Opens a saved comment of the selected file.
    EditComment(usize),
    /// Approves every file of the shown review that has no verdict yet.
    AcceptAll,
    /// Loads the diffs again after a failure.
    Retry,
}

/// The Code Peek workspace: whether it has a tab and whether it fills the canvas.
/// It is not a mux workspace, so nothing in it owns a pane.
#[derive(Debug, Default)]
pub(super) struct PeekTab {
    pub listed: bool,
    /// The mux workspace that was active when it was shown.
    over: Option<Option<WorkspaceId>>,
}

impl PeekTab {
    pub fn open(&mut self, active: Option<WorkspaceId>) {
        self.listed = true;
        self.over = Some(active);
    }

    pub fn leave(&mut self) {
        self.over = None;
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    pub fn shown(&self) -> bool {
        self.over.is_some()
    }

    /// Something else (IPC, a closed workspace) switched terminals underneath: show them.
    pub fn follow(&mut self, active: Option<WorkspaceId>) {
        if self.over.is_some_and(|at| at != active) {
            self.leave();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Route {
    Run,
    Close,
    /// Would act on a terminal nobody can see.
    Drop,
}

/// Where an app shortcut goes while Code Peek is shown.
pub(super) fn route(shortcut: AppShortcut) -> Route {
    use AppShortcut as S;
    match shortcut {
        S::ClosePane => Route::Close,
        S::SplitRight
        | S::SplitDown
        | S::ToggleZoom
        | S::ResizeShrink
        | S::ResizeGrow
        | S::ScrollUp
        | S::ScrollDown
        | S::CopyBuffer
        | S::PasteClipboard => Route::Drop,
        _ => Route::Run,
    }
}

#[derive(Debug)]
pub(super) enum Job {
    Diff {
        id: u64,
        kind: ReviewKind,
        cwd: PathBuf,
        argv: Vec<String>,
        snapshot: String,
    },
    Run {
        id: u64,
        pane: PaneId,
        kind: ReviewKind,
        cwd: PathBuf,
        argv: Vec<String>,
        snapshot: String,
        shims: PathBuf,
    },
    /// A [`Job::Run`] with comments to send after the command's result. Not a field of `Run`:
    /// tests that may not change build that one field by field.
    Commented {
        run: Box<Job>,
        comments: String,
    },
    Tell {
        pane: PaneId,
        text: String,
    },
}

#[derive(Debug)]
pub(super) enum Done {
    Diff {
        id: u64,
        files: Result<Loaded, String>,
    },
    Tell {
        pane: PaneId,
        text: String,
        /// Also raised as a notification on the pane.
        warning: Option<String>,
    },
}

#[derive(Debug, Default)]
pub(super) struct CodePeekState {
    pub review_id: Option<u64>,
    pub selected: Option<String>,
    /// File and typed text while a deny reason is being entered.
    pub reason: Option<(String, String)>,
    /// Last error or result, shown above the diff.
    pub status: Option<String>,
    /// A status that another review must not clear.
    pub notice: Option<String>,
    /// Diffs of the shown review; `None` while loading.
    pub diff: Option<Result<Loaded, String>>,
    /// Line comments of held reviews, by review id and file path.
    pub held: BTreeMap<(u64, String), LineComments>,
}

impl CodePeekState {
    /// Shows `review` with its first file and asks for its diffs.
    pub fn open(&mut self, review: &PendingReview) -> Job {
        let status = self.status.take();
        *self = Self {
            status: status.filter(|s| self.notice.as_ref() == Some(s)),
            notice: self.notice.take(),
            held: std::mem::take(&mut self.held),
            review_id: Some(review.id),
            selected: review.files.first().map(|f| f.path.clone()),
            ..Self::default()
        };
        Job::Diff {
            id: review.id,
            kind: review.kind,
            cwd: review.cwd.clone(),
            argv: review.argv.clone(),
            snapshot: review.snapshot.clone(),
        }
    }

    /// Comments on a file of the shown review.
    pub fn comments(&self, path: &str) -> Option<&LineComments> {
        self.held.get(&(self.review_id?, path.to_string()))
    }

    fn selected_comments(&mut self) -> Option<&mut LineComments> {
        let key = (self.review_id?, self.selected.clone()?);
        self.held.get_mut(&key)
    }

    /// True while the deny reason, or a comment input of the selected file, is open.
    pub fn typing(&self) -> bool {
        let selected = self.selected.as_deref();
        let comments = selected.and_then(|path| self.comments(path));
        self.reason.is_some() || comments.is_some_and(|c| c.draft().is_some())
    }

    /// Feeds one key to the reason input, else to the comment input of the selected file.
    pub fn key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
    ) -> Option<Action> {
        let Some((_, text)) = self.reason.as_mut() else {
            if let Some(comments) = self.selected_comments() {
                comments.key(key, key_char, ctrl, alt);
            }
            return None;
        };
        match type_key(text, key, key_char, ctrl, alt) {
            Typed::Edited => None,
            Typed::Cancel => Some(Action::CancelReason),
            Typed::Save => Some(Action::SubmitReason),
        }
    }

    /// Saves a comment input that is not of the selected file of the shown review.
    pub fn close_hidden_input(&mut self) {
        let shown = self.review_id.zip(self.selected.as_deref());
        for ((id, path), comments) in &mut self.held {
            if shown != Some((*id, path.as_str())) {
                comments.save();
            }
        }
    }

    /// Only one input is open at a time.
    fn save_inputs(&mut self) {
        self.held.values_mut().for_each(|comments| {
            comments.save();
        });
    }

    /// The selected file's comments, ready to open an input: every other input is saved, and an
    /// empty reason is closed. `None` while a typed reason is open.
    fn commenting(&mut self) -> Option<&mut LineComments> {
        if let Some((_, reason)) = &self.reason {
            if !reason.trim().is_empty() {
                return None;
            }
        }
        self.reason = None;
        let key = (self.review_id?, self.selected.clone()?);
        for (other, comments) in &mut self.held {
            if *other != key {
                comments.save();
            }
        }
        Some(self.held.entry(key).or_default())
    }

    /// Removes a review's comments, open input included, by file path.
    fn take_comments(&mut self, id: u64) -> Noted {
        let mut noted = Noted::new();
        self.held.retain(|(review, path), comments| {
            if *review != id {
                return true;
            }
            let list = comments.take();
            if !list.is_empty() {
                noted.insert(path.clone(), list);
            }
            false
        });
        noted
    }

    /// The comments of reviews that are gone without a verdict, as messages nobody was sent.
    pub fn take_vanished(&mut self, alive: impl Fn(u64) -> bool) -> Vec<Message> {
        let mut gone: Vec<u64> = self.held.keys().map(|(id, _)| *id).collect();
        gone.dedup();
        gone.retain(|id| !alive(*id));
        gone.into_iter()
            .filter_map(|id| {
                let noted = self.take_comments(id);
                if noted.is_empty() {
                    return None;
                }
                let mut text = format!("arvine: Review #{id} is no longer waiting. Comments:");
                for (path, comments) in &noted {
                    push_file(&mut text, &flatten_line(path), comments);
                }
                Some(Message {
                    name: format!("held review #{id}"),
                    text,
                    to: Err("the review is no longer waiting"),
                })
            })
            .collect()
    }

    pub fn handle(
        &mut self,
        mgr: &mut WorkspaceManager,
        action: Action,
        home: &Path,
    ) -> Option<Job> {
        let shown = self.review_id;
        let Some(review) = shown.and_then(|id| mgr.review(id).cloned()) else {
            // The bar owns the keyboard, so it closes even with nothing left to deny.
            self.reason = None;
            if let Some(id) = shown.filter(|_| action != Action::CancelReason) {
                self.status = Some(format!("Review #{id} is already finished"));
            }
            return None;
        };
        let id = review.id;
        let verdicts = match action {
            Action::Retry => {
                let selected = self.selected.take();
                let job = self.open(&review);
                self.selected = selected;
                return Some(job);
            }
            Action::Select(path) => {
                self.selected = Some(path);
                return None;
            }
            Action::Deny(path) => {
                self.save_inputs();
                self.selected = Some(path.clone());
                self.reason = Some((path, String::new()));
                return None;
            }
            Action::CancelReason => {
                self.reason = None;
                return None;
            }
            Action::Comment { side, line, quoted } => {
                if let Some(comments) = self.commenting() {
                    comments.start(side, line, &quoted);
                }
                return None;
            }
            Action::EditComment(index) => {
                if let Some(comments) = self.commenting() {
                    comments.edit(index);
                }
                return None;
            }
            Action::Approve(path) => {
                self.selected = Some(path.clone());
                vec![(path, FileVerdict::Approved)]
            }
            Action::SubmitReason => {
                let (path, mut reason) = self.reason.clone()?;
                let commented = self
                    .held
                    .get_mut(&(id, path.clone()))
                    .is_some_and(|comments| {
                        comments.save();
                        comments.count() > 0
                    });
                if commented && reason.trim().is_empty() {
                    reason = "see comments".into();
                }
                vec![(path, FileVerdict::Denied { reason })]
            }
            // A denial already given stays.
            Action::AcceptAll => review
                .files
                .iter()
                .filter(|f| !review.verdicts.contains_key(&f.path))
                .map(|f| (f.path.clone(), FileVerdict::Approved))
                .collect(),
        };
        for (path, verdict) in verdicts {
            if let Err(e) = mgr.set_review_verdict(id, &path, verdict, true) {
                self.status = Some(match e {
                    arvine_mux::review::VerdictError::ReasonRequired => {
                        "A reason is required".into()
                    }
                    other => format!("{other:?}"),
                });
                return None;
            }
        }
        self.reason = None;
        self.status = None;
        match mgr.review(id)?.outcome()? {
            Outcome::Denied(text) => {
                let review = mgr.remove_review(id)?;
                self.status = Some(format!("Review #{id} denied, feedback sent to the pane"));
                Some(Job::Tell {
                    pane: review.pane_id,
                    text: denied_text(&text, &review, self.take_comments(id)),
                })
            }
            Outcome::Approved => self.take_approved(mgr, id, home),
        }
    }

    /// Removing the review is what guards against running its command twice.
    fn take_approved(&mut self, mgr: &mut WorkspaceManager, id: u64, home: &Path) -> Option<Job> {
        if mgr.review(id)?.outcome()? != Outcome::Approved {
            return None;
        }
        let review = mgr.remove_review(id)?;
        self.status = Some(format!("Review #{id} approved, running..."));
        let noted = self.take_comments(id);
        let comments = (!noted.is_empty()).then(|| {
            let mut text = format!("arvine: Review #{id} approved. Comments:");
            for file in &review.files {
                if let Some(comments) = noted.get(&file.path) {
                    push_file(&mut text, &flatten_line(&file.path), comments);
                }
            }
            text
        });
        let run = Job::Run {
            id,
            pane: review.pane_id,
            kind: review.kind,
            cwd: review.cwd,
            argv: review.argv,
            snapshot: review.snapshot,
            shims: home.join("shims"),
        };
        Some(match comments {
            Some(comments) => Job::Commented {
                run: Box::new(run),
                comments,
            },
            None => run,
        })
    }

    /// Takes a job's result; returns text to write into a pane (without Enter).
    pub fn finish(&mut self, done: Done) -> Option<(PaneId, String)> {
        match done {
            Done::Diff { id, files } => {
                if self.review_id == Some(id) {
                    self.diff = Some(files);
                }
                None
            }
            Done::Tell { pane, text, .. } => {
                // The list a closing colon announces goes to the pane only.
                let head = text.lines().next();
                self.status = head.map(|line| line.trim_end_matches(':').to_string());
                Some((pane, text))
            }
        }
    }
}

/// Blocking: call off the UI thread.
pub(super) fn run_job(job: Job) -> Done {
    match job {
        Job::Diff {
            id,
            kind,
            cwd,
            argv,
            snapshot,
        } => {
            let files = load(kind, &cwd, &argv, &snapshot);
            // Checked after loading, so a diff of moved content is never shown.
            let files = unmoved(kind, &cwd, &argv, &snapshot).and(files);
            Done::Diff { id, files }
        }
        Job::Run {
            id,
            pane,
            kind,
            cwd,
            argv,
            snapshot,
            shims,
        } => {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut warning = None;
            let text = match reviewed(kind, &cwd, &argv, &snapshot) {
                Ok(landing) => {
                    let said = execute(id, &cwd, &argv, &path, &shims);
                    warning = landing.and_then(|l| l.changed_after_commit());
                    match &warning {
                        Some(warning) => format!("arvine: {warning}. {said}"),
                        None => said,
                    }
                }
                Err(why) => format!("arvine: Review #{id} approved but not run: {why}"),
            };
            Done::Tell {
                pane,
                text: one_line(&text),
                warning: warning.map(|w| one_line(&w)),
            }
        }
        Job::Commented { run, comments } => {
            let mut done = run_job(*run);
            if let Done::Tell { text, .. } = &mut done {
                text.push('\n');
                text.push_str(&comments);
            }
            done
        }
        Job::Tell { pane, text } => Done::Tell {
            pane,
            text,
            warning: None,
        },
    }
}

/// Fails unless the command would still land what was queued for review.
fn unmoved(kind: ReviewKind, cwd: &Path, argv: &[String], snapshot: &str) -> Result<(), String> {
    if WorkspaceManager::review_snapshot(kind, cwd, argv)? == snapshot {
        Ok(())
    } else {
        Err(MOVED.to_string())
    }
}

/// Checks that nothing moved and keeps the reviewed tree, to compare with what lands.
fn reviewed(
    kind: ReviewKind,
    cwd: &Path,
    argv: &[String],
    snapshot: &str,
) -> Result<Option<CommitTree>, String> {
    if kind == ReviewKind::GitCommit {
        if let Some(landing) = CommitTree::new(cwd, argv.get(1..).unwrap_or_default())? {
            return (landing.snapshot() == snapshot)
                .then_some(Some(landing))
                .ok_or_else(|| MOVED.to_string());
        }
    }
    unmoved(kind, cwd, argv, snapshot).map(|()| None)
}

/// Pane input must not carry control characters: a newline would submit the text.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Comments of one review by file path.
type Noted = BTreeMap<String, Vec<Comment>>;

/// Adds "- {title}" with the comments under it.
fn push_file(text: &mut String, title: &str, comments: &[Comment]) {
    text.push_str(&format!("\n- {title}"));
    push_comments(text, comments);
}

fn push_comments(text: &mut String, comments: &[Comment]) {
    for comment in comments {
        text.push_str("\n  ");
        text.push_str(&message_line(comment));
    }
}

/// The outcome's text with each denied file's comments under its line, then those on approved
/// files. After the first, the outcome has one line per denied file, in the review's order.
fn denied_text(outcome: &str, review: &PendingReview, mut noted: Noted) -> String {
    if noted.is_empty() {
        return one_line(outcome);
    }
    let denied = review.files.iter().filter(|f| {
        matches!(
            review.verdicts.get(&f.path),
            Some(FileVerdict::Denied { .. })
        )
    });
    let mut lines = outcome.split('\n');
    let mut text = lines.next().unwrap_or_default().to_string();
    for (line, file) in lines.zip(denied) {
        text.push('\n');
        text.push_str(line);
        push_comments(&mut text, &noted.remove(&file.path).unwrap_or_default());
    }
    for file in &review.files {
        if let Some(comments) = noted.remove(&file.path) {
            let title = format!("{} (approved)", flatten_line(&file.path));
            push_file(&mut text, &title, &comments);
        }
    }
    text
}

/// Runs the approved command with the real program, never the shim or a shell.
fn execute(id: u64, cwd: &Path, argv: &[String], path: &std::ffi::OsStr, shims: &Path) -> String {
    let failed = |why: String| format!("arvine: Review #{id} approved but not run: {why}");
    let Some((program, args)) = argv.split_first() else {
        return failed("empty command".into());
    };
    let Some(name) = program_name(Path::new(program)) else {
        return failed(format!("{program} is not git or gh"));
    };
    let Some(real) = find_real(name, path, shims) else {
        return failed(format!("no real {name} on PATH"));
    };
    let out = Command::new(real)
        .current_dir(cwd)
        .args(args)
        .env(APPROVED_ENV, "1")
        // Nobody can answer an editor or a prompt here; fail instead of hanging.
        .env("GIT_EDITOR", "false")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output();
    match out {
        Ok(out) => {
            let mut said = String::from_utf8_lossy(&out.stdout).into_owned();
            said.push_str(&String::from_utf8_lossy(&out.stderr));
            let said = arvine_feed::redact(said.trim());
            let tail: String = said
                .chars()
                .skip(said.chars().count().saturating_sub(300))
                .collect();
            format!(
                "arvine: Review #{id} approved, {name} ran ({}): {tail}",
                out.status
            )
        }
        Err(e) => failed(e.to_string()),
    }
}

fn diff_row(t: Theme, line: &ParsedDiffLine) -> impl IntoElement {
    let (bg, fg) = match line.kind {
        DiffLineKind::Added => (t.diff_add_bg(), t.diff_add()),
        DiffLineKind::Removed => (t.diff_del_bg(), t.diff_del()),
        _ => (rgba(0x00000000), t.text_muted()),
    };
    let number = line.new_line.or(line.old_line);
    div()
        .flex()
        .gap(Space::sm())
        .bg(bg)
        .child(
            div()
                .flex_shrink_0()
                .w(px(40.))
                .text_color(t.text_muted())
                .child(number.map_or_else(String::new, |n| n.to_string())),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_color(fg)
                .child(line.text.clone()),
        )
}

/// Floating preview card of a file's changed lines.
pub(super) fn render_hover_peek(t: Theme, path: &str, lines: &[ParsedDiffLine]) -> AnyElement {
    div()
        .w(px(520.))
        .p(Space::sm())
        .rounded(Radius::md())
        .bg(t.bg_floating())
        .border_1()
        .border_color(t.border())
        .shadow_lg()
        .font_family("Consolas")
        .text_size(px(11.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(Space::xs())
                .text_color(t.text_primary())
                .child(icons::file_icon(t, path))
                .child(path.to_string()),
        )
        .children(
            lines
                .iter()
                .filter(|l| matches!(l.kind, DiffLineKind::Added | DiffLineKind::Removed))
                .take(PEEK_LINES)
                .map(|l| diff_row(t, l)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use arvine_mux::review::ReviewFile;

    use super::*;
    use crate::terminal_input::MAX_CHARS;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    fn queue(mgr: &mut WorkspaceManager, files: &[&str], cwd: &Path) -> (u64, PaneId) {
        let (ws_id, pane_id) = mgr.create_workspace("w".to_string(), cwd.to_path_buf());
        let id = mgr.queue_review(PendingReview {
            id: 0,
            ws_id,
            pane_id,
            cwd: cwd.to_path_buf(),
            kind: ReviewKind::GitCommit,
            argv: words("git commit -m x"),
            files: files
                .iter()
                .map(|p| ReviewFile {
                    path: (*p).to_string(),
                })
                .collect(),
            snapshot: String::new(),
            verdicts: BTreeMap::new(),
        });
        (id, pane_id)
    }

    fn queued(files: &[&str], cwd: &Path) -> (WorkspaceManager, CodePeekState, PaneId) {
        let mut mgr = WorkspaceManager::new();
        let (id, pane_id) = queue(&mut mgr, files, cwd);
        let mut state = CodePeekState::default();
        state.open(mgr.review(id).unwrap());
        (mgr, state, pane_id)
    }

    fn approve(path: &str) -> Action {
        Action::Approve(path.into())
    }

    #[test]
    fn all_approved_runs_exactly_once() {
        let (mut mgr, mut state, pane) = queued(&["a", "b"], Path::new("/r"));
        let home = Path::new("h");
        assert!(state.handle(&mut mgr, approve("a"), home).is_none());
        let job = state.handle(&mut mgr, approve("b"), home);
        assert!(matches!(job, Some(Job::Run { pane: p, .. }) if p == pane));
        assert!(state.handle(&mut mgr, approve("b"), home).is_none());
    }

    #[test]
    fn denial_needs_the_reason_and_is_told_on_one_line() {
        let (mut mgr, mut state, pane) = queued(&["a", "b"], Path::new("/r"));
        let home = Path::new("h");
        state.handle(&mut mgr, approve("a"), home);
        state.handle(&mut mgr, Action::Deny("b".into()), home);
        assert!(state.handle(&mut mgr, Action::SubmitReason, home).is_none());
        assert_eq!(state.status.as_deref(), Some("A reason is required"));
        state.key("x", Some("no\u{1b}pe"), false, false);
        assert_eq!(
            state.key("enter", None, false, false),
            Some(Action::SubmitReason)
        );
        let job = state.handle(&mut mgr, Action::SubmitReason, home).unwrap();
        let (to, text) = state.finish(run_job(job)).unwrap();
        assert_eq!(to, pane);
        assert!(text.contains("- b: nope"), "{text}");
        assert!(!text.chars().any(char::is_control));
        assert_eq!(mgr.reviews().count(), 0);
    }

    #[test]
    fn the_reason_bar_types_like_a_line_comment_and_swallows_every_key() {
        let (mut mgr, mut state, _) = queued(&["a"], Path::new("/r"));
        assert_eq!(state.key("x", Some("x"), false, false), None);
        assert!(state.reason.is_none());
        state.handle(&mut mgr, Action::Deny("a".into()), Path::new("h"));
        let typed = |state: &CodePeekState| state.reason.clone().unwrap().1;
        let long = "é".repeat(MAX_CHARS + 3);
        let full = "é".repeat(MAX_CHARS);
        for (key, key_char, ctrl, alt, action, text) in [
            ("a", Some("a\n\tb"), false, false, None, "ab"),
            ("c", Some("c"), true, false, None, "ab"),
            ("d", Some("d"), false, true, None, "ab"),
            ("tab", None, false, false, None, "ab"),
            ("Backspace", None, false, false, None, "a"),
            (
                "ESCAPE",
                None,
                false,
                false,
                Some(Action::CancelReason),
                "a",
            ),
            ("Enter", None, false, false, Some(Action::SubmitReason), "a"),
            ("backspace", None, false, false, None, ""),
            ("é", Some(long.as_str()), false, false, None, full.as_str()),
            ("x", Some("x"), false, false, None, full.as_str()),
            ("backspace", None, true, false, None, ""),
        ] {
            assert_eq!(state.key(key, key_char, ctrl, alt), action, "{key}");
            assert_eq!(typed(&state), text, "{key}");
        }
    }

    #[test]
    fn stale_diff_results_are_dropped() {
        let (_, mut state, _) = queued(&["a"], Path::new("/r"));
        let id = state.review_id.unwrap();
        let done = |id| Done::Diff {
            id,
            files: Ok(Loaded::default()),
        };
        state.finish(done(id + 1));
        assert!(state.diff.is_none());
        state.finish(done(id));
        assert!(state.diff.is_some());
    }

    #[test]
    fn a_verdict_on_another_file_shows_that_file() {
        let (mut mgr, mut state, _) = queued(&["a", "b", "c"], Path::new("/r"));
        let home = Path::new("h");
        state.handle(&mut mgr, approve("b"), home);
        assert_eq!(state.selected.as_deref(), Some("b"));
        state.handle(&mut mgr, Action::Deny("c".into()), home);
        assert_eq!(state.selected.as_deref(), Some("c"));
    }

    #[test]
    fn only_git_and_gh_are_ever_run() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let refused = execute(
            2,
            Path::new("."),
            &words("sh -c x"),
            &path,
            Path::new("none"),
        );
        assert!(refused.contains("not run"), "{refused}");
    }

    #[test]
    fn retry_reloads_a_failed_diff_and_keeps_the_selection() {
        let (mut mgr, mut state, _) = queued(&["a", "b"], Path::new("/r"));
        let home = Path::new("h");
        state.handle(&mut mgr, Action::Select("b".into()), home);
        state.finish(Done::Diff {
            id: state.review_id.unwrap(),
            files: Err("run gh: timed out".into()),
        });
        let job = state.handle(&mut mgr, Action::Retry, home);
        assert!(matches!(job, Some(Job::Diff { .. })));
        assert!(state.diff.is_none());
        assert_eq!(state.selected.as_deref(), Some("b"));
    }

    #[test]
    fn layout_actions_are_blocked_while_shown() {
        let gui = [
            include_str!("mod.rs"),
            include_str!("mouse.rs"),
            include_str!("pane_splits.rs"),
        ]
        .concat();
        let gui = gui.replace('\r', "");
        for name in [
            "toggle_zoom",
            "split_pane_by_id",
            "adjust_root_ratio",
            "run_menu_action",
        ] {
            let body = gui.split(&format!("fn {name}(")).nth(1).expect(name);
            let start: String = body.chars().take(400).collect();
            assert!(start.contains("self.wiring.tab.shown()"), "{name}");
        }
    }

    #[test]
    fn accept_all_runs_the_held_command_once() {
        let (mut mgr, mut state, pane) = queued(&["a", "b"], Path::new("/r"));
        let home = Path::new("h");
        let job = state.handle(&mut mgr, Action::AcceptAll, home);
        assert!(matches!(job, Some(Job::Run { pane: p, .. }) if p == pane));
        assert!(state.handle(&mut mgr, Action::AcceptAll, home).is_none());
        assert_eq!(mgr.reviews().count(), 0);
    }

    #[test]
    fn a_vanished_review_never_keeps_the_reason_bar_open() {
        let home = Path::new("h");
        let gone = Some("Review #1 is already finished");
        for (action, status) in [
            (Action::CancelReason, None),
            (Action::SubmitReason, gone),
            (Action::Select("a".into()), gone),
        ] {
            let (mut mgr, mut state, _) = queued(&["a"], Path::new("/r"));
            state.handle(&mut mgr, Action::Deny("a".into()), home);
            mgr.remove_review(state.review_id.unwrap());
            assert!(state.handle(&mut mgr, action.clone(), home).is_none());
            assert!(state.reason.is_none(), "{action:?}");
            assert_eq!(state.status.as_deref(), status, "{action:?}");
        }
        // No review was ever shown.
        let mut state = CodePeekState {
            reason: Some(("a".into(), String::new())),
            ..CodePeekState::default()
        };
        state.handle(&mut WorkspaceManager::new(), Action::CancelReason, home);
        assert!(state.reason.is_none() && state.status.is_none());
    }

    #[test]
    fn accept_all_keeps_an_earlier_denial() {
        let (mut mgr, mut state, _) = queued(&["a", "b"], Path::new("/r"));
        let home = Path::new("h");
        state.handle(&mut mgr, Action::Deny("a".into()), home);
        state.key("x", Some("no"), false, false);
        assert!(state.handle(&mut mgr, Action::SubmitReason, home).is_none());
        let job = state.handle(&mut mgr, Action::AcceptAll, home);
        assert!(matches!(job, Some(Job::Tell { text, .. }) if text.contains("- a: no")));
    }

    #[test]
    fn the_tab_opens_focuses_and_gives_way_to_terminals() {
        let mut tab = PeekTab::default();
        assert!(!tab.listed && !tab.shown());
        tab.open(Some(1));
        tab.open(Some(1));
        tab.follow(Some(1));
        assert!(tab.listed && tab.shown());
        tab.leave();
        assert!(tab.listed && !tab.shown());
        tab.open(Some(1));
        tab.follow(Some(2));
        assert!(tab.listed && !tab.shown());
        tab.close();
        assert!(!tab.listed && !tab.shown());
    }

    #[test]
    fn shortcuts_never_reach_hidden_terminals() {
        use AppShortcut as S;
        assert_eq!(route(S::ClosePane), Route::Close);
        for s in [
            S::SplitRight,
            S::PasteClipboard,
            S::CopyBuffer,
            S::ToggleZoom,
        ] {
            assert_eq!(route(s), Route::Drop, "{s:?}");
        }
        for s in [
            S::CodePeek,
            S::NewWorkspace,
            S::TogglePalette,
            S::NextUnread,
        ] {
            assert_eq!(route(s), Route::Run, "{s:?}");
        }
    }

    fn comment(line: usize) -> Action {
        Action::Comment {
            side: Side::New,
            line,
            quoted: "q".into(),
        }
    }

    /// Opens a line's input on `path` and types into it, without saving.
    fn draft(
        state: &mut CodePeekState,
        mgr: &mut WorkspaceManager,
        path: &str,
        line: usize,
        text: &str,
    ) {
        let home = Path::new("h");
        state.handle(mgr, Action::Select(path.into()), home);
        state.handle(mgr, comment(line), home);
        state.key("x", Some(text), false, false);
    }

    fn note(
        state: &mut CodePeekState,
        mgr: &mut WorkspaceManager,
        path: &str,
        line: usize,
        text: &str,
    ) {
        draft(state, mgr, path, line, text);
        state.key("enter", None, false, false);
    }

    fn deny(
        state: &mut CodePeekState,
        mgr: &mut WorkspaceManager,
        path: &str,
        reason: &str,
    ) -> Option<Job> {
        let home = Path::new("h");
        state.handle(mgr, Action::Deny(path.into()), home);
        state.key("x", Some(reason), false, false);
        state.handle(mgr, Action::SubmitReason, home)
    }

    fn told(job: Option<Job>) -> String {
        match run_job(job.expect("a job")) {
            Done::Tell { text, .. } => text,
            other => panic!("{other:?}"),
        }
    }

    fn texts(state: &CodePeekState, path: &str) -> Vec<String> {
        let list = state.comments(path).map(LineComments::list);
        list.unwrap_or_default()
            .iter()
            .map(|c| c.text.clone())
            .collect()
    }

    #[test]
    fn a_denial_carries_the_comments_under_their_files() {
        const HEAD: &str = "arvine: Review #1 denied, git commit was not run.";
        // Comments as (path, line, text); a reason per denied file, the others are approved.
        type Case<'a> = (
            &'a [(&'a str, usize, &'a str)],
            &'a [(&'a str, &'a str)],
            &'a str,
        );
        let cases: [Case; 6] = [
            (&[], &[("a", "no")], " 1 of 2 files denied: - a: no"),
            (
                &[("a", 8, "fix")],
                &[("a", "")],
                " 1 of 2 files denied:\n- a: see comments\n  - line 8 `q`: fix",
            ),
            (
                &[("a", 9, "two"), ("a", 8, "one")],
                &[("a", "too broad")],
                " 1 of 2 files denied:\n- a: too broad\n  - line 8 `q`: one\n  - line 9 `q`: two",
            ),
            (
                &[("a", 8, "fix"), ("a.rs", 2, "two")],
                &[("a.rs", "no")],
                " 1 of 2 files denied:\n- a.rs: no\n  - line 2 `q`: two\n\
                 - a (approved)\n  - line 8 `q`: fix",
            ),
            (
                &[("a.rs", 2, "two")],
                &[("a", "no"), ("a.rs", " ")],
                " 2 of 2 files denied:\n- a: no\n- a.rs: see comments\n  - line 2 `q`: two",
            ),
            (
                &[("a", 1, "x")],
                &[("a.rs", "- a: no")],
                " 1 of 2 files denied:\n- a.rs: - a: no\n- a (approved)\n  - line 1 `q`: x",
            ),
        ];
        for (comments, denied, want) in cases {
            let (mut mgr, mut state, _) = queued(&["a", "a.rs"], Path::new("/r"));
            for (path, line, text) in comments {
                note(&mut state, &mut mgr, path, *line, text);
            }
            let mut job = None;
            for path in ["a", "a.rs"] {
                job = match denied.iter().find(|d| d.0 == path) {
                    Some((_, reason)) => deny(&mut state, &mut mgr, path, reason),
                    None => state.handle(&mut mgr, approve(path), Path::new("h")),
                };
            }
            assert_eq!(told(job), format!("{HEAD}{want}"));
            assert!(state.held.is_empty(), "{want}");
        }
    }

    #[test]
    fn the_status_line_never_ends_in_a_colon() {
        let (mut mgr, mut state, pane) = queued(&["a", "b"], Path::new("/r"));
        state.handle(&mut mgr, approve("b"), Path::new("h"));
        note(&mut state, &mut mgr, "a", 8, "fix");
        let done = run_job(deny(&mut state, &mut mgr, "a", "no").unwrap());
        let (_, sent) = state.finish(done).unwrap();
        assert!(
            sent.contains("files denied:\n- a: no\n  - line 8"),
            "{sent}"
        );
        let status = state.status.as_deref().unwrap();
        assert!(status.ends_with("1 of 2 files denied"), "{status}");

        for (text, want) in [
            ("a: b: c", Some("a: b: c")),
            ("a: b:\n- c:", Some("a: b")),
            ("", None),
        ] {
            let text = text.to_string();
            let done = run_job(Job::Tell {
                pane,
                text: text.clone(),
            });
            let (_, sent) = state.finish(done).unwrap();
            assert_eq!(sent, text);
            assert_eq!(state.status.as_deref(), want, "{text:?}");
        }
    }

    #[test]
    fn approval_sends_the_comments_after_the_result() {
        for (noted, tail) in [
            (false, ""),
            (
                true,
                "\narvine: Review #1 approved. Comments:\n- a\n  - line 8 `q`: fix\n\
                 - a.rs\n  - line 2 `q`: open",
            ),
        ] {
            let (mut mgr, mut state, _) = queued(&["a", "a.rs"], Path::new("/r"));
            if noted {
                note(&mut state, &mut mgr, "a", 8, "fix");
                draft(&mut state, &mut mgr, "a.rs", 2, "open");
            }
            let job = state.handle(&mut mgr, Action::AcceptAll, Path::new("h"));
            let done = run_job(job.unwrap());
            let Done::Tell { text, .. } = &done else {
                panic!("{done:?}");
            };
            let result = text.strip_suffix(tail).expect(text);
            assert!(result.starts_with("arvine: Review #1 approved but not run: "));
            assert!(!result.contains('\n'), "{text}");
            let (_, sent) = state.finish(done).unwrap();
            assert_eq!(state.status.as_deref(), sent.lines().next());
            assert!(state.held.is_empty());
        }
    }

    #[test]
    fn a_deny_without_reason_needs_text_in_a_comment() {
        for (typed, sent) in [("", false), ("  ", false), ("why", true)] {
            let (mut mgr, mut state, _) = queued(&["a"], Path::new("/r"));
            draft(&mut state, &mut mgr, "a", 3, typed);
            let job = deny(&mut state, &mut mgr, "a", "");
            assert_eq!(job.is_some(), sent, "{typed:?}");
            if !sent {
                assert_eq!(state.status.as_deref(), Some("A reason is required"));
            }
        }
    }

    #[test]
    fn only_one_input_is_open_and_a_typed_reason_stays() {
        let home = Path::new("h");
        for (reason, opened) in [("", true), (" ", true), ("no", false)] {
            for action in [comment(1), Action::EditComment(0)] {
                let (mut mgr, mut state, _) = queued(&["a"], Path::new("/r"));
                note(&mut state, &mut mgr, "a", 1, "old");
                state.handle(&mut mgr, Action::Deny("a".into()), home);
                state.key("x", Some(reason), false, false);
                state.handle(&mut mgr, action, home);
                let draft = state.comments("a").and_then(|c| c.draft());
                assert_eq!(draft.is_some(), opened, "{reason:?}");
                assert_eq!(state.reason.is_none(), opened, "{reason:?}");
                assert!(state.typing());
            }
        }
        // Another line, another file and the reason each save the open input.
        let (mut mgr, mut state, _) = queued(&["a", "b"], Path::new("/r"));
        draft(&mut state, &mut mgr, "a", 1, "one");
        draft(&mut state, &mut mgr, "a", 2, "two");
        draft(&mut state, &mut mgr, "b", 1, "three");
        assert_eq!(texts(&state, "a"), ["one", "two"]);
        state.handle(&mut mgr, Action::Deny("b".into()), home);
        assert_eq!(texts(&state, "b"), ["three"]);
    }

    #[test]
    fn a_comment_input_takes_keys_only_while_its_file_is_selected() {
        let (mut mgr, mut state, _) = queued(&["a", "b"], Path::new("/r"));
        draft(&mut state, &mut mgr, "a", 1, "one");
        state.close_hidden_input();
        assert!(state.typing());
        assert_eq!(state.key("escape", None, false, false), None);
        assert!(!state.typing() && texts(&state, "a").is_empty());

        draft(&mut state, &mut mgr, "a", 1, "one");
        state.handle(&mut mgr, Action::Select("b".into()), Path::new("h"));
        assert!(!state.typing());
        state.key("x", Some("lost"), false, false);
        assert!(texts(&state, "a").is_empty());
        state.close_hidden_input();
        assert_eq!(texts(&state, "a"), ["one"]);
    }

    #[test]
    fn each_review_keeps_its_comments_over_a_switch_and_a_reload() {
        let home = Path::new("h");
        let (mut mgr, mut state, _) = queued(&["a"], Path::new("/r"));
        let first = state.review_id.unwrap();
        let (second, _) = queue(&mut mgr, &["a"], Path::new("/s"));
        draft(&mut state, &mut mgr, "a", 1, "first");
        state.open(mgr.review(second).unwrap());
        assert!(state.comments("a").is_none() && !state.typing());
        note(&mut state, &mut mgr, "a", 1, "second");
        state.handle(&mut mgr, Action::Retry, home);
        assert_eq!(texts(&state, "a"), ["second"]);

        let job = state.handle(&mut mgr, Action::AcceptAll, home);
        assert!(told(job).ends_with("- a\n  - line 1 `q`: second"));
        state.open(mgr.review(first).unwrap());
        let job = state.handle(&mut mgr, Action::AcceptAll, home);
        assert!(told(job).ends_with("- a\n  - line 1 `q`: first"));
    }

    #[test]
    fn comments_of_a_vanished_review_become_unsent_messages() {
        let (mut mgr, mut state, _) = queued(&["a"], Path::new("/r"));
        let id = state.review_id.unwrap();
        draft(&mut state, &mut mgr, "a", 4, "kept");
        assert!(state.take_vanished(|_| true).is_empty());
        let want = Message {
            name: format!("held review #{id}"),
            text: format!(
                "arvine: Review #{id} is no longer waiting. Comments:\n- a\n  - line 4 `q`: kept"
            ),
            to: Err("the review is no longer waiting"),
        };
        assert_eq!(state.take_vanished(|_| false), [want]);
        assert!(state.held.is_empty());
        // An input left empty is not worth a message.
        draft(&mut state, &mut mgr, "a", 4, "");
        assert!(state.take_vanished(|_| false).is_empty());
    }
}
