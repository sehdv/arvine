//! Review queue, worktree staleness and pane-to-worktree attribution on the manager.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::{PaneId, WorkspaceId, WorkspaceManager};
use crate::git::WorktreeInfo;
use crate::review::{
    commit_takes, FileVerdict, PendingReview, ReviewFile, ReviewKind, ReviewMode, VerdictError,
};

impl WorkspaceManager {
    pub fn review_mode(&self) -> ReviewMode {
        self.review_mode
    }

    pub fn set_review_mode(&mut self, mode: ReviewMode) {
        self.review_mode = mode;
    }

    /// Oldest first.
    pub fn reviews(&self) -> impl Iterator<Item = &PendingReview> {
        self.review_queue.iter()
    }

    pub fn review(&self, id: u64) -> Option<&PendingReview> {
        self.review_queue.get(id)
    }

    /// Id of the pending review of this exact command from this pane and directory.
    pub fn pending_review(&self, pane_id: PaneId, cwd: &Path, argv: &[String]) -> Option<u64> {
        self.reviews()
            .find(|r| r.pane_id == pane_id && r.cwd == cwd && r.argv == argv)
            .map(|r| r.id)
    }

    /// Queues `review` unless the same pane and directory already wait on the same argv and
    /// content; a review of content that has since moved is replaced. Returns the id.
    pub fn queue_review(&mut self, review: PendingReview) -> u64 {
        if let Some(id) = self.pending_review(review.pane_id, &review.cwd, &review.argv) {
            if self
                .review(id)
                .is_some_and(|r| r.snapshot == review.snapshot)
            {
                return id;
            }
            self.review_queue.remove(id);
        }
        let id = self.review_queue.push(review);
        self.bump();
        id
    }

    pub fn set_review_verdict(
        &mut self,
        id: u64,
        path: &str,
        verdict: FileVerdict,
        require_deny_reason: bool,
    ) -> Result<(), VerdictError> {
        self.review_queue
            .set_verdict(id, path, verdict, require_deny_reason)?;
        self.bump();
        Ok(())
    }

    pub fn remove_review(&mut self, id: u64) -> Option<PendingReview> {
        let removed = self.review_queue.remove(id);
        if removed.is_some() {
            self.bump();
        }
        removed
    }

    /// Identifies what `argv` (program first) would land right now: branch, HEAD and the diff
    /// for a commit, the PR head for a merge. Blocks on git or gh: call off the lock.
    pub fn review_snapshot(
        kind: ReviewKind,
        cwd: &Path,
        argv: &[String],
    ) -> Result<String, String> {
        let args = argv.get(1..).unwrap_or_default();
        match kind {
            ReviewKind::GitCommit => commit_snapshot(cwd, args),
            ReviewKind::GhPrMerge => merge_snapshot(cwd, args),
        }
    }

    /// The workspace's worktree list no longer matches the disk; wakes the UI.
    pub fn mark_worktrees_stale(&mut self, ws_id: WorkspaceId) {
        self.stale_worktrees.insert(ws_id);
        self.bump();
    }

    /// True once per `mark_worktrees_stale`; the caller then lists the worktrees again.
    pub fn take_worktrees_stale(&mut self, ws_id: WorkspaceId) -> bool {
        self.stale_worktrees.remove(&ws_id)
    }

    /// The worktree holding the pane's live directory; the deepest one when they nest.
    pub fn pane_worktree(&self, ws_id: WorkspaceId, pane_id: PaneId) -> Option<&WorktreeInfo> {
        let ws = self.workspaces.get(&ws_id)?;
        let cwd = &ws.panes.get(&pane_id)?.cwd;
        ws.worktrees
            .iter()
            .filter(|w| cwd.starts_with(&w.path))
            .max_by_key(|w| w.path.components().count())
    }
}

fn git(cwd: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed to run git: {e}"))
}

/// Files a queued command would land. `cwd` is where the command was typed, `dir` adds any
/// `git -C`, `args` excludes the program. Blocks on git: call off the lock.
pub(crate) fn review_files(
    kind: ReviewKind,
    cwd: &Path,
    dir: &Path,
    args: &[String],
) -> Result<Vec<ReviewFile>, String> {
    let paths = match kind {
        ReviewKind::GitCommit => commit_files(cwd, args)?.0,
        ReviewKind::GhPrMerge => merge_files(dir, args)?,
    };
    Ok(paths.into_iter().map(|path| ReviewFile { path }).collect())
}

