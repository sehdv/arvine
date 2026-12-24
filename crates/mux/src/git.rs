use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiffStat {
    pub path: String,
    pub insertions: usize,
    pub deletions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitSummary {
    pub branch: Option<String>,
    pub insertions: usize,
    pub deletions: usize,
    pub files: Vec<FileDiffStat>,
    pub unified_diff: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeAllocation {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub isolated: bool,
}

/// Generous, because killing `worktree add` mid-checkout leaves a partial worktree behind.
const GIT_TIMEOUT: Duration = Duration::from_secs(120);

fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut git = Command::new("git");
    git.arg("-C").arg(cwd).args(args);
    let out = output_with_timeout(&mut git, GIT_TIMEOUT)
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git {:?} exited with {}", args, out.status)
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn sanitize_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "session".to_string()
    } else {
        out.chars().take(48).collect()
    }
}

pub fn repo_toplevel(cwd: &Path) -> Option<PathBuf> {
    run_git(cwd, &["rev-parse", "--show-toplevel"])
        .ok()
        .map(PathBuf::from)
}

/// Absolute `(git dir, common git dir)`; they differ only inside a linked worktree.
fn git_dirs(cwd: &Path) -> Option<(PathBuf, PathBuf)> {
    let args = [
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
    ];
    let out = run_git(cwd, &args).ok()?;
    let (dir, common) = out.split_once('\n')?;
    Some((PathBuf::from(dir), PathBuf::from(common)))
}

/// The main checkout, or the git directory itself where there is none to find (bare, or a
/// linked worktree of a separate git dir).
pub fn primary_repo_root(cwd: &Path) -> Option<PathBuf> {
    let (dir, common) = git_dirs(cwd)?;
    if common.ends_with(".git") {
        return common.parent().map(Path::to_path_buf);
    }
    // `worktree list` reports a separate git dir, not its checkout, as the main entry.
    if dir == common {
        if let Some(top) = repo_toplevel(cwd) {
            return Some(top);
        }
    }
    list_worktrees(cwd).ok()?.into_iter().next().map(|w| w.path)
}

pub fn allocate_worktree(repo_dir: &Path, slug: &str) -> Result<WorktreeAllocation, String> {
    let Some(root) = primary_repo_root(repo_dir) else {
        return Ok(WorktreeAllocation {
            path: repo_dir.to_path_buf(),
            branch: None,
            isolated: false,
        });
    };
    // Run from the caller's directory so HEAD is the caller's, not the main checkout's.
    add_new_branch(repo_dir, &root, slug, "HEAD")
}

/// Like [`allocate_worktree`], but branching from the local or remote-tracking branch `base`.
pub fn allocate_worktree_from(
    repo_dir: &Path,
    slug: &str,
    base: &str,
) -> Result<WorktreeAllocation, String> {
    let root =
        primary_repo_root(repo_dir).ok_or_else(|| "not inside a git repository".to_string())?;
    // The full ref can never be read as an option or as some other revision syntax.
    let start = branch_ref(&root, base).ok_or_else(|| format!("no such branch: '{base}'"))?;
    add_new_branch(repo_dir, &root, slug, &start)
}

/// Checks the existing local branch `branch` out into a new worktree.
pub fn checkout_worktree(repo_dir: &Path, branch: &str) -> Result<WorktreeAllocation, String> {
    let root =
        primary_repo_root(repo_dir).ok_or_else(|| "not inside a git repository".to_string())?;
    if branch.starts_with('-') || !ref_exists(&root, &format!("refs/heads/{branch}")) {
        return Err(format!("no such local branch: '{branch}'"));
    }
    let short = branch.strip_prefix("arvine/").unwrap_or(branch);
    let wt_dir = new_worktree_dir(&root, &sanitize_slug(short))?;
    let wt_str = wt_dir.to_string_lossy().to_string();
    run_git(repo_dir, &["worktree", "add", &wt_str, branch])?;
    Ok(WorktreeAllocation {
        path: wt_dir,
        branch: Some(branch.to_string()),
        isolated: true,
    })
}

fn ref_exists(cwd: &Path, full_ref: &str) -> bool {
    run_git(cwd, &["show-ref", "--verify", "--quiet", full_ref]).is_ok()
}

/// The full ref of the local, else remote-tracking, branch called `name`.
fn branch_ref(cwd: &Path, name: &str) -> Option<String> {
    ["refs/heads/", "refs/remotes/"]
        .iter()
        .map(|prefix| format!("{prefix}{name}"))
        .find(|r| ref_exists(cwd, r))
}

