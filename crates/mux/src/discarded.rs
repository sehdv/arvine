//! Takes a discard back, as long as the file is still as the discard left it.
//!
//! What was there is kept in memory only: nothing is written anywhere but at the path.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File, Permissions};
use std::hash::{Hash, Hasher};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::commit::read;
use crate::stage::{self, Part, Seen};

/// The largest file that is kept.
pub const LIMIT: u64 = 10 * 1024 * 1024;

/// What stands at a path.
enum State {
    Missing,
    File {
        bytes: Vec<u8>,
        permissions: Permissions,
    },
    Link {
        target: PathBuf,
        /// Windows has two kinds of link.
        #[cfg_attr(not(windows), allow(dead_code))]
        to_folder: bool,
    },
}

/// Enough of a state to tell whether it is still there.
#[derive(PartialEq)]
enum Mark {
    Missing,
    File { length: u64, hash: u64 },
    Link(PathBuf),
}

impl State {
    /// `None` for a folder or anything else that is no file or link, for a file longer than
    /// "limit", and for whatever cannot be read.
    fn read(full: &Path, limit: u64) -> Option<Self> {
        let meta = match full.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) => return (e.kind() == ErrorKind::NotFound).then_some(Self::Missing),
        };
        if meta.is_symlink() {
            #[cfg(windows)]
            let to_folder = std::os::windows::fs::FileTypeExt::is_symlink_dir(&meta.file_type());
            #[cfg(not(windows))]
            let to_folder = false;
            let target = fs::read_link(full).ok()?;
            return Some(Self::Link { target, to_folder });
        }
        if !meta.is_file() || meta.len() > limit {
            return None;
        }
        let mut bytes = Vec::new();
        let mut file = File::open(full).ok()?.take(limit.saturating_add(1));
        file.read_to_end(&mut bytes).ok()?;
        let permissions = meta.permissions();
        (bytes.len() as u64 <= limit).then_some(Self::File { bytes, permissions })
    }

    fn mark(&self) -> Mark {
        match self {
            Self::Missing => Mark::Missing,
            Self::File { bytes, .. } => {
                let mut hasher = DefaultHasher::new();
                bytes.hash(&mut hasher);
                Mark::File {
                    length: bytes.len() as u64,
                    hash: hasher.finish(),
                }
            }
            Self::Link { target, .. } => Mark::Link(target.clone()),
        }
    }

    /// Writes this state where nothing stands. A file that is there after all is left alone.
    fn make(&self, full: &Path) -> io::Result<()> {
        match self {
            Self::Missing => Ok(()),
            Self::File { bytes, permissions } => {
                let mut file = File::options().write(true).create_new(true).open(full)?;
                file.write_all(bytes)
                    .and_then(|()| file.set_permissions(permissions.clone()))
                    .inspect_err(|_| {
                        let _ = fs::remove_file(full);
                    })
            }
            #[cfg(unix)]
            Self::Link { target, .. } => std::os::unix::fs::symlink(target, full),
            #[cfg(windows)]
            Self::Link { target, to_folder } => match to_folder {
                true => std::os::windows::fs::symlink_dir(target, full),
                false => std::os::windows::fs::symlink_file(target, full),
            },
        }
    }

    /// Removes this state, which is what stands at "full".
    fn remove(&self, full: &Path) -> io::Result<()> {
        match self {
            Self::Missing => Ok(()),
            #[cfg(windows)]
            Self::Link {
                to_folder: true, ..
            } => fs::remove_dir(full),
            _ => fs::remove_file(full),
        }
    }
}

