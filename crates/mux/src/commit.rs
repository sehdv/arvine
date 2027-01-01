//! Commits what is staged, the way "git commit" does in a terminal: the user's hooks and
//! signing run, and unstaged and untracked files are left alone.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::git_turn::{take, Action};
use crate::stage::{checked, command};

/// Hooks can be slow.
const LIMIT: Duration = Duration::from_secs(600);
/// How many characters of a failed commit's output are kept, from the end.
const SAID: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Committed {
    /// The short id.
    pub id: String,
    /// The first line of the message, as recorded.
    pub summary: String,
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
}

/// Commits the index of the repository "cwd" is in.
pub fn commit(cwd: &Path, message: &str) -> Result<Committed, String> {
    commit_within(cwd, message, LIMIT)
}

fn commit_within(cwd: &Path, message: &str, limit: Duration) -> Result<Committed, String> {
    if message.trim().is_empty() {
        return Err("write a commit message first".into());
    }
    let top = PathBuf::from(read(cwd, &["rev-parse", "--show-toplevel"])?);
    let _turn = take(cwd, Action::Commit)?;
    refuse(&top)?;
    let before = head(&top);

    // Files, not an argument and not pipes: an argument has a length limit, a process a hook
    // leaves behind would keep a pipe open long after git is done, and Git for Windows cannot
    // open a pipe again as "/dev/stderr".
    // shortcut: a hook that opens "/dev/stderr" by name empties the file, so the error shows
    // only what came from then on; capture through a terminal if that matters.
    let scratch = Scratch::new()?;
    let failed = |e: std::io::Error| format!("prepare the commit: {e}");
    let text = scratch.0.join("message");
    std::fs::write(&text, message).map_err(failed)?;
    let mut said = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(scratch.0.join("output"))
        .map_err(failed)?;
    let mut git = Command::new("git");
    git.arg("-C")
        .arg(cwd)
        // "whitespace" whatever the config says, so that lines starting with "#" stay.
        .args(["commit", "-q", "--cleanup=whitespace", "-F"])
        .arg(&text)
        .env("GIT_EDITOR", ":")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(said.try_clone().map_err(failed)?)
        .stderr(said.try_clone().map_err(failed)?);
    let mut child = git.spawn().map_err(|e| format!("failed to run git: {e}"))?;

    match wait(&mut child, limit).map_err(|e| format!("failed to run git: {e}"))? {
        Some(status) if status.success() => describe(&top),
        Some(status) => {
            let output = tail(&mut said);
            Err(if output.is_empty() {
                format!("git commit failed: {status}")
            } else {
                output
            })
        }
        // The commit may be made and only a later hook still running.
        None if head(&top) != before && read_ok(&top, "HEAD^1") == before => describe(&top),
        None => Err(timed_out(&top, limit)),
    }
}

/// Says why not to commit now, if there is a reason.
fn refuse(top: &Path) -> Result<(), String> {
    busy(top)?;
    let staged = [
        "diff",
        "--cached",
        "--raw",
        "--no-relative",
        "--no-renames",
        "--ignore-submodules=none",
        "--ita-invisible-in-index",
    ];
    if read(top, &staged)?.is_empty() {
        return Err("nothing is staged".into());
    }
    Ok(())
}

/// Says which unfinished git operation or conflict is in the way, if there is one.
pub(crate) fn busy(top: &Path) -> Result<(), String> {
    if !read(top, &["ls-files", "--unmerged"])?.is_empty() {
        return Err("resolve the conflicts first".into());
    }
    let git_dir = PathBuf::from(read(top, &["rev-parse", "--absolute-git-dir"])?);
    for (mark, what) in [
        ("MERGE_HEAD", "a merge"),
        ("rebase-merge", "a rebase"),
        ("rebase-apply", "a rebase or a patch series"),
        ("CHERRY_PICK_HEAD", "a cherry-pick"),
        ("REVERT_HEAD", "a revert"),
        // Left between the commits of a cherry-pick or revert of several.
        ("sequencer/todo", "a cherry-pick or revert"),
    ] {
        // Refs, which a "reftable" repository does not keep as files.
        let found = match mark {
            "CHERRY_PICK_HEAD" | "REVERT_HEAD" => read_ok(top, mark).is_some(),
            _ => git_dir.join(mark).exists(),
        };
        if found {
            return Err(format!("{what} is in progress: finish it in a terminal"));
        }
    }
    Ok(())
}

/// What a command that only reads answers, without the newline at its end.
pub(crate) fn read(dir: &Path, args: &[&str]) -> Result<String, String> {
    let said = checked(command(dir).args(args))?;
    let said = String::from_utf8_lossy(&said);
    Ok(said.trim_end_matches(['\r', '\n']).to_string())
}