/// The (not yet existing) directory for a new worktree, with its parent created.
fn new_worktree_dir(root: &Path, clean: &str) -> Result<PathBuf, String> {
    let repo_name = root.file_name().and_then(|n| n.to_str()).unwrap_or("repo");
    let parent = root
        .parent()
        .unwrap_or(root)
        .join(format!("{repo_name}-wt"));
    let wt_dir = parent.join(format!("arvine-{clean}"));
    if wt_dir.exists() {
        return Err(format!(
            "worktree directory already exists: {}",
            wt_dir.display()
        ));
    }
    std::fs::create_dir_all(&parent)
        .map_err(|e| format!("create worktree dir {}: {e}", parent.display()))?;
    Ok(wt_dir)
}

fn add_new_branch(
    repo_dir: &Path,
    root: &Path,
    slug: &str,
    start: &str,
) -> Result<WorktreeAllocation, String> {
    let clean = sanitize_slug(slug);
    // legacy wire name: shared with out-of-repo plugin (existing worktrees keep this prefix)
    let branch = format!("arvine/{clean}");
    let ref_name = format!("refs/heads/{branch}");
    if ref_exists(root, &ref_name) {
        return Err(format!(
            "branch '{branch}' already exists; pick another name"
        ));
    }

    let wt_dir = new_worktree_dir(root, &clean)?;
    let wt_str = wt_dir.to_string_lossy().to_string();
    run_git(
        repo_dir,
        &[
            "worktree",
            "add",
            "--no-track",
            "-b",
            &branch,
            &wt_str,
            start,
        ],
    )?;
    Ok(WorktreeAllocation {
        path: wt_dir,
        branch: Some(branch),
        isolated: true,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub bare: bool,
    pub detached: bool,
    pub locked: bool,
    pub prunable: bool,
    pub is_main: bool,
}

pub fn parse_worktree_porcelain(raw: &str) -> Vec<WorktreeInfo> {
    let mut out = Vec::new();
    let normalized = raw.replace("\r\n", "\n");
    for block in normalized.split("\n\n") {
        let block = block.trim();
        if block.is_empty() {
            continue;
        }
        let mut path: Option<PathBuf> = None;
        let mut head: Option<String> = None;
        let mut branch: Option<String> = None;
        let mut bare = false;
        let mut detached = false;
        let mut locked = false;
        let mut prunable = false;
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                path = Some(PathBuf::from(p.trim()));
            } else if let Some(h) = line.strip_prefix("HEAD ") {
                head = Some(h.trim().to_string());
            } else if let Some(b) = line.strip_prefix("branch ") {
                let b = b.trim();
                branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
            } else if line == "bare" {
                bare = true;
            } else if line == "detached" {
                detached = true;
            } else if line == "locked" || line.starts_with("locked ") {
                locked = true;
            } else if line == "prunable" || line.starts_with("prunable ") {
                prunable = true;
            }
        }
        if let Some(path) = path {
            let is_main = out.is_empty();
            out.push(WorktreeInfo {
                path,
                head,
                branch,
                bare,
                detached,
                locked,
                prunable,
                is_main,
            });
        }
    }
    out
}

