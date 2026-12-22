//! Code Peek: per-file approve/deny of a queued `git commit` / `gh pr merge`, and what follows.
//!
//! State changes happen in [`CodePeekState::handle`]; everything that blocks is a [`Job`] the
//! caller runs off the UI thread with [`run_job`] and hands back to [`CodePeekState::finish`].

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use arvine_mux::git::repo_toplevel;
use arvine_mux::review::{
    classify, commit_takes, FileVerdict, Outcome, PendingReview, ReviewKind, ReviewMode,
};
use arvine_mux::workspace::{PaneId, WorkspaceManager};
use gpui::{div, prelude::*, px, rgba, AnyElement, Context, MouseButton, SharedString, Window};

use super::diff_view::{parse_unified_diff, DiffLineKind, ParsedDiffLine};
use super::ArvineView;
use crate::opener::open_in_ide;
use crate::shim::{find_real, program_name, APPROVED_ENV};
use crate::theme::{EditorChoice, Radius, Space, Theme};

// shortcut: fixed cap instead of a virtual list; use `uniform_list` if long files matter.
const MAX_LINES: usize = 2000;
pub(super) const PEEK_LINES: usize = 30;
const MAX_REASON_CHARS: usize = 500;
const RAIL_W_PX: f32 = 260.0;
const MOVED: &str = "changes moved since review, run the command again";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Action {
    Select(String),
    Approve(String),
    /// Opens the reason input for the file.
    Deny(String),
    SubmitReason,
    CancelReason,
    Run,
    Jump,
}

#[derive(Debug)]
pub(super) enum Job {
    Diff {
        id: u64,
        path: String,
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
    Jump {
        editor: EditorChoice,
        cwd: PathBuf,
        argv: Vec<String>,
        path: String,
        line: u32,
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
        path: String,
        lines: Result<Vec<ParsedDiffLine>, String>,
    },
    Tell {
        pane: PaneId,
        text: String,
    },
    Jumped(Result<(), String>),
}

#[derive(Debug, Default)]
pub(super) struct CodePeekState {
    pub review_id: Option<u64>,
    pub selected: Option<String>,
    /// File and typed text while a deny reason is being entered.
    pub reason: Option<(String, String)>,
    /// Last error or result, shown above the diff.
    pub status: Option<String>,
    /// Diff of `selected`; `None` while loading.
    diff: Option<Result<Vec<ParsedDiffLine>, String>>,
}

/// Settings the actions depend on.
#[derive(Debug, Clone, Copy)]
pub(super) struct Rules<'a> {
    pub require_deny_reason: bool,
    pub auto_execute_approved: bool,
    pub editor: EditorChoice,
    pub home: &'a Path,
}

impl CodePeekState {
    /// Shows `review` with its first file.
    pub fn open(&mut self, review: &PendingReview) -> Option<Job> {
        *self = Self {
            review_id: Some(review.id),
            ..Self::default()
        };
        let first = review.files.first()?.path.clone();
        Some(self.select(review, first))
    }

    fn select(&mut self, review: &PendingReview, path: String) -> Job {
        self.selected = Some(path.clone());
        self.diff = None;
        Job::Diff {
            id: review.id,
            path,
            kind: review.kind,
            cwd: review.cwd.clone(),
            argv: review.argv.clone(),
            snapshot: review.snapshot.clone(),
        }
    }

