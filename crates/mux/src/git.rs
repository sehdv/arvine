use std::path::{Path, PathBuf};
use std::process::Command;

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

fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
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

pub fn primary_repo_root(cwd: &Path) -> Option<PathBuf> {
    if let Ok(common) = run_git(cwd, &["rev-parse", "--git-common-dir"]) {
        let p = PathBuf::from(&common);
        let abs = if p.is_absolute() { p } else { cwd.join(p) };
        if abs.file_name().and_then(|n| n.to_str()) == Some(".git") {
            if let Some(parent) = abs.parent() {
                return Some(parent.to_path_buf());
            }
        }
    }
    repo_toplevel(cwd)
}

pub fn allocate_worktree(repo_dir: &Path, slug: &str) -> Result<WorktreeAllocation, String> {
    let Some(root) = primary_repo_root(repo_dir) else {
        return Ok(WorktreeAllocation {
            path: repo_dir.to_path_buf(),
            branch: None,
            isolated: false,
        });
    };
    let repo_name = root.file_name().and_then(|n| n.to_str()).unwrap_or("repo");
    let parent = root.parent().unwrap_or(&root);
    let clean = sanitize_slug(slug);
    // legacy wire name: shared with out-of-repo plugin (existing worktrees keep this prefix)
    let branch = format!("arvine/{clean}");
    let wt_dir = parent
        .join(format!("{repo_name}-wt"))
        .join(format!("arvine-{clean}"));

    if wt_dir.exists() {
        return Err(format!(
            "worktree directory already exists: {}",
            wt_dir.display()
        ));
    }
    let ref_name = format!("refs/heads/{branch}");
    if run_git(&root, &["show-ref", "--verify", "--quiet", &ref_name]).is_ok() {
        return Err(format!(
            "branch '{branch}' already exists; pick another name"
        ));
    }

    if let Some(p) = wt_dir.parent() {
        std::fs::create_dir_all(p)
            .map_err(|e| format!("create worktree dir {}: {e}", p.display()))?;
    }
    let wt_str = wt_dir.to_string_lossy().to_string();
    run_git(&root, &["worktree", "add", "-b", &branch, &wt_str, "HEAD"])?;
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

pub fn remove_worktree(cwd: &Path, target: &Path, force: bool) -> Result<(), String> {
    let root = primary_repo_root(cwd).ok_or_else(|| "not inside a git repository".to_string())?;
    let canon_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
    let canon_target = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    if canon_root == canon_target {
        return Err("cannot remove main worktree".to_string());
    }
    let target_str = target.to_string_lossy().to_string();
    if force {
        run_git(&root, &["worktree", "remove", "--force", &target_str])?;
    } else {
        run_git(&root, &["worktree", "remove", &target_str])?;
    }
    Ok(())
}

pub fn prune_worktrees(cwd: &Path) -> Result<(), String> {
    let root = primary_repo_root(cwd).ok_or_else(|| "not inside a git repository".to_string())?;
    run_git(&root, &["worktree", "prune"])?;
    Ok(())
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
    pub is_draft: bool,
    pub review_decision: Option<String>,
    pub checks_state: CheckState,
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
    is_draft: bool,
    #[serde(default)]
    review_decision: Option<String>,
    #[serde(default)]
    status_check_rollup: Option<Vec<GhCheckRow>>,
}

#[derive(Deserialize)]
struct GhCheckRow {
    #[serde(default)]
    status: Option<String>,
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
            let checks_state = if checks.is_empty() {
                CheckState::None
            } else if checks.iter().any(|c| {
                matches!(
                    c.conclusion.as_deref(),
                    Some("FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED")
                ) || matches!(c.state.as_deref(), Some("FAILURE" | "ERROR"))
            }) {
                CheckState::Failing
            } else if checks.iter().any(|c| {
                c.status.as_deref().is_some_and(|s| s != "COMPLETED")
                    || matches!(c.state.as_deref(), Some("PENDING" | "EXPECTED"))
            }) {
                CheckState::Pending
            } else {
                CheckState::Passing
            };
            PullRequestInfo {
                number: r.number,
                title: r.title,
                state: r.state,
                url: r.url,
                head_ref: r.head_ref_name,
                is_draft: r.is_draft,
                review_decision: r.review_decision.filter(|s| !s.is_empty()),
                checks_state,
            }
        })
        .collect())
}

pub fn list_pull_requests(cwd: &Path) -> Result<Vec<PullRequestInfo>, String> {
    let out = match Command::new("gh")
        .current_dir(cwd)
        .args([
            "pr",
            "list",
            "--limit",
            "20",
            "--json",
            "number,title,state,url,headRefName,isDraft,reviewDecision,statusCheckRollup",
        ])
        .output()
    {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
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

pub fn inspect_git(cwd: &Path) -> Result<GitSummary, String> {
    let branch = run_git(cwd, &["branch", "--show-current"])
        .ok()
        .filter(|b| !b.is_empty());
    let has_head = run_git(cwd, &["rev-parse", "--verify", "HEAD"]).is_ok();
    let numstat = if has_head {
        run_git(cwd, &["diff", "HEAD", "--numstat"]).unwrap_or_default()
    } else {
        run_git(cwd, &["diff", "--cached", "--numstat"]).unwrap_or_default()
    };
    let mut files = Vec::new();
    let mut insertions = 0usize;
    let mut deletions = 0usize;
    for line in numstat.lines() {
        let mut parts = line.split('\t');
        let ins = parts
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        let del = parts
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        if let Some(path) = parts.next() {
            insertions += ins;
            deletions += del;
            files.push(FileDiffStat {
                path: path.to_string(),
                insertions: ins,
                deletions: del,
            });
        }
    }
    let unified_diff = if has_head {
        run_git(cwd, &["diff", "HEAD"]).unwrap_or_default()
    } else {
        run_git(cwd, &["diff", "--cached"]).unwrap_or_default()
    };
    Ok(GitSummary {
        branch,
        insertions,
        deletions,
        files,
        unified_diff,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