pub fn list_worktrees(cwd: &Path) -> Result<Vec<WorktreeInfo>, String> {
    let out = run_git(cwd, &["worktree", "list", "--porcelain"])?;
    Ok(parse_worktree_porcelain(&out))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeStatus {
    /// Commits on this worktree's HEAD that the default branch lacks.
    pub ahead: usize,
    pub behind: usize,
    /// Uncommitted line counts in tracked files.
    pub insertions: usize,
    pub deletions: usize,
}

/// Local `main`, else the remote's default branch, else local `master`, as a full ref.
pub fn default_branch(cwd: &Path) -> Option<String> {
    let main = "refs/heads/main".to_string();
    if ref_exists(cwd, &main) {
        return Some(main);
    }
    run_git(
        cwd,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )
    .ok()
    .filter(|r| ref_exists(cwd, r))
    .or_else(|| branch_ref(cwd, "master"))
}

/// Parses `rev-list --left-right --count base...HEAD` into `(ahead, behind)`.
pub fn parse_ahead_behind(raw: &str) -> Option<(usize, usize)> {
    let mut counts = raw.split_whitespace().map(|n| n.parse::<usize>().ok());
    let behind = counts.next()??;
    let ahead = counts.next()??;
    Some((ahead, behind))
}

/// Counts are zero where there is nothing to compare: no default branch or no commit yet.
pub fn worktree_status(path: &Path) -> Result<WorktreeStatus, String> {
    // Fails for a missing or bare worktree, so that is not reported as clean.
    run_git(path, &["rev-parse", "--show-toplevel"])?;
    let mut status = WorktreeStatus::default();
    if run_git(path, &["rev-parse", "--verify", "HEAD"]).is_err() {
        return Ok(status);
    }
    if let Some(base) = default_branch(path) {
        let range = format!("{base}...HEAD");
        let raw = run_git(path, &["rev-list", "--left-right", "--count", &range])?;
        (status.ahead, status.behind) =
            parse_ahead_behind(&raw).ok_or_else(|| format!("unexpected rev-list output: {raw}"))?;
    }
    let numstat = run_git(
        path,
        &[
            "diff",
            "HEAD",
            "--numstat",
            "-l1000",
            "--no-ext-diff",
            "--no-relative",
            "--",
        ],
    )?;
    for line in numstat.lines() {
        // Binary files show "-" and count as zero.
        let mut counts = line.split('\t').map(|n| n.parse::<usize>().unwrap_or(0));
        status.insertions += counts.next().unwrap_or(0);
        status.deletions += counts.next().unwrap_or(0);
    }
    Ok(status)
}

pub fn remove_worktree(cwd: &Path, target: &Path, force: bool) -> Result<(), String> {
    let root = primary_repo_root(cwd).ok_or_else(|| "not inside a git repository".to_string())?;
    if git_dirs(target).is_some_and(|(dir, common)| dir == common) {
        return Err("cannot remove main worktree".to_string());
    }
    ensure_not_in_use(target)?;
    let target_str = target.to_string_lossy().to_string();
    if force {
        run_git(&root, &["worktree", "remove", "--force", &target_str])?;
    } else {
        run_git(&root, &["worktree", "remove", &target_str])?;
    }
    Ok(())
}

/// Why git would refuse to remove the linked worktree `target`, found without touching it, so a
/// caller can ask before it closes anything that works there.
pub fn check_removable(target: &Path) -> Result<(), String> {
    let (dir, common) =
        git_dirs(target).ok_or_else(|| "not inside a git repository".to_string())?;
    if dir == common {
        return Err("cannot remove main worktree".to_string());
    }
    if dir.join("locked").exists() {
        return Err("worktree is locked".to_string());
    }
    // Explicit, so that `status.showUntrackedFiles=no` cannot hide files from the check.
    let args = [
        "status",
        "--porcelain",
        "--untracked-files=normal",
        "--ignore-submodules=none",
    ];
    if !run_git(target, &args)?.is_empty() {
        return Err("worktree has modified or untracked files".to_string());
    }
    let index = run_git(target, &["ls-files", "--stage"])?;
    let submodule = index
        .lines()
        .filter(|l| l.starts_with("160000 "))
        .filter_map(|l| l.split_once('\t'))
        .any(|(_, path)| target.join(path).join(".git").exists());
    if submodule || dir.join("modules").is_dir() {
        return Err("worktree contains submodules".to_string());
    }
    Ok(())
}

/// [`check_removable`], also for a registered worktree whose folder is gone: that one is looked up
/// from `main`, and only a lock (or being the main worktree) keeps its registration.
pub fn check_removal(main: &Path, target: &Path) -> Result<(), String> {
    if !matches!(target.try_exists(), Ok(false)) {
        return check_removable(target);
    }
    let entry = list_worktrees(main)?
        .into_iter()
        .find(|w| w.path == target)
        .ok_or_else(|| "not a registered worktree".to_string())?;
    if entry.is_main {
        return Err("cannot remove main worktree".to_string());
    }
    if entry.locked {
        return Err("worktree is locked".to_string());
    }
    Ok(())
}

/// `git worktree remove` deletes the files before it fails on a directory Windows holds open, so
/// first prove the directory can be renamed, which Windows refuses while anything is inside it.
fn ensure_not_in_use(target: &Path) -> Result<(), String> {
    // A worktree already gone from disk is git's to report.
    let Some(name) = target.file_name().filter(|_| target.is_dir()) else {
        return Ok(());
    };
    let mut probe_name = name.to_os_string();
    probe_name.push(format!(".arvine-probe-{}", std::process::id()));
    let probe = target.with_file_name(probe_name);
    std::fs::rename(target, &probe)
        .map_err(|e| format!("worktree is open in a pane or program: {e}"))?;
    std::fs::rename(&probe, target).map_err(|e| {
        format!(
            "could not move the worktree back, it is now at {}: {e}",
            probe.display()
        )
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckState {
    #[default]
    None,
    Pending,
    Passing,
    Failing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestInfo {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub url: String,
    pub head_ref: String,
    /// Head commit, empty when gh does not say.
    pub head_oid: String,
    pub is_draft: bool,
    pub review_decision: Option<String>,
    pub checks_state: CheckState,
    #[serde(default)]
    pub changed_files: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPrRow {
    number: u64,
    title: String,
    state: String,
    url: String,
    head_ref_name: String,
    #[serde(default)]
    head_ref_oid: String,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    review_decision: Option<String>,
    #[serde(default)]
    status_check_rollup: Option<Vec<GhCheckRow>>,
    #[serde(default)]
    changed_files: Option<u64>,
}

#[derive(Deserialize)]
struct GhCheckRow {
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    state: Option<String>,
}

pub fn parse_pull_requests_json(raw: &str) -> Result<Vec<PullRequestInfo>, String> {
    let rows: Vec<GhPrRow> =
        serde_json::from_str(raw).map_err(|e| format!("parse gh pr json: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let checks = r.status_check_rollup.unwrap_or_default();
            // Check runs carry `conclusion` (empty until done), commit statuses carry `state`.
            let results: Vec<&str> = checks
                .iter()
                .map(|c| {
                    let done = c.conclusion.as_deref().filter(|s| !s.is_empty());
                    done.or(c.state.as_deref()).unwrap_or("")
                })
                .collect();
            let passed = |s: &&str| matches!(*s, "SUCCESS" | "NEUTRAL" | "SKIPPED");
            let waiting = |s: &&str| matches!(*s, "" | "PENDING" | "EXPECTED");
            let checks_state = if results.is_empty() {
                CheckState::None
            } else if results.iter().any(|s| !passed(s) && !waiting(s)) {
                CheckState::Failing
            } else if results.iter().all(passed) {
                CheckState::Passing
            } else {
                CheckState::Pending
            };
            PullRequestInfo {
                number: r.number,
                title: r.title,
                state: r.state,
                url: r.url,
                head_ref: r.head_ref_name,
                head_oid: r.head_ref_oid,
                is_draft: r.is_draft,
                review_decision: r.review_decision.filter(|s| !s.is_empty()),
                checks_state,
                changed_files: r.changed_files,
            }
        })
        .collect())
}

/// `Command::output` that kills and reaps the child once `limit` has passed.
pub fn output_with_timeout(cmd: &mut Command, limit: Duration) -> io::Result<Output> {
    output_capped(cmd, limit, u64::MAX)
}

/// As above, keeping at most `cap` bytes of each pipe; the rest is read and thrown away.
pub(crate) fn output_capped(cmd: &mut Command, limit: Duration, cap: u64) -> io::Result<Output> {
    // Pipes are drained on threads so a full pipe cannot stall the child.
    fn drain(mut pipe: impl Read + Send + 'static, cap: u64) -> Receiver<io::Result<Vec<u8>>> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let read = (&mut pipe).take(cap).read_to_end(&mut buf);
            let rest = io::copy(&mut pipe, &mut io::sink());
            let _ = tx.send(read.and(rest).map(|_| buf));
        });
        rx
    }
    let timed_out = || io::Error::new(io::ErrorKind::TimedOut, "timed out");
    let deadline = Instant::now() + limit;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().map(|p| drain(p, cap));
    let stderr = child.stderr.take().map(|p| drain(p, cap));
    let mut nap = Duration::from_millis(1);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            child.wait()?;
            return Err(timed_out());
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(20));
    };
    // A grandchild can keep a pipe open after the child exits, so this wait is bounded too.
    let collect = |rx: Option<Receiver<io::Result<Vec<u8>>>>| {
        let left = deadline.saturating_duration_since(Instant::now());
        rx.ok_or_else(timed_out)?
            .recv_timeout(left.max(Duration::from_secs(1)))
            .map_err(|_| timed_out())?
    };
    Ok(Output {
        status,
        stdout: collect(stdout)?,
        stderr: collect(stderr)?,
    })
}

pub fn list_pull_requests(cwd: &Path) -> Result<Vec<PullRequestInfo>, String> {
    let mut gh = Command::new("gh");
    gh.current_dir(cwd).args([
        "pr",
        "list",
        "--limit",
        "20",
        "--json",
        "number,title,state,url,headRefName,headRefOid,isDraft,reviewDecision,statusCheckRollup,changedFiles",
    ]);
    let out = match output_with_timeout(&mut gh, Duration::from_secs(20)) {
        Ok(o) => o,
        // A deleted `cwd` is "not found" too, and is not gh's fault.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && cwd.is_dir() => {
            return Err("gh was not found".to_string())
        }
        Err(e) => return Err(format!("failed to run gh: {e}")),
    };
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("gh pr list exited with {}", out.status)
        } else {
            stderr
        });
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_pull_requests_json(&stdout)
}

