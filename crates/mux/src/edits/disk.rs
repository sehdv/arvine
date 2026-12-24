//! File access for the edit store: safe path resolution, bounded reads, atomic writes.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::{EditError, Result};

/// Files over this size are recorded without their content.
pub const MAX_CONTENT_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Content {
    Absent,
    Bytes(Vec<u8>),
    /// Over the size limit: length and modification time stand in for the bytes.
    TooLarge {
        len: u64,
        modified_ns: u64,
    },
}

pub(super) struct DiskFile {
    pub content: Content,
    /// Unix permission bits; None elsewhere or when the file is absent.
    pub mode: Option<u32>,
    pub readonly: bool,
}

/// The real path of `path` and the repository root holding it. Links are resolved, and a path
/// that leads out of its repository is refused.
pub(super) fn resolve(path: &Path) -> Result<(PathBuf, PathBuf)> {
    if !path.is_absolute() {
        return Err(refused(path, "not an absolute path"));
    }
    let mut path = std::path::absolute(path)?;
    if path.components().any(|c| c == Component::ParentDir) {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(refused(&path, "no file name"));
        };
        path = canonical(parent)?.join(name);
    }
    let folder = path
        .parent()
        .ok_or_else(|| refused(&path, "no parent folder"))?;
    let root = folder
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(folder);
    let (file, root) = (canonical(&path)?, canonical(root)?);
    if !file.starts_with(&root) {
        return Err(refused(&path, "a link leads out of the repository"));
    }
    Ok((file, root))
}

/// Like `fs::canonicalize`, but the last parts of the path may not exist yet.
pub(super) fn canonical(path: &Path) -> Result<PathBuf> {
    let mut missing: Vec<OsString> = Vec::new();
    let mut existing = path;
    loop {
        match fs::canonicalize(existing) {
            Ok(real) => return Ok(missing.iter().rev().fold(real, |dir, name| dir.join(name))),
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
            Err(_) if fs::symlink_metadata(existing).is_ok() => {
                return Err(refused(path, "a link has no target"));
            }
            Err(_) => {}
        }
        let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
            return Err(refused(path, "no such folder"));
        };
        missing.push(name.to_os_string());
        existing = parent;
    }
}

pub(super) fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// Reads `path` without following a link; anything but a regular file is refused.
pub(super) fn read(path: &Path) -> Result<DiskFile> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(DiskFile {
                content: Content::Absent,
                mode: None,
                readonly: false,
            });
        }
        Err(e) => return Err(e.into()),
    };
    if !meta.is_file() {
        return Err(refused(path, "not a regular file"));
    }
    let mut bytes = Vec::new();
    if meta.len() <= MAX_CONTENT_BYTES {
        fs::File::open(path)?
            .take(MAX_CONTENT_BYTES + 1)
            .read_to_end(&mut bytes)?;
    }
    let too_large = meta.len().max(bytes.len() as u64) > MAX_CONTENT_BYTES;
    let content = if too_large {
        let modified = meta.modified()?.duration_since(UNIX_EPOCH);
        Content::TooLarge {
            len: meta.len(),
            modified_ns: modified.map_or(0, |d| d.as_nanos() as u64),
        }
    } else {
        Content::Bytes(bytes)
    };
    Ok(DiskFile {
        content,
        mode: unix_mode(&meta),
        readonly: meta.permissions().readonly(),
    })
}

/// Writes through `tmp` (same folder as `path`), flush, rename. `check` runs just before the
/// rename; when it fails, `path` is untouched. Without `mode` only the owner can read the file.
pub(super) fn write_atomic(
    path: &Path,
    tmp: &Path,
    bytes: &[u8],
    mode: Option<u32>,
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    // A crash can leave the temp file of an earlier attempt behind.
    let _ = fs::remove_file(tmp);
    let written = write_tmp(tmp, bytes, mode)
        .and_then(|()| check())
        .and_then(|()| Ok(fs::rename(tmp, path)?));
    if written.is_err() {
        let _ = fs::remove_file(tmp);
    }
    sync_parent(path);
    written
}

fn write_tmp(tmp: &Path, bytes: &[u8], mode: Option<u32>) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(tmp)?;
    file.write_all(bytes)?;
    #[cfg(unix)]
    if let Some(mode) = mode {
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(file.sync_all()?)
}

/// Makes a rename or removal in the folder of `path` durable. Best effort: some file systems
/// cannot flush a folder, and Windows has no call for it.
pub(super) fn sync_parent(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent().and_then(|dir| fs::File::open(dir).ok()) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Creates a folder only the owner can open: stored content can hold secrets.
pub(super) fn create_private_dir(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    Ok(builder.create(dir)?)
}

#[cfg(unix)]
fn unix_mode(meta: &fs::Metadata) -> Option<u32> {
    Some(std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o7777)
}

#[cfg(not(unix))]
fn unix_mode(_: &fs::Metadata) -> Option<u32> {
    None
}

pub(super) fn refused(path: &Path, why: &str) -> EditError {
    EditError::Refused(format!("{}: {why}", path.display()))
}
