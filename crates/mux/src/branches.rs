//! The local branches of a folder, and switching to one of them.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::git_turn::{take, Action};
use crate::history::{git, whole};

/// For all the git runs that only read, together. The switch itself has no limit.
const TIMEOUT: Duration = Duration::from_secs(20);
/// What is kept of what a switch says.
const SAID_CAP: usize = 16 * 1024;

type Shared = Arc<Mutex<Vec<u8>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub current: bool,
    /// The folder of another worktree that has this branch checked out.
    pub elsewhere: Option<PathBuf>,
    pub upstream: Option<String>,
    /// The upstream is set but no longer there.
    pub gone: bool,
    pub ahead: u32,
    pub behind: u32,
    /// When its last commit was made, in unix seconds.
    pub time: i64,
    pub subject: String,
}

/// Blocking. At most `limit` local branches, newest commit first. The current branch is
/// always among them, also with a limit of 0.
pub fn local_branches(cwd: &Path, limit: usize) -> Result<Vec<Branch>, String> {
    // Full ref names: the short ones change when a tag has the same name.
    let format = "--format=%(refname)%00%(HEAD)%00%(worktreepath)%00%(upstream)%00\
                  %(upstream:track,nobracket)%00%(committerdate:unix)%00%(subject)%00";
    let args = [
        "for-each-ref",
        "--sort=-committerdate",
        format,
        "refs/heads",
    ];
    let out = whole(git(cwd, Instant::now() + TIMEOUT, &args)?)?;
    let mut branches = parse_branches(&out);
    match branches.iter().position(|b| b.current) {
        Some(at) if at >= limit => {
            let current = branches.remove(at);
            branches.truncate(limit.saturating_sub(1));
            branches.push(current);
        }
        _ => branches.truncate(limit),
    }
    Ok(branches)
}

/// Records of seven NUL-ended fields, with a newline after each record.
fn parse_branches(out: &str) -> Vec<Branch> {
    let fields: Vec<&str> = out.split('\0').collect();
    let records = fields.as_chunks::<7>().0.iter();
    records
        .map(|f| {
            let [name, head, worktree, upstream, track, time, subject] = *f;
            let current = head == "*";
            let count = |word: &str| {
                let mut parts = track.split(", ");
                let number = parts.find_map(|p| p.strip_prefix(word));
                number.and_then(|n| n.trim().parse().ok()).unwrap_or(0)
            };
            let upstream = upstream
                .strip_prefix("refs/heads/")
                .or_else(|| upstream.strip_prefix("refs/remotes/"))
                .unwrap_or(upstream);
            let name = name.trim_start_matches('\n');
            Branch {
                name: name.strip_prefix("refs/heads/").unwrap_or(name).to_string(),
                current,
                elsewhere: (!current && !worktree.is_empty()).then(|| PathBuf::from(worktree)),
                upstream: (!upstream.is_empty()).then(|| upstream.to_string()),
                gone: track == "gone",
                ahead: count("ahead "),
                behind: count("behind "),
                // git prints nothing for a date it cannot read.
                time: time.parse().unwrap_or(0),
                subject: subject.to_string(),
            }
        })
        .collect()
}

/// Blocking, for as long as git and the repository's hooks take. Switches to the local
/// branch `name` and never stashes, forces or creates anything. An error that begins with
/// "switched" means HEAD did move; read the folder again after every try. Git can also
/// stop halfway (a filter fails, HEAD is locked): files then differ though HEAD did not move.
pub fn switch_branch(cwd: &Path, name: &str) -> Result<(), String> {
    let deadline = Instant::now() + TIMEOUT;
    let args = ["for-each-ref", "--format=%(refname)", "refs/heads"];
    let refs = whole(git(cwd, deadline, &args)?)?;
    let full = format!("refs/heads/{name}");
    // Only the exact name of a branch reaches git, so it is no option or other revision.
    // To git these two mean the current commit, also where a branch has such a name.
    let means_head = name == "@" || name == "HEAD";
    if name.starts_with('-') || means_head || !refs.split('\n').any(|r| r == full) {
        let name: String = name.chars().take(100).collect();
        return Err(format!("no such local branch: {name:?}"));
    }
    let _turn = take(cwd, Action::Switch)?;
    // The switch can remove the folder it was asked from, so HEAD is read from the top.
    let top = git(cwd, deadline, &["rev-parse", "--show-toplevel"]);
    let top = top
        .ok()
        .map(|out| String::from_utf8_lossy(&out).trim_end().to_string());
    let top = top.map_or_else(|| cwd.to_path_buf(), PathBuf::from);
    let before = head(&top);

    let mut switch = Command::new("git");
    switch
        .arg("--no-pager")
        .arg("-C")
        .arg(cwd)
        .args(["-c", "core.quotepath=false", "switch", "--no-guess"])
        .args(["--no-overwrite-ignore", "--no-recurse-submodules", name])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", ":")
        // So that an error begins with "error:", also where git is translated.
        .env("LC_ALL", "C");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        switch.creation_flags(CREATE_NO_WINDOW);
    }
    let (status, said) = run_to_end(&mut switch).map_err(|e| format!("failed to run git: {e}"))?;

    // Git exits with 0 when it could not replace a file, and only says so.
    let complained = String::from_utf8_lossy(&said)
        .lines()
        .any(|l| l.starts_with("error:"));
    if status.success() && !complained {
        return Ok(());
    }
    let reason = reason(status, &said);
    // Git can fail after it has moved: a hook failed, or a file could not be replaced.
    if (status.success() || before.as_deref() != Some(full.as_str()))
        && head(&top).as_ref() == Some(&full)
    {
        return Err(format!("switched, but git reported: {reason}"));
    }
    Err(reason)
}

/// The full name of the branch HEAD is on; `None` when it is detached.
fn head(cwd: &Path) -> Option<String> {
    let deadline = Instant::now() + TIMEOUT;
    let out = git(cwd, deadline, &["symbolic-ref", "-q", "HEAD"]).ok()?;
    Some(String::from_utf8_lossy(&out).trim_end().to_string())
}

/// Runs `command` to its end, however long that takes, and keeps the start of its errors.
/// A process it leaves behind can hold the pipe open, so that is not waited for long.
fn run_to_end(command: &mut Command) -> io::Result<(ExitStatus, Vec<u8>)> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let said = Shared::default();
    let (done, ended) = mpsc::channel::<()>();
    if let Some(mut pipe) = child.stderr.take() {
        let said = Arc::clone(&said);
        std::thread::spawn(move || {
            let mut chunk = [0; 4096];
            // Read to the end, so that a full pipe cannot stall the child.
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        if let Ok(mut said) = said.lock() {
                            let room = SAID_CAP.saturating_sub(said.len());
                            said.extend_from_slice(&chunk[..n.min(room)]);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            drop(done);
        });
    }
    let status = child.wait()?;
    let _ = ended.recv_timeout(Duration::from_secs(1));
    let said = said.lock().map(|s| s.clone()).unwrap_or_default();
    Ok((status, said))
}

/// Git's reason: a few short lines from its first error.
fn reason(status: ExitStatus, said: &[u8]) -> String {
    let said = String::from_utf8_lossy(said);
    let is_error = |l: &str| l.starts_with("error:") || l.starts_with("fatal:");
    let from = said.lines().position(is_error).unwrap_or(0);
    let lines: Vec<String> = said
        .lines()
        .skip(from)
        .filter(|l| !l.trim().is_empty())
        .take(5)
        .map(|l| l.chars().take(200).collect())
        .collect();
    if lines.is_empty() {
        return format!("git exited with {status}");
    }
    lines.join("\n")
}
