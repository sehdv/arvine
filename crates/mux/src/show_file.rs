//! A request to show one file of an open tab's repository in the running window.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::git::repo_toplevel;
use crate::workspace::{PaneId, WorkspaceManager};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileToShow {
    pub root: PathBuf,
    /// Relative to `root`, with "/" between its parts.
    pub path: String,
    pub line: Option<u32>,
}

const NOT_A_FILE: &str = "not a file";
const OUTSIDE: &str = "this file is not in the repository of an open tab";
const GIT_DATA: &str = "part of git's own data";
const RELATIVE: &str = "the path must be absolute";

/// The first repository of `folders` that holds the file at `path`. Links are followed on both
/// sides. Blocking.
fn find(folders: &[PathBuf], path: &Path, line: Option<u32>) -> Result<FileToShow, &'static str> {
    if !path.is_absolute() {
        return Err(RELATIVE);
    }
    let real = std::fs::canonicalize(path).map_err(|_| NOT_A_FILE)?;
    // On Windows only a stream of a file has ":" in its name, and a folder can carry one too.
    let stream = cfg!(windows)
        && real
            .file_name()
            .is_some_and(|n| n.to_string_lossy().contains(':'));
    if stream || !real.is_file() {
        return Err(NOT_A_FILE);
    }
    let mut asked = HashSet::new();
    for folder in folders.iter().filter(|folder| asked.insert(*folder)) {
        let Some(root) = repo_toplevel(folder) else {
            continue;
        };
        let Ok(real_root) = std::fs::canonicalize(&root) else {
            continue;
        };
        let Ok(inside) = real.strip_prefix(&real_root) else {
            continue;
        };
        let git_data = |part: Component| part.as_os_str().eq_ignore_ascii_case(".git");
        if inside.components().any(git_data) {
            return Err(GIT_DATA);
        }
        // A name that is not UTF-8 cannot be handed on.
        let parts: Option<Vec<&str>> = inside.iter().map(|part| part.to_str()).collect();
        let path = parts.ok_or(OUTSIDE)?.join("/");
        return Ok(FileToShow { root, path, line });
    }
    Err(OUTSIDE)
}

/// The open folders in the order to try: the asking pane's own, its tab's, the active tab's,
/// then the others.
fn folders(mgr: &WorkspaceManager, pane_id: Option<PaneId>) -> Vec<PathBuf> {
    let tabs = mgr.workspaces();
    let asking = pane_id.and_then(|id| {
        tabs.iter()
            .find_map(|tab| Some([&tab.panes.get(&id)?.cwd, &tab.cwd]))
    });
    let active = mgr.active_workspace_id().and_then(|id| mgr.workspace(id));
    asking
        .into_iter()
        .flatten()
        .chain(active.map(|tab| &tab.cwd))
        .chain(tabs.iter().map(|tab| &tab.cwd))
        // git would read an empty or relative folder from where the window was started.
        .filter(|folder| folder.is_absolute())
        .cloned()
        .collect()
}

/// Checks the file and leaves it for the window to take. The lock is not held while git runs.
pub(crate) async fn request(
    manager: &Arc<Mutex<WorkspaceManager>>,
    path: PathBuf,
    line: Option<u32>,
    pane_id: Option<PaneId>,
) -> Result<(), String> {
    let folders = folders(&manager.lock().unwrap_or_else(|e| e.into_inner()), pane_id);
    let file = tokio::task::spawn_blocking(move || find(&folders, &path, line))
        .await
        .map_err(|e| format!("check the file: {e}"))??;
    let mut mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
    mgr.file_to_show = Some(file);
    mgr.bump();
    Ok(())
}

impl WorkspaceManager {
    /// The file the window was asked to show, once.
    pub fn take_file_to_show(&mut self) -> Option<FileToShow> {
        self.file_to_show.take()
    }
}