fn commit_snapshot(cwd: &Path, args: &[String]) -> Result<String, String> {
    let (_, paths) = commit_files(cwd, args)?;
    let (worktree, _) = commit_takes(args);
    let at = args
        .iter()
        .position(|a| a == "commit")
        .ok_or("not a git commit")?;
    let globals: Vec<&str> = args[..at].iter().map(String::as_str).collect();
    let run = |rest: &[&str]| git(cwd, &[&globals[..], rest].concat());
    let text = |out: std::process::Output| String::from_utf8_lossy(&out.stdout).into_owned();
    // Both are empty, not errors, on an unborn or detached HEAD.
    let mut snapshot = text(run(&["symbolic-ref", "-q", "HEAD"])?);
    snapshot += &text(run(&["rev-parse", "-q", "--verify", "HEAD"])?);
    // `--full-index` names the content of binary and worktree files too.
    let base = ["diff", "--no-ext-diff", "--no-textconv", "--full-index"];
    let specs: Vec<String> = paths.iter().map(|p| format!(":(top,literal){p}")).collect();
    let mut diffs = vec![[&base[..], &["--cached"]].concat()];
    if worktree || interactive(&args[at + 1..]) {
        diffs.push(base.to_vec());
    }
    for mut diff in diffs {
        if worktree && !specs.is_empty() {
            diff.push("--");
            diff.extend(specs.iter().map(String::as_str));
        }
        let out = run(&diff)?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(format!("cannot snapshot the commit: {}", stderr.trim()));
        }
        snapshot += &text(out);
    }
    Ok(snapshot)
}

/// The PR head as `gh` reports it, else the local HEAD the file list then came from.
fn merge_snapshot(dir: &Path, args: &[String]) -> Result<String, String> {
    let diff = pr_diff_args(args)?;
    let mut view = vec!["pr", "view", "--json", "headRefOid", "--jq", ".headRefOid"];
    view.extend(&diff[3..]);
    if let Some(oid) = gh_files(dir, &view).first() {
        return Ok(format!("pr {oid}"));
    }
    let head = git(dir, &["rev-parse", "-q", "--verify", "HEAD"])?;
    Ok(format!("local {}", String::from_utf8_lossy(&head.stdout)))
}

/// Asks git itself, so `-a`, pathspecs and `--amend` count exactly as in the real commit.
/// Returns the files and every path they touch (renames add the old name).
fn commit_files(cwd: &Path, args: &[String]) -> Result<(Vec<String>, Vec<String>), String> {
    // These would turn the listing below into a real commit.
    if args
        .iter()
        .any(|a| a.starts_with("--no-dr") || a.starts_with("--no-po"))
    {
        return Err("cannot review a commit that negates --dry-run or --porcelain".into());
    }
    let at = args
        .iter()
        .position(|a| a == "commit")
        .ok_or("not a git commit")?;
    // A dry run cannot tell what an interactive commit will pick.
    if interactive(&args[at + 1..]) {
        return Ok((vec!["(interactive)".to_owned()], Vec::new()));
    }
    let mut list: Vec<&str> = args.iter().map(String::as_str).collect();
    // `--dry-run` comes first so a shimmed git (nested app) passes it through.
    list.splice(at + 1..at + 1, ["--dry-run", "--porcelain", "-z"]);
    let out = git(cwd, &list)?;
    // 1 is "nothing to commit".
    if !matches!(out.status.code(), Some(0 | 1)) {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("cannot list files to commit: {}", stderr.trim()));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut records = text.split('\0');
    let (mut files, mut old) = (Vec::new(), Vec::new());
    while let Some(record) = records.next() {
        let (Some(status), Some(path)) = (record.get(..2), record.get(3..)) else {
            continue;
        };
        if status.starts_with(['R', 'C']) {
            old.extend(records.next().map(str::to_owned));
        }
        if !status.starts_with([' ', '?', '!']) {
            files.push(path.to_owned());
        }
    }
    let paths = [&files[..], &old[..]].concat();
    Ok((files, paths))
}

/// `-p`, `--patch` or `--interactive` among the arguments after `commit`.
fn interactive(args: &[String]) -> bool {
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--" => break,
            "--message" | "--file" | "--reuse-message" | "--reedit-message" | "--template" => {
                args.next();
            }
            long if long.starts_with("--") => {
                if long.starts_with("--int") || long.starts_with("--patc") {
                    return true;
                }
            }
            _ => {
                let Some(cluster) = arg.strip_prefix('-') else {
                    continue;
                };
                // From the first flag that takes a value on, the cluster is that value.
                let end = cluster.find(|c| "mFCctuS".contains(c));
                if cluster[..end.unwrap_or(cluster.len())].contains('p') {
                    return true;
                }
                let last = end.filter(|i| i + 1 == cluster.len());
                if last.is_some_and(|i| !matches!(&cluster[i..], "u" | "S")) {
                    args.next();
                }
            }
        }
    }
    false
}