/// Largest pull request diff worth previewing.
const MAX_PR_DIFF_BYTES: usize = 2 * 1024 * 1024;

/// `gh pr diff` of pull request `number` in the repository at `cwd`.
pub fn pull_request_diff(cwd: &Path, number: u64) -> Result<String, String> {
    let mut gh = Command::new("gh");
    gh.current_dir(cwd)
        .args(["pr", "diff", "--color=never", &number.to_string()]);
    let cap = MAX_PR_DIFF_BYTES as u64 + 1;
    let out = output_capped(&mut gh, Duration::from_secs(20), cap)
        .map_err(|e| format!("failed to run gh: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("gh pr diff exited with {}", out.status)
        } else {
            stderr
        });
    }
    diff_text(&out.stdout)
}

fn diff_text(stdout: &[u8]) -> Result<String, String> {
    if stdout.len() > MAX_PR_DIFF_BYTES {
        return Err("Diff too large to preview (over 2 MiB)".to_string());
    }
    Ok(String::from_utf8_lossy(stdout).into_owned())
}

pub fn inspect_git(cwd: &Path) -> Result<GitSummary, String> {
    let branch = run_git(cwd, &["branch", "--show-current"])
        .ok()
        .filter(|b| !b.is_empty());
    let has_head = run_git(cwd, &["rev-parse", "--verify", "HEAD"]).is_ok();
    let diff = |format: &[&str]| run_diff(cwd, has_head, format).unwrap_or_default();
    let files = parse_numstat(&diff(&["--numstat", "-z"]));
    let insertions = files.iter().map(|f| f.insertions).sum();
    let deletions = files.iter().map(|f| f.deletions).sum();
    let unified_diff = diff(&["--src-prefix=a/", "--dst-prefix=b/"]);
    Ok(GitSummary {
        branch,
        insertions,
        deletions,
        files,
        unified_diff,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderGit {
    pub branch: Option<String>,
    pub insertions: usize,
    pub deletions: usize,
}

/// The branch and line totals of [`inspect_git`], without building the unified diff.
/// `None` outside a repository or on a git error.
pub fn folder_git(cwd: &Path) -> Option<FolderGit> {
    // `--verify` also keeps a file called HEAD from making the argument ambiguous.
    let head = run_git(
        cwd,
        &["rev-parse", "--verify", "--symbolic-full-name", "HEAD"],
    );
    let has_head = head.is_ok();
    let branch = match head {
        // A detached HEAD prints "HEAD", which has no such prefix.
        Ok(name) if !name.is_empty() => name.strip_prefix("refs/heads/").map(str::to_string),
        // Nothing printed (another ref is called HEAD too), no commit yet (the branch still
        // has a name), or no repository.
        _ => Some(run_git(cwd, &["branch", "--show-current"]).ok()?).filter(|b| !b.is_empty()),
    };
    let files = parse_numstat(&run_diff(cwd, has_head, &["--numstat", "-z"]).ok()?);
    Some(FolderGit {
        branch,
        insertions: files.iter().map(|f| f.insertions).sum(),
        deletions: files.iter().map(|f| f.deletions).sum(),
    })
}

fn run_diff(cwd: &Path, has_head: bool, format: &[&str]) -> Result<String, String> {
    // Pin every option the parsers depend on, so user config cannot change the output shape.
    let mut args = vec!["-c", "core.quotepath=false", "-c", "diff.renames=true"];
    args.extend(["-c", "diff.suppressBlankEmpty=false", "diff"]);
    args.push(if has_head { "HEAD" } else { "--cached" });
    args.extend(["--no-color", "--no-ext-diff", "--no-relative"]);
    args.extend(["--no-textconv", "--submodule=short", "-l1000"]);
    args.extend(format);
    // Ends the revisions, so a file called HEAD is not ambiguous.
    args.push("--");
    run_git(cwd, &args)
}

fn parse_numstat(numstat: &str) -> Vec<FileDiffStat> {
    let mut files = Vec::new();
    let mut records = numstat.split('\0');
    while let Some(record) = records.next() {
        let mut parts = record.splitn(3, '\t');
        let mut count = || parts.next().and_then(|s| s.parse::<usize>().ok());
        let ins = count().unwrap_or(0);
        let del = count().unwrap_or(0);
        let Some(mut path) = parts.next() else {
            continue;
        };
        // A rename has an empty path here, followed by the old and new names.
        if path.is_empty() {
            let Some(new) = records.nth(1) else {
                break;
            };
            path = new;
        }
        files.push(FileDiffStat {
            path: path.to_string(),
            insertions: ins,
            deletions: del,
        });
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_git(root: &Path, args: &[&str]) {
        run_git(root, args).expect("git");
    }

    fn put(root: &Path, name: &str, text: &str) {
        std::fs::write(root.join(name), text).expect("write");
    }

    fn init(root: &Path, branch: &str) {
        repo_git(root, &["init", "-q"]);
        repo_git(
            root,
            &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
        );
        repo_git(root, &["config", "user.email", "t@example.com"]);
        repo_git(root, &["config", "user.name", "t"]);
        repo_git(root, &["config", "core.autocrlf", "false"]);
    }

    fn commit_all(root: &Path) {
        repo_git(root, &["add", "."]);
        repo_git(root, &["commit", "-qm", "c"]);
    }

    /// Asserts the whole result, and that [`inspect_git`] says the same.
    fn check(dir: &Path, branch: Option<&str>, counts: (usize, usize), case: &str) {
        let expected = FolderGit {
            branch: branch.map(str::to_string),
            insertions: counts.0,
            deletions: counts.1,
        };
        assert_eq!(folder_git(dir), Some(expected), "{case}");
        let full = inspect_git(dir).expect("inspect");
        assert_eq!(full.branch.as_deref(), branch, "{case}");
        assert_eq!((full.insertions, full.deletions), counts, "{case}");
    }

    #[test]
    fn selfcheck_folder_git_equals_inspect_git() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = &dir.path().join("repo");
        std::fs::create_dir(root).expect("mkdir");
        assert_eq!(folder_git(root), None, "not a repository");
        assert_eq!(folder_git(&root.join("gone")), None, "no such folder");

        let name = "feat/ü-名/x";
        init(root, name);
        check(root, Some(name), (0, 0), "empty repository");
        put(root, "staged", "a\n");
        repo_git(root, &["add", "."]);
        check(root, Some(name), (1, 0), "no commit yet");
        put(root, "unstaged", "b\n");
        put(root, "deleted", "c\nd\n");
        commit_all(root);
        check(root, Some(name), (0, 0), "clean tree");

        put(root, "staged", "a\nmore\n");
        repo_git(root, &["add", "staged"]);
        put(root, "unstaged", "changed\nagain\n");
        std::fs::remove_file(root.join("deleted")).expect("remove");
        let sub = root.join("sub");
        std::fs::create_dir(&sub).expect("mkdir");
        check(root, Some(name), (3, 3), "changes");
        check(&sub, Some(name), (3, 3), "sub folder");
        repo_git(root, &["tag", name]);
        check(root, Some(name), (3, 3), "a tag with the branch's name");

        let linked = dir.path().join("linked");
        let path = linked.to_string_lossy();
        repo_git(root, &["worktree", "add", "-q", "-b", "other", &path]);
        check(&linked, Some("other"), (0, 0), "linked worktree");
        put(&linked, "staged", "z\n");
        check(&linked, Some("other"), (1, 1), "changed linked worktree");

        repo_git(root, &["checkout", "-q", "--detach"]);
        check(root, None, (3, 3), "detached");
        repo_git(
            root,
            &["symbolic-ref", "HEAD", &format!("refs/tags/{name}")],
        );
        assert_eq!(
            folder_git(root).and_then(|g| g.branch),
            None,
            "HEAD on a tag"
        );
    }

    /// Runs itself again as a child, so that `GIT_TRACE` sees this one call only.
    #[test]
    fn selfcheck_folder_git_runs_two_git_processes() {
        if let Some(repo) = std::env::var_os("SELFCHECK_FOLDER_GIT") {
            folder_git(Path::new(&repo)).expect("folder git");
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let root = &dir.path().join("repo");
        std::fs::create_dir(root).expect("mkdir");
        init(root, "main");
        put(root, "f", "a\n");
        commit_all(root);
        for state in ["on a branch", "detached"] {
            let trace = dir.path().join(state);
            let status = Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "git::tests::selfcheck_folder_git_runs_two_git_processes",
                ])
                .env("SELFCHECK_FOLDER_GIT", root)
                .env("GIT_TRACE", &trace)
                .status()
                .expect("child test");
            assert!(status.success(), "{state}");
            let log = std::fs::read_to_string(&trace).expect("trace");
            assert_eq!(
                log.matches("trace: built-in: git").count(),
                2,
                "{state}: {log}"
            );
            repo_git(root, &["checkout", "-q", "--detach"]);
        }
    }

    #[test]
    fn a_file_or_ref_called_head_changes_neither_branch_nor_counts() {
        let strays = [None, Some("refs/heads/HEAD"), Some("refs/tags/HEAD")];
        for stray in strays {
            let dir = tempfile::tempdir().expect("tempdir");
            let root = dir.path();
            init(root, "main");
            put(root, "HEAD", "a\n");
            repo_git(root, &["add", "."]);
            check(root, Some("main"), (1, 0), "no commit yet");
            commit_all(root);
            if let Some(name) = stray {
                // Written as a file: some git versions refuse to make such a ref.
                let sha = run_git(root, &["rev-parse", "--verify", "HEAD"]).expect("head");
                put(&root.join(".git"), name, &sha);
            }
            put(root, "HEAD", "a\nb\n");
            for (detached, branch) in [(false, Some("main")), (true, None)] {
                if detached {
                    repo_git(root, &["checkout", "-q", "--detach"]);
                }
                let case = format!("{stray:?}, detached: {detached}");
                check(root, branch, (1, 0), &case);
                let status = worktree_status(root).expect("status");
                assert_eq!((status.insertions, status.deletions), (1, 0), "{case}");
            }
        }
    }

    fn shell(script: &str) -> Command {
        let (sh, flag) = if cfg!(windows) {
            ("cmd", "/C")
        } else {
            ("sh", "-c")
        };
        let mut cmd = Command::new(sh);
        cmd.args([flag, script]);
        cmd
    }

    #[test]
    fn output_with_timeout_returns_large_output_and_status() {
        // Far more than a pipe buffer holds.
        let script = if cfg!(windows) {
            "for /L %i in (1,1,20000) do @echo 0123456789"
        } else {
            "i=0; while [ $i -lt 20000 ]; do echo 0123456789; i=$((i+1)); done"
        };
        let out = output_with_timeout(&mut shell(script), Duration::from_secs(60)).expect("run");
        assert!(out.status.success());
        assert!(out.stdout.len() >= 200_000);
    }

    #[test]
    fn output_with_timeout_gives_up_while_a_grandchild_holds_the_pipes() {
        let script = if cfg!(windows) {
            "ping -n 30 127.0.0.1"
        } else {
            "sleep 30; :"
        };
        let start = Instant::now();
        let err = output_with_timeout(&mut shell(script), Duration::from_millis(200));
        assert_eq!(err.map_err(|e| e.kind()), Err(io::ErrorKind::TimedOut));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn output_with_timeout_bounds_pipes_left_open_after_the_child_exits() {
        let script = if cfg!(windows) {
            "start /b ping -n 30 127.0.0.1"
        } else {
            "sleep 30 &"
        };
        let start = Instant::now();
        let err = output_with_timeout(&mut shell(script), Duration::from_millis(200));
        assert_eq!(err.map_err(|e| e.kind()), Err(io::ErrorKind::TimedOut));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn parse_worktree_porcelain_handles_main_linked_detached_and_prunable() {
        let raw = "\
worktree C:/repo/app\r\n\
HEAD 1111111111111111111111111111111111111111\r\n\
branch refs/heads/main\r\n\
\r\n\
worktree C:/repo/app-wt/arvine-feat\r\n\
HEAD 2222222222222222222222222222222222222222\r\n\
branch refs/heads/arvine/feat\r\n\
locked\r\n\
\r\n\
worktree C:/repo/app-wt/detached\r\n\
HEAD 3333333333333333333333333333333333333333\r\n\
detached\r\n\
prunable gitdir file points to non-existent location\r\n\
";
        let list = parse_worktree_porcelain(raw);
        assert_eq!(list.len(), 3);
        assert!(list[0].is_main);
        assert_eq!(list[0].branch.as_deref(), Some("main"));
        assert!(!list[1].is_main);
        assert_eq!(list[1].branch.as_deref(), Some("arvine/feat"));
        assert!(list[1].locked);
        assert!(!list[2].is_main);
        assert!(list[2].detached);
        assert!(list[2].prunable);
        assert_eq!(list[2].branch, None);
    }

    #[test]
    fn an_oversized_pr_diff_says_so() {
        assert!(diff_text(&vec![b'x'; MAX_PR_DIFF_BYTES]).is_ok());
        let err = diff_text(&vec![b'x'; MAX_PR_DIFF_BYTES + 1]).unwrap_err();
        assert!(err.contains("2 MiB"), "{err}");
    }

    #[test]
    fn capped_output_keeps_only_the_first_bytes() {
        let mut git = Command::new("git");
        git.arg("--version");
        let out = output_capped(&mut git, Duration::from_secs(20), 3).expect("run git");
        assert!(out.status.success());
        assert_eq!(out.stdout, b"git");
    }

    #[test]
    fn head_oid_is_read_and_optional() {
        let prs = parse_pull_requests_json(
            r#"[{"number":1,"title":"t","state":"OPEN","url":"u","headRefName":"b","headRefOid":"abc"},
                {"number":2,"title":"t","state":"OPEN","url":"u","headRefName":"b"}]"#,
        )
        .expect("parse prs");
        assert_eq!(
            (prs[0].head_oid.as_str(), prs[1].head_oid.as_str()),
            ("abc", "")
        );
    }

    #[test]
    fn parse_pull_requests_json_extracts_fields_and_rollup_state() {
        let json = r#"[
            {
                "number": 42,
                "title": "Add worktree manager",
                "state": "OPEN",
                "url": "https://github.com/sehdv/arvine/pull/42",
                "headRefName": "feat/worktrees",
                "isDraft": false,
                "reviewDecision": "APPROVED",
                "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "SUCCESS"}]
            },
            {
                "number": 43,
                "title": "WIP glass",
                "state": "OPEN",
                "url": "https://github.com/sehdv/arvine/pull/43",
                "headRefName": "wip/glass",
                "isDraft": true,
                "reviewDecision": "",
                "statusCheckRollup": [{"status": "IN_PROGRESS", "conclusion": ""}]
            },
            {
                "number": 44,
                "title": "Broken CI",
                "state": "OPEN",
                "url": "https://github.com/sehdv/arvine/pull/44",
                "headRefName": "fix/ci",
                "isDraft": false,
                "reviewDecision": null,
                "statusCheckRollup": [{"status": "COMPLETED", "conclusion": "FAILURE"}]
            }
        ]"#;
        let prs = parse_pull_requests_json(json).expect("parse prs");
        assert_eq!(prs.len(), 3);
        assert_eq!(prs[0].number, 42);
        assert_eq!(prs[0].checks_state, CheckState::Passing);
        assert_eq!(prs[0].review_decision.as_deref(), Some("APPROVED"));
        assert!(prs[1].is_draft);
        assert_eq!(prs[1].review_decision, None);
        assert_eq!(prs[1].checks_state, CheckState::Pending);
        assert_eq!(prs[2].checks_state, CheckState::Failing);
    }

    #[test]
    fn separate_git_dir_checkout_is_its_own_root_and_cannot_be_removed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("split");
        std::fs::create_dir_all(&repo).expect("mkdir");
        let meta = dir.path().join("meta").to_string_lossy().to_string();
        run_git(&repo, &["init", "--separate-git-dir", &meta]).expect("git init");

        let root = primary_repo_root(&repo).expect("root");
        assert_eq!(
            std::fs::canonicalize(root).expect("canon root"),
            std::fs::canonicalize(&repo).expect("canon repo")
        );
        assert_eq!(
            remove_worktree(&repo, &repo, false),
            Err("cannot remove main worktree".to_string())
        );
    }

    #[test]
    fn removal_check_names_every_reason_git_would_refuse() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("demo");
        std::fs::create_dir_all(&repo).expect("mkdir");
        run_git(&repo, &["init"]).expect("git init");
        run_git(&repo, &["config", "user.email", "t@example.com"]).expect("email");
        run_git(&repo, &["config", "user.name", "Tester"]).expect("name");
        run_git(&repo, &["config", "status.showUntrackedFiles", "no"]).expect("config");
        std::fs::write(repo.join("a.txt"), "hi\n").expect("write");
        run_git(&repo, &["add", "a.txt"]).expect("add");
        run_git(&repo, &["commit", "-m", "init"]).expect("commit");
        let wt = allocate_worktree(&repo, "check").expect("alloc").path;
        let refusal = || check_removable(&wt).err().unwrap_or_default();

        assert_eq!(check_removable(&wt), Ok(()));
        assert!(check_removable(&repo).is_err());
        assert!(check_removable(&dir.path().join("gone")).is_err());

        std::fs::write(wt.join("new.txt"), "x").expect("write");
        assert!(refusal().contains("untracked"));
        std::fs::remove_file(wt.join("new.txt")).expect("rm");

        std::fs::write(wt.join("a.txt"), "changed\n").expect("write");
        assert!(refusal().contains("modified"));
        run_git(&wt, &["checkout", "a.txt"]).expect("restore");

        let target = wt.to_string_lossy().to_string();
        run_git(&repo, &["worktree", "lock", &target]).expect("lock");
        assert!(refusal().contains("locked"));
        run_git(&repo, &["worktree", "unlock", &target]).expect("unlock");

        let head = run_git(&wt, &["rev-parse", "HEAD"]).expect("head");
        let sub = wt.join("sub");
        run_git(&wt, &["clone", "-q", &repo.to_string_lossy(), "sub"]).expect("clone");
        let entry = format!("160000,{head},sub");
        run_git(&wt, &["update-index", "--add", "--cacheinfo", &entry]).expect("gitlink");
        run_git(&wt, &["commit", "-m", "sub"]).expect("commit");
        assert!(sub.join(".git").exists());
        assert!(refusal().contains("submodules"));
    }

    #[test]
    fn worktree_lifecycle_in_temp_repo_resolves_primary_root_lists_and_removes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("demo");
        std::fs::create_dir_all(&repo).expect("mkdir");
        run_git(&repo, &["init"]).expect("git init");
        run_git(&repo, &["config", "user.email", "t@example.com"]).expect("email");
        run_git(&repo, &["config", "user.name", "Tester"]).expect("name");
        std::fs::write(repo.join("README.md"), "hi\n").expect("write");
        run_git(&repo, &["add", "README.md"]).expect("add");
        run_git(&repo, &["commit", "-m", "init"]).expect("commit");

        let alloc = allocate_worktree(&repo, "alpha").expect("alloc");
        assert!(alloc.isolated);
        assert_eq!(alloc.branch.as_deref(), Some("arvine/alpha"));
        assert!(alloc.path.exists());

        // From inside the linked worktree, primary_repo_root must resolve to `repo`, not `alloc.path`.
        let resolved = primary_repo_root(&alloc.path).expect("primary root");
        assert_eq!(
            std::fs::canonicalize(&resolved).expect("canon resolved"),
            std::fs::canonicalize(&repo).expect("canon repo")
        );

        let list = list_worktrees(&repo).expect("list");
        assert_eq!(list.len(), 2);
        assert!(list[0].is_main);
        assert!(!list[1].is_main);

        // Duplicate slug fails cleanly.
        assert!(allocate_worktree(&repo, "alpha").is_err());

        // Cannot remove main worktree.
        assert!(remove_worktree(&repo, &repo, false).is_err());

        // Remove linked worktree.
        remove_worktree(&repo, &alloc.path, false).expect("remove linked");
        let list_after = list_worktrees(&repo).expect("list after");
        assert_eq!(list_after.len(), 1);
    }
}
