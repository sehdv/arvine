//! What a minimised window stops doing, what it does on the way back, and which panes have ended.

use std::collections::BTreeMap;

use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};
use arvine_pty::PtySession;
use gpui::{Context, Window};

use super::ArvineView;
use crate::refresh::came_back;

/// On Windows the end of output may never come, so the exit code is asked too.
fn runs(session: &PtySession) -> bool {
    session.is_alive() && session.exit_code().is_none()
}

/// True while a pane's `alive` does not say what its session does.
pub fn alive_stale(mgr: &WorkspaceManager, ptys: &BTreeMap<PaneId, PtySession>) -> bool {
    mgr.workspaces()
        .iter()
        .flat_map(|ws| ws.panes.values())
        .any(|p| ptys.get(&p.id).is_some_and(|s| p.alive != runs(s)))
}

/// Sets `alive` of every pane that has a session; true if one changed.
pub fn sync_alive(mgr: &mut WorkspaceManager, ptys: &BTreeMap<PaneId, PtySession>) -> bool {
    let mut changed = false;
    let ids: Vec<WorkspaceId> = mgr.workspaces().iter().map(|w| w.id).collect();
    for id in ids {
        let Some(ws) = mgr.workspace_mut(id) else {
            continue;
        };
        for pane in ws.panes.values_mut() {
            if let Some(session) = ptys.get(&pane.id) {
                let alive = runs(session);
                changed |= pane.alive != alive;
                pane.alive = alive;
            }
        }
    }
    changed
}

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

    /// An exit may send no signal (Windows), so the tick looks even while minimised: for a launch
    /// due to become a shell, and for a pane whose `alive` is out of date.
    pub(super) fn launch_exited(&self) -> bool {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        !Self::exited_launches(&mgr, &ptys).is_empty() || alive_stale(&mgr, &ptys)
    }
}
