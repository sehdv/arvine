//! The saved layout, kept in `session.json` in the Arvine home folder.

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

use arvine_mux::workspace::restore::SavedLayout;
use serde::{Deserialize, Serialize};

const FILE: &str = "session.json";
const VERSION: u32 = 1;
const MAX_BYTES: u64 = 1 << 20;

#[derive(Serialize)]
struct Written<'a> {
    version: u32,
    layout: &'a SavedLayout,
}

#[derive(Deserialize)]
struct Stored {
    version: u32,
    layout: SavedLayout,
}

fn parse(bytes: &[u8]) -> Option<SavedLayout> {
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let stored: Stored = serde_json::from_slice(bytes).ok()?;
    (stored.version == VERSION && !stored.layout.workspaces.is_empty()).then_some(stored.layout)
}

/// The saved layout, or `None` when there is no usable file.
pub fn load(home: &Path) -> Option<SavedLayout> {
    let path = home.join(FILE);
    // Opening a named pipe would block.
    if !fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    parse(&bytes)
}

/// Replaces the saved layout in one step; a layout without workspaces removes the file.
pub fn save(home: &Path, layout: &SavedLayout) -> Result<(), String> {
    let path = home.join(FILE);
    if layout.workspaces.is_empty() {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                Err(format!("remove {}: {e}", path.display()))
            }
            _ => Ok(()),
        };
    }
    let written = Written {
        version: VERSION,
        layout,
    };
    let json = serde_json::to_vec(&written).map_err(|e| format!("serialize {FILE}: {e}"))?;
    // Never replace a file that loads with one that does not (too large, nested too deeply).
    if parse(&json).is_none() {
        return Err(format!(
            "the layout cannot be loaded again, {FILE} not saved"
        ));
    }
    fs::create_dir_all(home).map_err(|e| format!("create {}: {e}", home.display()))?;
    // The process id keeps two windows with the same home apart.
    // shortcut: a crash can leave one temporary file behind, sweep them if they ever pile up.
    let tmp = home.join(format!("{FILE}.{}.tmp", std::process::id()));
    // A crashed process with the same id can have left one behind.
    let _ = fs::remove_file(&tmp);
    let replaced = write_new(&tmp, &json).and_then(|()| fs::rename(&tmp, &path));
    if replaced.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    replaced.map_err(|e| format!("write {}: {e}", path.display()))
}

/// A new file that only its owner can read, flushed to disk.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Remembers what it saved last, so an unchanged layout is not written again.
#[derive(Default)]
pub struct Saver {
    last: Option<SavedLayout>,
}

impl Saver {
    /// Returns whether the layout had changed and was saved.
    pub fn save_if_changed(&mut self, home: &Path, layout: &SavedLayout) -> Result<bool, String> {
        if self.last.as_ref() == Some(layout) {
            return Ok(false);
        }
        save(home, layout)?;
        self.last = Some(layout.clone());
        Ok(true)
    }
}