/// The folders that are missing on the way from "top" to "path", outermost first. An error
/// if something on the way is not a real folder: a link, a junction or a file.
fn missing_folders(top: &Path, path: &str) -> Result<Vec<PathBuf>, String> {
    let relative = Path::new(path);
    let plain = relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    if path.is_empty() || !plain {
        return Err(format!("not a file of this repository: {path}"));
    }
    let mut folders: Vec<&Path> = relative.ancestors().skip(1).collect();
    folders.retain(|f| !f.as_os_str().is_empty());
    let mut missing = Vec::new();
    for folder in folders.into_iter().rev() {
        let full = top.join(folder);
        match full.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Err(e) if e.kind() == ErrorKind::NotFound => missing.push(full),
            _ => return Err(format!("a folder on the way to {path} was replaced")),
        }
    }
    Ok(missing)
}

/// What one discard threw away.
pub struct Discarded {
    top: PathBuf,
    path: String,
    before: State,
    left: Mark,
    /// The permissions the discard left, where it changed them: undo asks for these too,
    /// and sets the old ones.
    left_permissions: Option<Permissions>,
}

impl std::fmt::Debug for Discarded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Discarded")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Discards as "stage::discard" does and keeps what was there. `None` when that could not
/// be kept; the discard happens all the same.
pub fn discard(
    cwd: &Path,
    path: &str,
    part: &Part,
    seen: Seen,
) -> Result<Option<Discarded>, String> {
    let kept = read(cwd, &["rev-parse", "--show-toplevel"])
        .ok()
        .and_then(|top| {
            let top = PathBuf::from(top);
            missing_folders(&top, path).ok()?;
            let before = State::read(&top.join(path), LIMIT)?;
            Some((top, before))
        });
    stage::discard(cwd, path, part, seen)?;
    Ok(kept.and_then(|(top, before)| {
        // shortcut: a change made between git's write and this read counts as the
        // discard's own, and undo would overwrite it; closing that needs stage.rs to
        // hand back what it wrote.
        let after = State::read(&top.join(path), u64::MAX)?;
        let left_permissions = match (&before, &after) {
            (State::File { permissions: a, .. }, State::File { permissions: b, .. }) if a != b => {
                Some(b.clone())
            }
            _ => None,
        };
        Some(Discarded {
            left: after.mark(),
            path: path.to_string(),
            top,
            before,
            left_permissions,
        })
    }))
}

impl Discarded {
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Puts back what stood at the path, if it is still as the discard left it. Otherwise
    /// nothing changes.
    pub fn undo(&self) -> Result<(), String> {
        let path = &self.path;
        let missing = missing_folders(&self.top, path)?;
        let full = self.top.join(path);
        let length = match self.left {
            Mark::File { length, .. } => length,
            _ => 0,
        };
        let permissions_as_left = |now: &State| match (&self.left_permissions, now) {
            (Some(left), State::File { permissions, .. }) => permissions == left,
            _ => true,
        };
        let now = State::read(&full, length)
            .filter(|now| now.mark() == self.left && permissions_as_left(now))
            .ok_or_else(|| format!("{path} has changed since the discard"))?;
        let mut made = Vec::new();
        let done = missing
            .iter()
            .try_for_each(|folder| {
                fs::create_dir(folder)?;
                made.push(folder);
                Ok(())
            })
            .and_then(|()| self.put_back(&full, &now));
        done.map_err(|e: io::Error| {
            for folder in made.iter().rev() {
                let _ = fs::remove_dir(folder);
            }
            format!("could not put {path} back: {e}")
        })
    }

    /// Replaces "now", which stands at "full", and puts it back if that fails.
    fn put_back(&self, full: &Path, now: &State) -> io::Result<()> {
        match (&self.before, now) {
            // In place, so that the file keeps its permissions.
            (State::File { bytes, permissions }, State::File { bytes: old, .. }) => {
                fs::write(full, bytes)
                    .and_then(|()| match self.left_permissions {
                        Some(_) => fs::set_permissions(full, permissions.clone()),
                        None => Ok(()),
                    })
                    .inspect_err(|_| {
                        let _ = fs::write(full, old);
                    })
            }
            (before, now) => {
                now.remove(full)?;
                before.make(full).inspect_err(|_| {
                    let _ = now.make(full);
                })
            }
        }
    }
}
