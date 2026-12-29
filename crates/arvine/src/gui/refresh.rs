//! What a minimised window stops doing, and what it does on the way back.

use std::collections::BTreeMap;

use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};
use arvine_pty::PtySession;
use gpui::{Context, Window};

use super::ArvineView;
use crate::refresh::came_back;

impl ArvineView {
    /// Regaining focus, or being shown again, runs one refresh at once.
    pub(super) fn watch_window(window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_activation(window, |this, window, cx| {
            this.eye_window_active(window.is_window_active(), cx);
            if window.is_window_active() {
                this.git_focus_gained = true;
                this.wake.notify();
            }
        })
        .detach();
        cx.observe_window_visibility(window, |this, visibility, _window, _cx| {
            let shown = visibility.is_visible();
            if came_back(this.shown, shown) {
                this.git_focus_gained = true;
                this.wake.notify();
            }
            this.shown = shown;
        })
        .detach();
    }

    /// Panes whose one-shot launch has exited and is due to become a plain shell.
    pub(super) fn exited_launches(
        mgr: &WorkspaceManager,
        ptys: &BTreeMap<PaneId, PtySession>,
    ) -> Vec<(WorkspaceId, PaneId)> {
        mgr.workspaces()
            .iter()
            .flat_map(|ws| ws.panes.keys().map(move |&pid| (ws.id, pid)))
            .filter(|&(ws, pid)| {
                mgr.pane_launch(ws, pid).is_some_and(|l| !l.keep_open)
                    && ptys.get(&pid).is_some_and(|s| s.exit_code().is_some())
            })
            .collect()
    }

    /// An exit may send no signal (Windows), so the tick looks for it even while minimised.
    pub(super) fn launch_exited(&self) -> bool {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        !Self::exited_launches(&mgr, &ptys).is_empty()
    }
}
