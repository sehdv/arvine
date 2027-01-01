//! What the workspace records when a pane's program or shell cannot start.

use crate::workspace::{PaneId, WorkspaceId, WorkspaceManager};

impl WorkspaceManager {
    /// Marks the pane as not alive and raises the "could not start" notice with `why`.
    pub fn pane_could_not_start(
        &mut self,
        ws_id: WorkspaceId,
        pane_id: PaneId,
        why: String,
    ) -> Result<(), String> {
        self.notify_pane(ws_id, pane_id, Some("could not start".into()), why)?;
        let ws = self.workspace_mut(ws_id);
        if let Some(pane) = ws.and_then(|w| w.panes.get_mut(&pane_id)) {
            pane.alive = false;
        }
        Ok(())
    }
}