/// The `gh pr diff` arguments for the PR a `gh pr merge` command names.
fn pr_diff_args(args: &[String]) -> Result<Vec<&str>, String> {
    let mut args = args.iter().map(String::as_str);
    let (mut words, mut repo, mut flags) = (Vec::new(), None, true);
    while let Some(arg) = args.next() {
        if !flags || !arg.starts_with('-') {
            words.push(arg);
        } else if arg == "--" {
            flags = false;
        } else if let Some(long) = arg.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (long, None),
            };
            match name {
                "repo" => repo = value.or_else(|| args.next()),
                "body" | "body-file" | "subject" | "author-email" | "match-head-commit" => {
                    if value.is_none() {
                        args.next();
                    }
                }
                _ => {}
            }
        } else if let Some(at) = arg.find(['R', 'b', 'F', 't', 'A']) {
            let attached = arg[at + 1..].trim_start_matches('=');
            let value = if attached.is_empty() {
                args.next()
            } else {
                Some(attached)
            };
            if arg[at..].starts_with('R') {
                repo = value;
            }
        }
    }
    // The first two words are `pr merge`.
    let selector = words.get(2).copied();
    if [selector, repo]
        .iter()
        .flatten()
        .any(|v| v.starts_with('-'))
    {
        return Err("cannot review a merge whose PR or repo starts with '-'".into());
    }
    let mut diff = vec!["pr", "diff", "--name-only"];
    if let Some(repo) = repo {
        diff.extend(["--repo", repo]);
    }
    diff.extend(selector);
    Ok(diff)
}

/// Runs `gh` for at most ten seconds; empty when it is missing, fails or stalls.
/// Blocks: call from a plain or `spawn_blocking` thread.
fn gh_files(dir: &Path, args: &[&str]) -> Vec<String> {
    let mut gh = tokio::process::Command::new("gh");
    gh.current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    // Its own runtime: the app's threads that recheck a snapshot have none.
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return Vec::new();
    };
    let run = async { tokio::time::timeout(Duration::from_secs(10), gh.output()).await };
    match runtime.block_on(run) {
        Ok(Ok(out)) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// Files of the checked-out branch against the default branch.
fn branch_files(dir: &Path) -> Result<Vec<String>, String> {
    for base in [
        "origin/HEAD",
        "origin/main",
        "origin/master",
        "main",
        "master",
    ] {
        let range = format!("{base}...HEAD");
        let out = git(dir, &["diff", "--name-only", "-z", &range, "--"])?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout)
                .split('\0')
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect());
        }
    }
    Ok(Vec::new())
}

/// Never empty: a merge must neither slip through unreviewed nor be blocked for good.
fn merge_files(dir: &Path, args: &[String]) -> Result<Vec<String>, String> {
    let mut files = gh_files(dir, &pr_diff_args(args)?);
    if files.is_empty() {
        files = branch_files(dir)?;
    }
    if files.is_empty() {
        files.push("(no file list)".to_owned());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn merge_command_names_the_pr_and_repo_to_diff() {
        for (line, want) in [
            ("pr merge", ""),
            ("pr merge 5 --squash -d", "5"),
            ("pr merge -sb text feat/x", "feat/x"),
            ("pr merge --body 9 --subject=s 5", "5"),
            ("-R o/r pr merge 5", "--repo o/r 5"),
            (
                "pr merge https://x/pull/5 --repo=o/r",
                "--repo o/r https://x/pull/5",
            ),
            ("pr -Ro/r merge -t=title", "--repo o/r"),
        ] {
            let args = words(line);
            let got = pr_diff_args(&args).map(|a| a[3..].join(" "));
            assert_eq!(got.as_deref(), Ok(want), "{line}");
        }
        for line in ["pr merge -- -x", "pr merge --repo -x 5", "pr merge -R=-x"] {
            assert!(pr_diff_args(&words(line)).is_err(), "{line}");
        }
    }

    #[test]
    fn interactive_commits_are_detected() {
        for line in [
            "-p",
            "-ap",
            "--patch",
            "--interactive",
            "-m x --inter",
            "-q -pm x",
        ] {
            assert!(interactive(&words(line)), "{line}");
        }
        for line in [
            "-am x",
            "-m -p",
            "-mpatch",
            "-uno",
            "--pathspec-from-file=f",
            "-- -p",
        ] {
            assert!(!interactive(&words(line)), "{line}");
        }
    }
}
