//! One action at a time in a worktree among those that move HEAD: a switch made while a
//! commit's hooks run would put the commit on the other branch. Git run by others, as in a
//! terminal, is not covered.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::commit::read;

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Commit,
    Switch,
    Undo,
}

/// The git directories whose turn is taken. Each worktree has its own.
static TAKEN: Mutex<Vec<(PathBuf, Action)>> = Mutex::new(Vec::new());

/// Given back when dropped.
pub(crate) struct Turn(PathBuf);

/// Takes the turn of the worktree "cwd" is in, or says at once what is still running there.
pub(crate) fn take(cwd: &Path, action: Action) -> Result<Turn, String> {
    let dir = PathBuf::from(read(cwd, &["rev-parse", "--absolute-git-dir"])?);
    // One spelling for each directory, whatever "cwd" was written like.
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    let mut taken = taken();
    if let Some((_, running)) = taken.iter().find(|(held, _)| *held == dir) {
        let what = match running {
            Action::Commit => "A commit",
            Action::Switch => "A branch switch",
            Action::Undo => "An undo",
        };
        return Err(format!(
            "{what} is still running. Try again when it has ended."
        ));
    }
    taken.push((dir.clone(), action));
    Ok(Turn(dir))
}

fn taken() -> MutexGuard<'static, Vec<(PathBuf, Action)>> {
    TAKEN.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Turn {
    fn drop(&mut self) {
        taken().retain(|(held, _)| *held != self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An undo runs no hook that could hold it, so its turn is taken here by hand.
    #[test]
    fn an_undo_holds_the_turn_until_it_is_dropped() {
        let repo = tempfile::tempdir().unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(repo.path())
            .status();
        assert!(init.is_ok_and(|s| s.success()));

        let held = take(repo.path(), Action::Undo);
        assert!(held.is_ok());
        for action in [Action::Commit, Action::Switch, Action::Undo] {
            let error = take(repo.path(), action).err().unwrap_or_default();
            assert!(error.contains("undo"), "{error:?}");
        }
        drop(held);
        assert!(take(repo.path(), Action::Commit).is_ok());

        // A panic while it is held gives it back too.
        let ended = std::thread::scope(|scope| {
            let holder = scope.spawn(|| {
                let _turn = take(repo.path(), Action::Switch);
                std::panic::resume_unwind(Box::new("while holding the turn"));
            });
            holder.join()
        });
        assert!(ended.is_err(), "the holder did not panic");
        assert!(take(repo.path(), Action::Commit).is_ok());
    }
}
