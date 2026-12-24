//! Opening a folder: the pane already in it, or a new one beside the focused pane.

use std::path::{Path, PathBuf};

use super::{PaneId, SplitAxis, WorkspaceId, WorkspaceManager};
use crate::barn::flatten_line;

fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// In `want` itself, or deeper in the checkout or worktree whose root is `want`.
fn is_in(cwd: &Path, want: &Path) -> bool {
    let cwd = real(cwd);
    cwd == want
        || cwd
            .ancestors()
            .find(|dir| dir.join(".git").exists())
            .is_some_and(|root| real(root) == want)
}

fn check_folder(folder: &Path) -> Result<(), String> {
    if folder.is_dir() {
        return Ok(());
    }
    let name = flatten_line(&folder.to_string_lossy());
    Err(format!("not a folder: {name}"))
}

impl WorkspaceManager {
    /// Opens a pane in `folder` beside the focused pane, in a workspace of its own if there is none.
    pub fn new_pane_in(&mut self, folder: &Path) -> Result<(WorkspaceId, PaneId), String> {
        check_folder(folder)?;
        let active = self
            .active_workspace
            .and_then(|id| self.workspaces.get(&id));
        let Some((ws_id, source)) = active.map(|ws| (ws.id, ws.active_pane)) else {
            let name = folder.file_name().unwrap_or(folder.as_os_str());
            return Ok(self.create_workspace(name.to_string_lossy(), folder.to_path_buf()));
        };
        let pane_id = self.split_pane(ws_id, source, SplitAxis::Horizontal)?;
        if let Some(ws) = self.workspaces.get_mut(&ws_id) {
            if let Some(pane) = ws.panes.get_mut(&pane_id) {
                pane.cwd = folder.to_path_buf();
                pane.start_cwd = folder.to_path_buf();
            }
            ws.follow_active_cwd();
        }
        self.bump();
        Ok((ws_id, pane_id))
    }

    /// Focuses the pane already in `folder`, else opens one there.
    pub fn open_folder(&mut self, folder: &Path) -> Result<(WorkspaceId, PaneId), String> {
        check_folder(folder)?;
        let want = real(folder);
        let mut spaces = self.workspaces();
        // Stable: the active workspace goes first, the others keep their order.
        spaces.sort_by_key(|ws| Some(ws.id) != self.active_workspace);
        let found = spaces
            .into_iter()
            .flat_map(|ws| {
                let ids = std::iter::once(&ws.active_pane).chain(ws.panes.keys());
                ids.filter_map(move |id| ws.panes.get(id))
                    .map(move |p| (ws.id, p))
            })
            .find(|(_, pane)| is_in(&pane.cwd, &want))
            .map(|(ws_id, pane)| (ws_id, pane.id));
        let Some((ws_id, pane_id)) = found else {
            return self.new_pane_in(folder);
        };
        self.focus_pane(ws_id, pane_id)?;
        Ok((ws_id, pane_id))
    }
}
