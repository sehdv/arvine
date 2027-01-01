//! Takes back the last commit, the way "git reset --soft HEAD^" does, but only while nobody
//! else can have the commit and only if the branch has not moved.

use std::path::{Path, PathBuf};

use crate::commit::{busy, read};
use crate::git_turn::{take, Action};

/// Written to the reflog.
const REASON: &str = "arvine: undo commit";

/// The commit HEAD was at, to name the one to take back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undoable {
    /// The full id.
    pub commit: String,
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
}

/// What HEAD of the repository "cwd" is in stands at; `None` without a work tree or a commit.
/// Call it right after a commit. Blocking.
pub fn undoable(cwd: &Path) -> Option<Undoable> {
    read(cwd, &["rev-parse", "--show-toplevel"]).ok()?;
    head(cwd).map(|(_, at)| at)
}

/// The ref HEAD points to, and the same as an [`Undoable`].
fn head(cwd: &Path) -> Option<(Option<String>, Undoable)> {
    let commit = read(cwd, &["rev-parse", "-q", "--verify", "HEAD"]).ok()?;
    let name = read(cwd, &["symbolic-ref", "-q", "HEAD"]).ok();
    let branch = name
        .as_deref()
        .map(|name| name.strip_prefix("refs/heads/").unwrap_or(name).to_string());
    Some((name, Undoable { commit, branch }))
}

/// Takes "made" back and returns its whole message. The index and the files are not touched,
/// so its changes are staged again, and no hook runs. On `Err` nothing has changed. Blocking.
///
/// The first commit of a branch can be taken back too: the branch is then without commits.
/// Git deletes the branch's reflog with it; HEAD's reflog keeps the commit's id. On a
/// detached HEAD the first commit is refused, as there is no branch to empty.
pub fn undo_commit(cwd: &Path, made: &Undoable) -> Result<String, String> {
    let top = PathBuf::from(read(cwd, &["rev-parse", "--show-toplevel"])?);
    let _turn = take(cwd, Action::Undo)?;
    busy(&top)?;
    let name = match head(&top) {
        Some((name, at)) if at == *made => name,
        _ => return Err("this is no longer the last commit here".into()),
    };
    let commit = made.commit.as_str();

    // shortcut: a push straight to a URL updates no remote-tracking branch and is not seen;
    // ask the remote if that matters.
    let contains = format!("--contains={commit}");
    let shared = [
        "--no-replace-objects",
        "for-each-ref",
        &contains,
        "--format=%(refname)",
        "refs/remotes",
        "refs/tags",
    ];
    if !read(&top, &shared)?.is_empty() {
        return Err("the commit is already pushed or tagged".into());
    }

    // The parents as the commit holds them: "log" hides them at the end of a shallow clone,
    // which would pass for a first commit.
    let object = read(
        &top,
        &["--no-replace-objects", "cat-file", "commit", commit],
    )?;
    let parents: Vec<&str> = object
        .lines()
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.strip_prefix("parent "))
        .collect();
    let log = [
        "--no-replace-objects",
        "log",
        "-1",
        "--no-show-signature",
        "--encoding=UTF-8",
        "--format=%B",
        commit,
        // A file may be named like the commit.
        "--",
    ];
    let message = read(&top, &log)?;

    // Compare and swap: git moves the ref only if it is still at "commit".
    // shortcut: a switch to another branch between the check above and this is not seen, and
    // the branch the commit was made on still moves; "symref-verify" (git 2.46) closes it.
    let target = name.as_deref().unwrap_or("HEAD");
    let mut update = vec!["update-ref", "--no-deref", "-m", REASON];
    match parents[..] {
        [parent] => update.extend([target, parent, commit]),
        [] if name.is_some() => update.extend(["-d", target, commit]),
        [] => return Err("the first commit cannot be taken back on a detached HEAD".into()),
        _ => return Err("a merge commit cannot be taken back here".into()),
    }
    read(&top, &update).map_err(|e| format!("git could not move the branch: {e}"))?;
    Ok(message)
}