    /// True while the reason input owns the keyboard; feeds it one key.
    pub fn key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
    ) -> Option<Action> {
        let (_, text) = self.reason.as_mut()?;
        match key.to_ascii_lowercase().as_str() {
            "escape" => return Some(Action::CancelReason),
            "enter" => return Some(Action::SubmitReason),
            "backspace" => {
                text.pop();
            }
            _ if !ctrl && !alt => {
                let room = MAX_REASON_CHARS.saturating_sub(text.chars().count());
                let typed = key_char.unwrap_or_default().chars();
                text.extend(typed.filter(|c| !c.is_control()).take(room));
            }
            _ => {}
        }
        None
    }

    pub fn handle(
        &mut self,
        mgr: &mut WorkspaceManager,
        action: Action,
        rules: Rules,
    ) -> Option<Job> {
        let id = self.review_id?;
        let Some(review) = mgr.review(id).cloned() else {
            self.status = Some(format!("Review #{id} is already finished"));
            return None;
        };
        let (path, verdict) = match action {
            Action::Select(path) => return Some(self.select(&review, path)),
            Action::Jump => return self.jump(&review, rules.editor),
            Action::Run => return self.take_approved(mgr, id, rules.home),
            Action::Deny(path) => {
                self.reason = Some((path, String::new()));
                return None;
            }
            Action::CancelReason => {
                self.reason = None;
                return None;
            }
            Action::Approve(path) => (path, FileVerdict::Approved),
            Action::SubmitReason => {
                let (path, reason) = self.reason.clone()?;
                (path, FileVerdict::Denied { reason })
            }
        };
        if let Err(e) = mgr.set_review_verdict(id, &path, verdict, rules.require_deny_reason) {
            self.status = Some(match e {
                arvine_mux::review::VerdictError::ReasonRequired => "A reason is required".into(),
                other => format!("{other:?}"),
            });
            return None;
        }
        self.reason = None;
        self.status = None;
        match mgr.review(id)?.outcome()? {
            Outcome::Denied(text) => {
                let pane = mgr.remove_review(id)?.pane_id;
                self.status = Some(format!("Review #{id} denied, feedback sent to the pane"));
                Some(Job::Tell {
                    pane,
                    text: one_line(&text),
                })
            }
            Outcome::Approved if rules.auto_execute_approved => {
                self.take_approved(mgr, id, rules.home)
            }
            Outcome::Approved => None,
        }
    }

    /// Removing the review is what guards against running its command twice.
    fn take_approved(&mut self, mgr: &mut WorkspaceManager, id: u64, home: &Path) -> Option<Job> {
        if mgr.review(id)?.outcome()? != Outcome::Approved {
            return None;
        }
        let review = mgr.remove_review(id)?;
        self.status = Some(format!("Review #{id} approved, running..."));
        Some(Job::Run {
            id,
            pane: review.pane_id,
            kind: review.kind,
            cwd: review.cwd,
            argv: review.argv,
            snapshot: review.snapshot,
            shims: home.join("shims"),
        })
    }

    fn jump(&self, review: &PendingReview, editor: EditorChoice) -> Option<Job> {
        let lines = self.diff.as_ref()?.as_ref().ok()?;
        let line = lines
            .iter()
            .find(|l| l.kind == DiffLineKind::Added)
            .and_then(|l| l.new_line)
            .unwrap_or(1);
        Some(Job::Jump {
            editor,
            cwd: review.cwd.clone(),
            argv: review.argv.clone(),
            path: self.selected.clone()?,
            line,
        })
    }

    /// Takes a job's result; returns text to write into a pane (without Enter).
    pub fn finish(&mut self, done: Done) -> Option<(PaneId, String)> {
        match done {
            Done::Diff { id, path, lines } => {
                if self.review_id == Some(id) && self.selected.as_ref() == Some(&path) {
                    self.diff = Some(lines);
                }
                None
            }
            Done::Tell { pane, text } => {
                self.status = Some(text.clone());
                Some((pane, text))
            }
            Done::Jumped(result) => {
                self.status = result.err();
                None
            }
        }
    }
}

