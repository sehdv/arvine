//! GUI wiring for pane working-directory reports (OSC 7).

use std::path::{Path, PathBuf};

use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};

/// Apply cwd reports gathered during one poll. Invalid or repeated paths are ignored by the manager.
/// True if any pane's folder changed.
pub fn apply_reports(
    mgr: &mut WorkspaceManager,
    reports: Vec<(WorkspaceId, PaneId, String)>,
) -> bool {
    let mut moved = false;
    for (ws, pane, path) in reports {
        moved |= mgr.set_pane_cwd(ws, pane, PathBuf::from(path));
    }
    moved
}

/// Directory a (re)spawned pane starts in: the live cwd, else its creation directory.
pub fn spawn_dir(live: &Path, start: &Path) -> PathBuf {
    if live.is_dir() || !start.is_dir() {
        live.to_path_buf()
    } else {
        start.to_path_buf()
    }
}

/// Live cwd of the active pane of the active workspace, if it still exists.
pub fn active_pane_cwd(mgr: &WorkspaceManager) -> Option<PathBuf> {
    let ws = mgr.workspace(mgr.active_workspace_id()?)?;
    let cwd = &ws.panes.get(&ws.active_pane)?.cwd;
    cwd.is_dir().then(|| cwd.clone())
}

/// True when the active workspace or its directory differs from the last one inspected.
pub fn cwd_changed(
    last: &mut Option<(WorkspaceId, PathBuf)>,
    active: Option<(WorkspaceId, &Path)>,
) -> bool {
    let Some((id, cwd)) = active else {
        return false;
    };
    if last.as_ref().is_some_and(|(i, c)| *i == id && c == cwd) {
        return false;
    }
    *last = Some((id, cwd.to_path_buf()));
    true
}
