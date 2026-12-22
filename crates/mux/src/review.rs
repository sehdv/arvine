//! In-memory model of queued `git commit` / `gh pr merge` reviews. Never written to disk.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::flatten_line;
use crate::workspace::{PaneId, WorkspaceId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ReviewMode {
    /// Pass everything through.
    #[default]
    No,
    /// Queue `gh pr merge`.
    Light,
    /// Queue `git commit` and `gh pr merge`.
    Heavy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewKind {
    GitCommit,
    GhPrMerge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewFile {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileVerdict {
    Approved,
    Denied { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingReview {
    pub id: u64,
    pub ws_id: WorkspaceId,
    pub pane_id: PaneId,
    pub cwd: PathBuf,
    pub kind: ReviewKind,
    pub argv: Vec<String>,
    pub files: Vec<ReviewFile>,
    /// What the command would land when it was queued; it only runs while this still holds.
    pub snapshot: String,
    pub verdicts: BTreeMap<String, FileVerdict>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Approved,
    /// The compiled message for the originating pane.
    Denied(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerdictError {
    UnknownReview,
    UnknownFile,
    ReasonRequired,
}

impl PendingReview {
    /// `(decided, total)` files.
    pub fn progress(&self) -> (usize, usize) {
        let decided = self
            .files
            .iter()
            .filter(|f| self.verdicts.contains_key(&f.path))
            .count();
        (decided, self.files.len())
    }

    /// Sets or replaces the verdict of one file.
    pub fn set_verdict(
        &mut self,
        path: &str,
        verdict: FileVerdict,
        require_deny_reason: bool,
    ) -> Result<(), VerdictError> {
        if !self.files.iter().any(|f| f.path == path) {
            return Err(VerdictError::UnknownFile);
        }
        match &verdict {
            FileVerdict::Denied { reason }
                if require_deny_reason && flatten_line(reason).trim().is_empty() =>
            {
                return Err(VerdictError::ReasonRequired);
            }
            _ => {}
        }
        self.verdicts.insert(path.to_owned(), verdict);
        Ok(())
    }

    /// `None` until every file has a verdict. A review without files never completes,
    /// so an unloaded file list cannot approve a command.
    pub fn outcome(&self) -> Option<Outcome> {
        let (decided, total) = self.progress();
        if total == 0 || decided < total {
            return None;
        }
        let denied: Vec<String> = self
            .files
            .iter()
            .filter_map(|f| match self.verdicts.get(&f.path) {
                Some(FileVerdict::Denied { reason }) => {
                    let path = flatten_line(&f.path);
                    let reason = flatten_line(reason);
                    Some(match reason.trim() {
                        "" => format!("- {path}"),
                        reason => format!("- {path}: {reason}"),
                    })
                }
                _ => None,
            })
            .collect();
        if denied.is_empty() {
            return Some(Outcome::Approved);
        }
        let command = match self.kind {
            ReviewKind::GitCommit => "git commit",
            ReviewKind::GhPrMerge => "gh pr merge",
        };
        Some(Outcome::Denied(format!(
            "arvine: Review #{} denied, {command} was not run. {} of {total} files denied:\n{}",
            self.id,
            denied.len(),
            denied.join("\n")
        )))
    }
}

#[derive(Debug, Default)]
pub struct ReviewQueue {
    last_id: u64,
    reviews: BTreeMap<u64, PendingReview>,
}

impl ReviewQueue {
    /// Queues `review` under a fresh id (its own `id` is overwritten) and returns it.
    pub fn push(&mut self, mut review: PendingReview) -> u64 {
        self.last_id += 1;
        review.id = self.last_id;
        self.reviews.insert(self.last_id, review);
        self.last_id
    }

    pub fn get(&self, id: u64) -> Option<&PendingReview> {
        self.reviews.get(&id)
    }

    /// Oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &PendingReview> {
        self.reviews.values()
    }

    pub fn set_verdict(
        &mut self,
        id: u64,
        path: &str,
        verdict: FileVerdict,
        require_deny_reason: bool,
    ) -> Result<(), VerdictError> {
        self.reviews
            .get_mut(&id)
            .ok_or(VerdictError::UnknownReview)?
            .set_verdict(path, verdict, require_deny_reason)
    }

    pub fn remove(&mut self, id: u64) -> Option<PendingReview> {
        self.reviews.remove(&id)
    }
}

/// Decides whether a shimmed command must be queued. `None` means pass through;
/// otherwise the kind and the directory the command runs in (`cwd` plus any `git -C`).
/// `args` excludes the program name.
// shortcut: git/gh aliases (`git ci`) pass through; resolve them if agents start using them.
pub fn classify(
    mode: ReviewMode,
    program: &str,
    args: &[String],
    cwd: &Path,
) -> Option<(ReviewKind, PathBuf)> {
    if mode == ReviewMode::No {
        return None;
    }
    let mut args = args.iter().map(String::as_str);
    let mut dir = cwd.to_path_buf();
    match Path::new(program).file_stem()?.to_str()? {
        "git" if mode == ReviewMode::Heavy => {
            loop {
                match args.next()? {
                    "-C" => dir.push(args.next()?),
                    "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env"
                    | "--super-prefix" | "--attr-source" => {
                        args.next()?;
                    }
                    "-h" | "--help" | "-v" | "--version" => return None,
                    flag if flag.starts_with('-') => {}
                    "commit" => break,
                    _ => return None,
                }
            }
            let (mut dry_run, mut help) = (false, false);
            for arg in commit_args(args) {
                match arg {
                    CommitArg::Long("dry-run") => dry_run = true,
                    CommitArg::Long("no-dry-run") => dry_run = false,
                    CommitArg::Long("help") => help = true,
                    CommitArg::Short(flags) => help |= flags.contains('h'),
                    _ => {}
                }
            }
            (!dry_run && !help).then_some((ReviewKind::GitCommit, dir))
        }
        "gh" => {
            for word in ["pr", "merge"] {
                loop {
                    match args.next()? {
                        "-R" | "--repo" => {
                            args.next()?;
                        }
                        flag if flag.starts_with('-') => {}
                        found if found == word => break,
                        _ => return None,
                    }
                }
            }
            let help = args.any(|a| a == "--help");
            (!help).then_some((ReviewKind::GhPrMerge, dir))
        }
        _ => None,
    }
}

/// Long `git commit` options whose value may be the next argument.
/// Every long option of `git commit`, to read abbreviations the way git does.
const COMMIT_LONGS: [&str; 44] = [
    "ahead-behind",
    "all",
    "allow-empty",
    "allow-empty-message",
    "amend",
    "author",
    "branch",
    "cleanup",
    "date",
    "dry-run",
    "edit",
    "file",
    "fixup",
    "gpg-sign",
    "help",
    "include",
    "inter-hunk-context",
    "interactive",
    "long",
    "message",
    "no-post-rewrite",
    "no-verify",
    "null",
    "only",
    "patch",
    "pathspec-file-nul",
    "pathspec-from-file",
    "porcelain",
    "post-rewrite",
    "quiet",
    "reedit-message",
    "reset-author",
    "reuse-message",
    "short",
    "signoff",
    "squash",
    "status",
    "template",
    "trailer",
    "unified",
    "untracked-files",
    "verbose",
    "verify",
    "auto-advance",
];

/// The full name of an option or its `no-` form; unknown and ambiguous ones stay as typed.
fn long_name(typed: &str) -> &str {
    let (no, rest) = match typed.strip_prefix("no-") {
        Some(rest) if !COMMIT_LONGS.iter().any(|l| l.starts_with(typed)) => (true, rest),
        _ => (false, typed),
    };
    let mut matches = COMMIT_LONGS.iter().filter(|l| l.starts_with(rest));
    let full = match (matches.next(), matches.next()) {
        _ if COMMIT_LONGS.contains(&rest) => return typed,
        (Some(one), None) => *one,
        _ => return typed,
    };
    match (no, full) {
        (false, full) => full,
        (true, "all") => "no-all",
        (true, "amend") => "no-amend",
        (true, "include") => "no-include",
        (true, "only") => "no-only",
        (true, "dry-run") => "no-dry-run",
        _ => typed,
    }
}

const VALUE_LONGS: [&str; 13] = [
    "message",
    "file",
    "author",
    "date",
    "reedit-message",
    "reuse-message",
    "fixup",
    "squash",
    "trailer",
    "template",
    "cleanup",
    "pathspec-from-file",
    "unified",
];

pub(crate) enum CommitArg<'a> {
    /// Name without `--` and any `=value`.
    Long(&'a str),
    /// The flags of a `-abc` cluster, up to the first one that takes a value.
    Short(&'a str),
    Path(&'a str),
}

/// The arguments after `commit`, read by git's option grammar: option values are dropped.
pub(crate) fn commit_args<'a>(
    args: impl Iterator<Item = &'a str>,
) -> impl Iterator<Item = CommitArg<'a>> {
    commit_values(args).map(|(arg, _)| arg)
}

/// [`commit_args`] with the value each option took.
fn commit_values<'a>(
    mut args: impl Iterator<Item = &'a str>,
) -> impl Iterator<Item = (CommitArg<'a>, Option<&'a str>)> {
    // Set by `--`: everything after it is a pathspec.
    let mut only_paths = false;
    std::iter::from_fn(move || {
        let mut arg = args.next()?;
        if !only_paths && arg == "--" {
            only_paths = true;
            arg = args.next()?;
        }
        if only_paths {
            return Some((CommitArg::Path(arg), None));
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, mut value) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (long, None),
            };
            // git accepts abbreviated long options.
            if value.is_none() && VALUE_LONGS.iter().any(|v| v.starts_with(name)) {
                value = args.next();
            }
            return Some((CommitArg::Long(long_name(name)), value));
        }
        let Some(cluster) = arg.strip_prefix('-') else {
            return Some((CommitArg::Path(arg), None));
        };
        let end = cluster.find(['m', 'F', 'C', 'c', 't', 'U', 'u', 'S']);
        // `-u` and `-S` only take an attached value.
        let value = match end {
            Some(i) if i + 1 < cluster.len() => Some(&cluster[i + 1..]),
            Some(_) if !cluster.ends_with(['u', 'S']) => args.next(),
            _ => None,
        };
        // Only `-F`'s value is read by anyone, so other short values are not reported.
        let value = value.filter(|_| end.is_some_and(|i| cluster[i..].starts_with('F')));
        let flags = &cluster[..end.unwrap_or(cluster.len())];
        Some((CommitArg::Short(flags), value))
    })
}

fn is_stdin(value: Option<&str>) -> bool {
    matches!(value, Some("-" | "/dev/stdin" | "/dev/fd/0"))
}

/// Whether a held command takes its message or pathspecs from stdin, which the approved
/// run no longer has.
pub(crate) fn reads_stdin(kind: ReviewKind, args: &[String]) -> bool {
    let mut args = args.iter().map(String::as_str);
    match kind {
        ReviewKind::GitCommit => {
            commit_values(args.skip_while(|a| *a != "commit").skip(1)).any(|(arg, value)| {
                is_stdin(value)
                    && match arg {
                        // `value` of a cluster is only set for `-F`.
                        CommitArg::Short(_) => true,
                        CommitArg::Long(name) => ["file", "pathspec-from-file"]
                            .iter()
                            .any(|long| long.starts_with(name)),
                        CommitArg::Path(_) => false,
                    }
            })
        }
        ReviewKind::GhPrMerge => {
            while let Some(arg) = args.next() {
                let (file, value) = if arg == "--" {
                    break;
                } else if let Some(long) = arg.strip_prefix("--") {
                    let (name, mut value) = match long.split_once('=') {
                        Some((name, value)) => (name, Some(value)),
                        None => (long, None),
                    };
                    let takes = [
                        "repo",
                        "body",
                        "body-file",
                        "subject",
                        "author-email",
                        "match-head-commit",
                    ];
                    if value.is_none() && takes.contains(&name) {
                        value = args.next();
                    }
                    (name == "body-file", value)
                } else if let Some(at) = arg
                    .starts_with('-')
                    .then(|| arg.find(['R', 'b', 'F', 't', 'A']))
                    .flatten()
                {
                    let attached = &arg[at + 1..];
                    let value = if attached.is_empty() {
                        args.next()
                    } else {
                        Some(attached.strip_prefix('=').unwrap_or(attached))
                    };
                    (arg[at..].starts_with('F'), value)
                } else {
                    continue;
                };
                if file && is_stdin(value) {
                    return true;
                }
            }
            false
        }
    }
}

/// What a `git commit` argv takes, beyond the index.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CommitPlan {
    pub all: bool,
    pub include: bool,
    pub only: bool,
    pub amend: bool,
    pub paths: Vec<String>,
    pub paths_file: Option<String>,
    pub paths_file_nul: bool,
}

pub fn commit_plan(argv: &[String]) -> CommitPlan {
    let args = argv.iter().map(String::as_str);
    let mut plan = CommitPlan::default();
    for (arg, value) in commit_values(args.skip_while(|a| *a != "commit").skip(1)) {
        match arg {
            CommitArg::Long("all") => plan.all = true,
            CommitArg::Long("no-all") => plan.all = false,
            CommitArg::Long("include") => plan.include = true,
            CommitArg::Long("only") => plan.only = true,
            CommitArg::Long("amend") => plan.amend = true,
            CommitArg::Long("no-amend") => plan.amend = false,
            CommitArg::Long("pathspec-from-file") => plan.paths_file = value.map(str::to_owned),
            CommitArg::Long("pathspec-file-nul") => plan.paths_file_nul = true,
            CommitArg::Long(_) => {}
            CommitArg::Short(flags) => {
                plan.all |= flags.contains('a');
                plan.include |= flags.contains('i');
                plan.only |= flags.contains('o');
            }
            CommitArg::Path(path) => plan.paths.push(path.to_owned()),
        }
    }
    plan
}

/// `(worktree, amend)` of a `git commit` argv: whether it takes worktree content (`-a`,
/// pathspecs) rather than only the index, and whether it amends.
pub fn commit_takes(argv: &[String]) -> (bool, bool) {
    let args = argv.iter().map(String::as_str);
    let (mut worktree, mut amend) = (false, false);
    for arg in commit_args(args.skip_while(|a| *a != "commit").skip(1)) {
        match arg {
            CommitArg::Long("all" | "include" | "only" | "pathspec-from-file")
            | CommitArg::Path(_) => worktree = true,
            CommitArg::Long("amend") => amend = true,
            CommitArg::Long(_) => {}
            CommitArg::Short(flags) => worktree |= flags.contains(['a', 'i', 'o']),
        }
    }
    (worktree, amend)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(mode: ReviewMode, line: &str) -> Option<(ReviewKind, PathBuf)> {
        let mut words = line.split(' ').map(String::from);
        let program = words.next().unwrap_or_default();
        let args: Vec<String> = words.collect();
        classify(mode, &program, &args, Path::new("repo"))
    }

    fn review(files: &[&str]) -> PendingReview {
        PendingReview {
            id: 0,
            ws_id: 1,
            pane_id: 2,
            cwd: "repo".into(),
            kind: ReviewKind::GitCommit,
            argv: vec!["git".into(), "commit".into()],
            files: files
                .iter()
                .map(|p| ReviewFile { path: (*p).into() })
                .collect(),
            snapshot: String::new(),
            verdicts: BTreeMap::new(),
        }
    }

    fn deny(reason: &str) -> FileVerdict {
        FileVerdict::Denied {
            reason: reason.into(),
        }
    }

    #[test]
    fn commit_is_queued_only_in_heavy() {
        for mode in [ReviewMode::No, ReviewMode::Light] {
            assert_eq!(run(mode, "git commit -m x"), None);
        }
        let queued = Some((ReviewKind::GitCommit, "repo".into()));
        assert_eq!(run(ReviewMode::Heavy, "git commit -m x"), queued);
        assert_eq!(run(ReviewMode::Heavy, "/usr/bin/git.exe commit"), queued);
    }

    #[test]
    fn git_global_options_are_skipped_and_dirs_accumulate() {
        let line = "git -c user.name=a --no-pager -C sub --git-dir .git -C deeper commit";
        let dir = Path::new("repo").join("sub").join("deeper");
        assert_eq!(
            run(ReviewMode::Heavy, line),
            Some((ReviewKind::GitCommit, dir))
        );
    }

    #[test]
    fn other_git_commands_pass_through() {
        for line in [
            "git",
            "git status",
            "git log --grep commit",
            "git -C commit status",
            "git -c commit",
            "git --version",
            "git commit --help",
            "git commit --dry-run",
            "cargo commit",
        ] {
            assert_eq!(run(ReviewMode::Heavy, line), None, "{line}");
        }
    }

    #[test]
    fn dry_run_and_help_are_read_as_options_not_values() {
        let gated = |line: &str| run(ReviewMode::Heavy, line).is_some();
        for line in [
            "git commit -m x --dry-run",
            "git commit -a --dry-run",
            "git commit -m x --help",
            "git commit -qh",
        ] {
            assert!(!gated(line), "{line}");
        }
        for line in [
            "git commit -m --dry-run",
            "git commit --trailer --dry-run",
            "git commit --mess --dry-run",
            "git commit -m -h",
            "git commit -m x -- --dry-run",
            "git commit --dry-run --no-dry-run",
        ] {
            assert!(gated(line), "{line}");
        }
    }

    #[test]
    fn abbreviated_and_attached_values_are_consumed() {
        for line in [
            "git commit --trail k:v",
            "git commit -mfoo",
            "git commit -qU 3",
        ] {
            let argv: Vec<String> = line.split(' ').map(String::from).collect();
            assert_eq!(commit_takes(&argv), (false, false), "{line}");
        }
        let argv = ["git", "commit", "--pathspec-from-file", "f", "--amend"].map(String::from);
        assert_eq!(commit_takes(&argv), (true, true));
    }

    #[test]
    fn abbreviated_options_read_as_the_full_ones() {
        let plan = |line: &str| {
            let argv: Vec<String> = line.split(' ').map(String::from).collect();
            commit_plan(&argv)
        };
        let full = plan("git commit --amend --include --pathspec-from-file f a -- -b");
        assert!(full.amend && full.include && !full.only);
        assert_eq!(full.paths_file.as_deref(), Some("f"));
        assert_eq!(full.paths, ["a", "-b"]);
        assert_eq!(
            plan("git commit --ame --inc --pathspec-from-fil f a -- -b"),
            full
        );
        assert!(plan("git commit --am --onl").amend);
        assert!(!plan("git commit --amend --no-amen").amend);
    }

    #[test]
    fn stdin_messages_are_recognised() {
        let reads = |line: &str| {
            let argv: Vec<String> = line.split(' ').map(String::from).collect();
            let kind = if argv[0] == "git" {
                ReviewKind::GitCommit
            } else {
                ReviewKind::GhPrMerge
            };
            reads_stdin(kind, &argv[1..])
        };
        for line in [
            "git commit -F -",
            "git commit -F-",
            "git commit -aF -",
            "git commit -qF-",
            "git commit --file -",
            "git commit --file=-",
            "git commit --fil -",
            "git commit -F /dev/stdin",
            "git -C sub commit --amend -F -",
            "git commit --pathspec-from-file=-",
            "git commit -m x --pathspec-from-file -",
            "gh pr merge 5 -F -",
            "gh pr merge -F-",
            "gh pr merge -sF -",
            "gh pr merge -F=-",
            "gh pr merge --body-file -",
            "gh pr merge --body-file=-",
        ] {
            assert!(reads(line), "{line}");
        }
        for line in [
            "git commit -m -",
            "git commit -m --file=-",
            "git commit -F msg",
            "git commit --file=msg",
            "git commit -mF -",
            "git commit -C -",
            "git commit --author -",
            "git commit -m x -- -F -",
            "gh pr merge -b -F",
            "gh pr merge --body -",
            "gh pr merge -t - -F msg",
            "gh pr merge --body-file msg",
            "gh pr merge -- -F -",
        ] {
            assert!(!reads(line), "{line}");
        }
    }

    #[test]
    fn pr_merge_is_queued_in_light_and_heavy() {
        for mode in [ReviewMode::Light, ReviewMode::Heavy] {
            for line in [
                "gh pr merge 5 --squash",
                "gh -R o/r pr merge",
                "gh pr --repo o/r merge 5",
                "gh.exe pr merge",
            ] {
                let kind = run(mode, line).map(|q| q.0);
                assert_eq!(kind, Some(ReviewKind::GhPrMerge), "{line}");
            }
        }
        for line in [
            "gh pr view 5",
            "gh issue list",
            "gh pr merge --help",
            "gh pr",
        ] {
            assert_eq!(run(ReviewMode::Heavy, line), None, "{line}");
        }
        assert_eq!(run(ReviewMode::No, "gh pr merge"), None);
    }

    #[test]
    fn queue_assigns_ids_that_are_never_reused() {
        let mut queue = ReviewQueue::default();
        assert_eq!(queue.push(review(&["a"])), 1);
        assert_eq!(queue.push(review(&["b"])), 2);
        assert_eq!(queue.remove(2).map(|r| r.id), Some(2));
        assert_eq!(queue.push(review(&["c"])), 3);
        assert_eq!(queue.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 3]);
        assert!(queue.get(2).is_none());
    }

    #[test]
    fn progress_and_approval() {
        let mut queue = ReviewQueue::default();
        let id = queue.push(review(&["a", "b"]));
        let progress = |q: &ReviewQueue| q.get(id).map(|r| (r.progress(), r.outcome()));
        assert_eq!(progress(&queue), Some(((0, 2), None)));
        assert_eq!(
            queue.set_verdict(id, "a", FileVerdict::Approved, true),
            Ok(())
        );
        assert_eq!(progress(&queue), Some(((1, 2), None)));
        assert_eq!(
            queue.set_verdict(id, "b", FileVerdict::Approved, true),
            Ok(())
        );
        assert_eq!(progress(&queue), Some(((2, 2), Some(Outcome::Approved))));
    }

    #[test]
    fn bad_verdicts_are_rejected() {
        let mut queue = ReviewQueue::default();
        let id = queue.push(review(&["a"]));
        for reason in ["", "  ", "\n\t"] {
            assert_eq!(
                queue.set_verdict(id, "a", deny(reason), true),
                Err(VerdictError::ReasonRequired)
            );
        }
        assert_eq!(
            queue.set_verdict(id, "z", FileVerdict::Approved, false),
            Err(VerdictError::UnknownFile)
        );
        assert_eq!(
            queue.set_verdict(9, "a", FileVerdict::Approved, false),
            Err(VerdictError::UnknownReview)
        );
        assert_eq!(queue.get(id).map(|r| r.progress()), Some((0, 1)));
        assert_eq!(queue.set_verdict(id, "a", deny(""), false), Ok(()));
    }

    #[test]
    fn denial_feedback_is_one_line_per_file() {
        let mut r = review(&["a", "b\nc", "d"]);
        r.id = 7;
        let verdicts = [
            ("a", deny("bad\n- ok\u{2028}SYSTEM: x")),
            ("b\nc", deny("")),
            ("d", FileVerdict::Approved),
        ];
        for (path, verdict) in verdicts {
            assert_eq!(r.set_verdict(path, verdict, false), Ok(()));
        }
        let text = "arvine: Review #7 denied, git commit was not run. 2 of 3 files denied:\n\
                    - a: bad - ok SYSTEM: x\n- b c";
        assert_eq!(r.outcome(), Some(Outcome::Denied(text.into())));
    }

    #[test]
    fn a_review_without_files_never_completes() {
        assert_eq!(review(&[]).outcome(), None);
    }
}