/// Blocking: call off the UI thread.
pub(super) fn run_job(job: Job) -> Done {
    match job {
        Job::Diff {
            id,
            path,
            kind,
            cwd,
            argv,
            snapshot,
        } => {
            let lines = load_diff(kind, &cwd, &argv, &path);
            // Checked after loading, so a diff of moved content is never shown.
            let lines = unmoved(kind, &cwd, &argv, &snapshot).and(lines);
            Done::Diff { id, path, lines }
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
            let text = match unmoved(kind, &cwd, &argv, &snapshot) {
                Ok(()) => execute(id, &cwd, &argv, &path, &shims),
                Err(why) => format!("arvine: Review #{id} approved but not run: {why}"),
            };
            let text = one_line(&text);
            Done::Tell { pane, text }
        }
        Job::Jump {
            editor,
            cwd,
            argv,
            path,
            line,
        } => Done::Jumped(open_in_ide(editor, &repo_root(&cwd, &argv), &path, line, 1)),
        Job::Tell { pane, text } => Done::Tell { pane, text },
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

/// Pane input must not carry control characters: a newline would submit the text.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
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

/// The repository the command acts on, following any `git -C`.
fn repo_root(cwd: &Path, argv: &[String]) -> PathBuf {
    let dir = argv
        .split_first()
        .and_then(|(program, args)| classify(ReviewMode::Heavy, program, args, cwd))
        .map_or_else(|| cwd.to_path_buf(), |(_, dir)| dir);
    repo_toplevel(&dir).unwrap_or(dir)
}

fn load_diff(
    kind: ReviewKind,
    cwd: &Path,
    argv: &[String],
    path: &str,
) -> Result<Vec<ParsedDiffLine>, String> {
    let root = repo_root(cwd, argv);
    let (program, args) = match kind {
        ReviewKind::GitCommit => {
            let mut args = commit_diff_args(argv, path);
            empty_tree_if_missing(&root, &mut args)?;
            ("git", args)
        }
        ReviewKind::GhPrMerge => ("gh", pr_diff_args(argv)?),
    };
    // shortcut: no timeout; a stalled `gh` only leaves this file "Loading".
    let out = Command::new(program)
        .current_dir(&root)
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("run {program}: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    parse_unified_diff(&String::from_utf8_lossy(&out.stdout))
        .into_iter()
        .find(|s| s.path == path)
        .map(|s| s.lines)
        .ok_or_else(|| "No preview for this entry".to_string())
}

/// Full-file diff of what the commit would record: the index, or the worktree for
/// `-a` and pathspec commits.
fn commit_diff_args(argv: &[String], path: &str) -> Vec<String> {
    let (worktree, amend) = commit_takes(argv);
    // The user's config must not change what `parse_unified_diff` reads.
    let mut out: Vec<String> = [
        "-c",
        "diff.mnemonicPrefix=false",
        "-c",
        "diff.noprefix=false",
        "-c",
        "core.quotepath=false",
        "diff",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--submodule=short",
        "-U1000000",
    ]
    .map(String::from)
    .to_vec();
    if !worktree {
        out.push("--cached".into());
    }
    if amend {
        out.push("HEAD^".into());
    } else if worktree {
        out.push("HEAD".into());
    }
    out.push("--".into());
    out.push(format!(":(top,literal){path}"));
    out
}

/// A root commit has no `HEAD^` and a new repository no `HEAD`: diff those against nothing.
fn empty_tree_if_missing(root: &Path, args: &mut [String]) -> Result<(), String> {
    let Some(base) = args.iter_mut().find(|a| *a == "HEAD" || *a == "HEAD^") else {
        return Ok(());
    };
    let git = |args: &[&str]| {
        Command::new("git")
            .current_dir(root)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("run git: {e}"))
    };
    if !git(&["rev-parse", "-q", "--verify", base])?
        .status
        .success()
    {
        // Asked of git because the id differs between SHA-1 and SHA-256 repositories.
        let tree = git(&["hash-object", "-t", "tree", "--stdin"])?;
        *base = String::from_utf8_lossy(&tree.stdout).trim().to_string();
    }
    Ok(())
}

/// `gh pr diff` of the PR the merge names. Unknown flags give no preview rather than
/// the diff of another PR.
// shortcut: `gh pr diff` has 3 context lines, not the full file.
fn pr_diff_args(argv: &[String]) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut repo = None;
    let mut args = argv.iter().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-R" | "--repo" => repo = args.next(),
            "-b" | "--body" | "-t" | "--subject" => {
                args.next();
            }
            "-s" | "--squash" | "-m" | "--merge" | "-r" | "--rebase" | "-d" | "--delete-branch"
            | "--auto" | "--admin" => {}
            flag if flag.starts_with('-') => return Err(format!("No preview with {flag}")),
            _ => words.push(arg.clone()),
        }
    }
    let mut out: Vec<String> = ["pr", "diff", "--color=never"].map(String::from).to_vec();
    if let Some(repo) = repo {
        out.extend(["--repo".to_string(), repo.clone()]);
    }
    // The first two words are `pr merge`.
    out.extend(words.into_iter().skip(2).take(1));
    Ok(out)
}

type OnAction = fn(&mut ArvineView, Action, &mut Window, &mut Context<ArvineView>);