/// The commit "name" stands for, if there is one.
fn read_ok(top: &Path, name: &str) -> Option<String> {
    read(top, &["rev-parse", "-q", "--verify", name]).ok()
}

fn head(top: &Path) -> Option<String> {
    read_ok(top, "HEAD")
}

fn describe(top: &Path) -> Result<Committed, String> {
    let body = read(
        top,
        &[
            "log",
            "-1",
            "--no-show-signature",
            "--encoding=UTF-8",
            "--format=%B",
        ],
    )?;
    let branch = read(top, &["symbolic-ref", "-q", "HEAD"]).ok();
    Ok(Committed {
        id: read(top, &["rev-parse", "--short", "HEAD"])?,
        summary: body.lines().next().unwrap_or_default().to_string(),
        branch: branch.map(|name| {
            name.strip_prefix("refs/heads/")
                .unwrap_or(&name)
                .to_string()
        }),
    })
}

/// Waits for "child"; `None` once "limit" has passed, after which it is stopped.
fn wait(child: &mut Child, limit: Duration) -> std::io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + limit;
    let mut nap = Duration::from_millis(1);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(20));
    }
    // On Windows the "git" that was started may only pass the work on to another one, which
    // would go on and commit later: the whole tree of processes has to go.
    #[cfg(windows)]
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    child.wait()?;
    Ok(None)
}

fn timed_out(top: &Path, limit: Duration) -> String {
    let mut error = format!(
        "git commit was stopped after {} minutes: a hook or signing took too long",
        limit.as_secs() / 60
    );
    let lock = [
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "index.lock",
    ];
    if let Ok(lock) = read(top, &lock) {
        if Path::new(&lock).exists() {
            error += &format!(". If no other git is running, delete {lock}");
        }
    }
    error
}

/// The end of what git and its hooks printed, without control characters.
fn tail(said: &mut File) -> String {
    // Four bytes for a character at most, and room for control characters.
    let from = said
        .metadata()
        .map_or(0, |m| m.len().saturating_sub(65_536));
    let mut bytes = Vec::new();
    if said.seek(SeekFrom::Start(from)).is_ok() {
        let _ = said.read_to_end(&mut bytes);
    }
    let text = String::from_utf8_lossy(&bytes);
    let text: Vec<char> = text
        .chars()
        .filter(|&c| c == '\n' || !c.is_control())
        .collect();
    let kept = &text[text.len().saturating_sub(SAID)..];
    kept.iter().collect::<String>().trim().to_string()
}

/// A directory of our own under the system temp directory, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("arvine-message-{}-{nanos}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let builder = std::fs::DirBuilder::new();
        // The message is the user's own: nobody else reads it.
        #[cfg(unix)]
        let builder = {
            let mut builder = builder;
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder
        };
        builder.create(&dir).map_err(|e| format!("temp dir: {e}"))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let done = Command::new("git").arg("-C").arg(dir).args(args).status();
        assert!(done.unwrap().success(), "git {args:?}");
    }

    /// One staged file, and a hook that sleeps.
    fn slow(hook: &str, seconds: u32) -> tempfile::TempDir {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path();
        git(dir, &["init", "-q"]);
        // Over whatever the machine's own config says.
        for [key, value] in [
            ["user.name", "t"],
            ["user.email", "t@t"],
            ["commit.gpgsign", "false"],
            ["core.hooksPath", ".git/hooks"],
        ] {
            git(dir, &["config", key, value]);
        }
        std::fs::write(dir.join("a"), "a\n").unwrap();
        git(dir, &["add", "a"]);
        let file = dir.join(".git/hooks").join(hook);
        std::fs::write(&file, format!("#!/bin/sh\nsleep {seconds}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&file, mode).unwrap();
        }
        repo
    }

    #[test]
    fn a_commit_that_takes_too_long_is_stopped_and_never_lands() {
        let repo = slow("pre-commit", 15);
        let error = commit_within(repo.path(), "m", Duration::from_secs(3)).unwrap_err();
        assert!(error.contains("too long"), "{error}");
        std::thread::sleep(Duration::from_secs(16));
        assert_eq!(head(repo.path()), None);
    }

    #[test]
    fn a_commit_that_is_made_before_the_limit_is_reported_as_made() {
        let repo = slow("post-commit", 90);
        let got = commit_within(repo.path(), "m", Duration::from_secs(30)).unwrap();
        assert_eq!(got.summary, "m");
        assert!(head(repo.path()).is_some());
    }
}