fn button(
    t: Theme,
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    action: Action,
    on: OnAction,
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
                on(view, action.clone(), window, cx);
            }),
        )
        .child(label)
}

fn diff_row(t: Theme, line: &ParsedDiffLine) -> impl IntoElement {
    let (bg, fg) = match line.kind {
        DiffLineKind::Added => (rgba(0x73c9911a), t.diff_add()),
        DiffLineKind::Removed => (rgba(0xe06c751a), t.diff_del()),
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
        .bg(t.bg_card())
        .border_1()
        .border_color(t.border())
        .shadow_lg()
        .font_family("Consolas")
        .text_size(px(11.))
        .child(div().text_color(t.text_primary()).child(path.to_string()))
        .children(
            lines
                .iter()
                .filter(|l| matches!(l.kind, DiffLineKind::Added | DiffLineKind::Removed))
                .take(PEEK_LINES)
                .map(|l| diff_row(t, l)),
        )
        .into_any_element()
}

/// The pane body. `review` is `None` once it is finished.
pub(super) fn render_code_peek(
    state: &CodePeekState,
    review: Option<&PendingReview>,
    t: Theme,
    on: OnAction,
    cx: &mut Context<ArvineView>,
) -> AnyElement {
    let status = state
        .status
        .clone()
        .map(|s| div().px(Space::sm()).text_color(t.text_muted()).child(s));
    let Some(review) = review else {
        return div()
            .size_full()
            .p(Space::sm())
            .text_color(t.text_muted())
            .child("No pending review")
            .children(status)
            .into_any_element();
    };
    let (decided, total) = review.progress();
    let mut rail = div()
        .id("peek-rail")
        .w(px(RAIL_W_PX))
        .flex_shrink_0()
        .h_full()
        .overflow_y_scroll()
        .border_r_1()
        .border_color(t.border())
        .child(
            div()
                .p(Space::sm())
                .text_color(t.text_primary())
                .child(format!(
                    "Review #{} - {decided} / {total} reviewed",
                    review.id
                )),
        );
    for (i, file) in review.files.iter().enumerate() {
        let path = file.path.clone();
        let (mark, color) = match review.verdicts.get(&path) {
            Some(FileVerdict::Approved) => ("\u{2713}", t.diff_add()),
            Some(FileVerdict::Denied { .. }) => ("\u{2715}", t.diff_del()),
            None => ("\u{00b7}", t.text_muted()),
        };
        let selected = state.selected.as_ref() == Some(&path);
        let name: SharedString = path.clone().into();
        rail = rail.child(
            div()
                .flex()
                .items_center()
                .gap(Space::xs())
                .px(Space::sm())
                .when(selected, |el| el.bg(t.bg_header()))
                .child(div().flex_shrink_0().text_color(color).child(mark))
                .child(
                    div()
                        .id(("peek-file", i))
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener({
                                let path = path.clone();
                                move |view, _, window, cx| {
                                    on(view, Action::Select(path.clone()), window, cx);
                                }
                            }),
                        )
                        .child(name),
                )
                .child(button(
                    t,
                    ("peek-ok", i),
                    "\u{2713}",
                    Action::Approve(path.clone()),
                    on,
                    cx,
                ))
                .child(button(
                    t,
                    ("peek-no", i),
                    "\u{2715}",
                    Action::Deny(path),
                    on,
                    cx,
                )),
        );
    }
    if review.outcome() == Some(Outcome::Approved) {
        rail = rail.child(button(t, "peek-run", "Run", Action::Run, on, cx));
    }

    let reason = state.reason.as_ref().map(|(path, text)| {
        div()
            .flex()
            .gap(Space::sm())
            .p(Space::sm())
            .border_b_1()
            .border_color(t.border_focus())
            .text_color(t.text_primary())
            .child(format!("Why deny {path}? {text}_"))
            .child(button(t, "peek-send", "Deny", Action::SubmitReason, on, cx))
            .child(button(
                t,
                "peek-cancel",
                "Cancel",
                Action::CancelReason,
                on,
                cx,
            ))
    });
    let mut body = div()
        .id("peek-diff")
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .font_family("Consolas")
        .text_size(px(11.));
    body = match &state.diff {
        None => body.text_color(t.text_muted()).child("Loading..."),
        Some(Err(e)) => body.text_color(t.text_muted()).child(e.clone()),
        Some(Ok(lines)) => body
            .children(lines.iter().take(MAX_LINES).map(|l| diff_row(t, l)))
            .when(lines.len() > MAX_LINES, |el| {
                el.child(format!("{} more lines not shown", lines.len() - MAX_LINES))
            }),
    };

    div()
        .size_full()
        .flex()
        // GPUI text defaults to black; names, buttons and notes inherit this.
        .text_color(t.text_primary())
        .child(rail)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex()
                .flex_col()
                .child(button(
                    t,
                    "peek-jump",
                    "\u{2197} Open in editor",
                    Action::Jump,
                    on,
                    cx,
                ))
                .children(status)
                .children(reason)
                .child(body),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use arvine_mux::review::ReviewFile;

    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    fn queued(files: &[&str], cwd: &Path) -> (WorkspaceManager, CodePeekState, PaneId) {
        let mut mgr = WorkspaceManager::new();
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
        let mut state = CodePeekState::default();
        state.open(mgr.review(id).unwrap());
        (mgr, state, pane_id)
    }

    fn rules(auto: bool, require: bool) -> Rules<'static> {
        Rules {
            require_deny_reason: require,
            auto_execute_approved: auto,
            editor: EditorChoice::SystemDefault,
            home: Path::new("h"),
        }
    }

    fn approve(path: &str) -> Action {
        Action::Approve(path.into())
    }

    #[test]
    fn all_approved_runs_exactly_once() {
        let (mut mgr, mut state, pane) = queued(&["a", "b"], Path::new("/r"));
        let auto = rules(true, true);
        assert!(state.handle(&mut mgr, approve("a"), auto).is_none());
        assert!(state.handle(&mut mgr, Action::Run, auto).is_none());
        let job = state.handle(&mut mgr, approve("b"), auto);
        assert!(matches!(job, Some(Job::Run { pane: p, .. }) if p == pane));
        for again in [approve("b"), Action::Run] {
            assert!(state.handle(&mut mgr, again, auto).is_none());
        }
    }

    #[test]
    fn without_auto_execute_only_run_starts_the_command() {
        let (mut mgr, mut state, _) = queued(&["a"], Path::new("/r"));
        let manual = rules(false, true);
        assert!(state.handle(&mut mgr, approve("a"), manual).is_none());
        assert!(matches!(
            state.handle(&mut mgr, Action::Run, manual),
            Some(Job::Run { .. })
        ));
        assert!(state.handle(&mut mgr, Action::Run, manual).is_none());
    }

    #[test]
    fn denial_needs_the_reason_and_is_told_on_one_line() {
        let (mut mgr, mut state, pane) = queued(&["a", "b"], Path::new("/r"));
        let auto = rules(true, true);
        state.handle(&mut mgr, approve("a"), auto);
        state.handle(&mut mgr, Action::Deny("b".into()), auto);
        assert!(state.handle(&mut mgr, Action::SubmitReason, auto).is_none());
        assert_eq!(state.status.as_deref(), Some("A reason is required"));
        state.key("x", Some("no\u{1b}pe"), false, false);
        assert_eq!(
            state.key("enter", None, false, false),
            Some(Action::SubmitReason)
        );
        let job = state.handle(&mut mgr, Action::SubmitReason, auto).unwrap();
        let (to, text) = state.finish(run_job(job)).unwrap();
        assert_eq!(to, pane);
        assert!(text.contains("- b: nope"), "{text}");
        assert!(!text.chars().any(char::is_control));
        assert_eq!(mgr.reviews().count(), 0);
    }

    #[test]
    fn stale_diff_results_are_dropped() {
        let (mut mgr, mut state, _) = queued(&["a", "b"], Path::new("/r"));
        state.handle(&mut mgr, Action::Select("b".into()), rules(true, true));
        state.finish(Done::Diff {
            id: state.review_id.unwrap(),
            path: "a".into(),
            lines: Ok(Vec::new()),
        });
        assert!(state.diff.is_none());
    }

    #[test]
    fn commit_diff_follows_what_the_commit_takes() {
        for (line, want) in [
            ("git commit -m x", "--cached"),
            ("git commit -am x", "HEAD"),
            ("git commit --message a-b", "--cached"),
            ("git commit -m x src/a", "HEAD"),
            ("git commit --amend", "--cached HEAD^"),
        ] {
            let args = commit_diff_args(&words(line), "f");
            let start = args.iter().position(|a| a == "-U1000000").unwrap() + 1;
            let got = args[start..args.len() - 2].join(" ");
            assert_eq!(got, want, "{line}");
        }
    }

    #[test]
    fn commits_without_a_parent_are_previewed_against_nothing() {
        let repo = tempfile::tempdir().unwrap();
        let git = |args: &str| {
            let out = Command::new("git")
                .current_dir(repo.path())
                .args(words(args))
                .output()
                .unwrap();
            assert!(out.status.success(), "{args}");
        };
        let shows = |line: &str| {
            let lines = load_diff(ReviewKind::GitCommit, repo.path(), &words(line), "a").unwrap();
            assert!(lines.iter().any(|l| l.text == "+one"), "{line}");
        };
        git("init -q");
        std::fs::write(repo.path().join("a"), "one\n").unwrap();
        git("add a");
        shows("git commit -am x");
        git("-c user.email=t@t -c user.name=t -c commit.gpgsign=false commit -q -m x");
        shows("git commit --amend --no-edit");
    }

    #[test]
    fn pr_diff_names_the_merged_pr_or_gives_up() {
        let got = pr_diff_args(&words("gh -R o/r pr merge 5 --squash -b text"));
        assert_eq!(got.unwrap().join(" "), "pr diff --color=never --repo o/r 5");
        assert!(pr_diff_args(&words("gh pr merge -sd 5")).is_err());
    }

    #[test]
    fn approved_commit_is_diffed_and_run_with_the_real_git() {
        let repo = tempfile::tempdir().unwrap();
        let git = |args: &str| {
            let out = Command::new("git")
                .current_dir(repo.path())
                .args(words(args))
                .output()
                .unwrap();
            assert!(out.status.success(), "{args}");
        };
        git("init -q");
        git("config user.email t@t");
        git("config user.name t");
        git("config commit.gpgsign false");
        std::fs::write(repo.path().join("a"), "one\n").unwrap();
        git("add a");
        let argv = words("git commit -q -m x");
        let lines = load_diff(ReviewKind::GitCommit, repo.path(), &argv, "a").unwrap();
        assert!(lines.iter().any(|l| l.text == "+one"));
        let path = std::env::var_os("PATH").unwrap();
        let said = execute(1, repo.path(), &argv, &path, Path::new("none"));
        assert!(said.contains("git ran"), "{said}");
        git("rev-parse HEAD");

        std::fs::write(repo.path().join("a"), "two\n").unwrap();
        git("add a");
        let snapshot =
            WorkspaceManager::review_snapshot(ReviewKind::GitCommit, repo.path(), &argv).unwrap();
        let job = |job_snapshot: &str| Job::Run {
            id: 3,
            pane: 1,
            kind: ReviewKind::GitCommit,
            cwd: repo.path().to_path_buf(),
            argv: argv.clone(),
            snapshot: job_snapshot.to_string(),
            shims: "none".into(),
        };
        std::fs::write(repo.path().join("a"), "three\n").unwrap();
        git("add a");
        let Done::Tell { text, .. } = run_job(job(&snapshot)) else {
            panic!("expected a message");
        };
        assert!(text.contains(MOVED), "{text}");
        let Done::Diff { lines, .. } = run_job(Job::Diff {
            id: 3,
            path: "a".into(),
            kind: ReviewKind::GitCommit,
            cwd: repo.path().to_path_buf(),
            argv: argv.clone(),
            snapshot: snapshot.clone(),
        }) else {
            panic!("expected a diff");
        };
        assert_eq!(lines.unwrap_err(), MOVED);
        let now =
            WorkspaceManager::review_snapshot(ReviewKind::GitCommit, repo.path(), &argv).unwrap();
        let Done::Tell { text, .. } = run_job(job(&now)) else {
            panic!("expected a message");
        };
        assert!(text.contains("git ran"), "{text}");

        let refused = execute(2, repo.path(), &words("sh -c x"), &path, Path::new("none"));
        assert!(refused.contains("not run"), "{refused}");
    }
}
