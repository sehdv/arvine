//! Splitting a pane and resizing the root split.

use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId};
use gpui::{Context, Window};

use super::ArvineView;

impl ArvineView {
    pub(super) fn split_active(
        &mut self,
        axis: SplitAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
                .and_then(|ws_id| mgr.workspace(ws_id).map(|w| (ws_id, w.active_pane)))
        };
        if let Some((ws_id, pane_id)) = target {
            self.split_pane_by_id(ws_id, pane_id, axis, window, cx);
        }
    }

    pub(super) fn split_pane_by_id(
        &mut self,
        ws_id: WorkspaceId,
        pane_id: PaneId,
        axis: SplitAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.wiring.tab.shown() {
            return; // the hidden layout stays as it is
        }
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let _ = mgr.split_pane(ws_id, pane_id, axis);
        drop(mgr);
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn adjust_root_ratio(&mut self, delta: f32, cx: &mut Context<Self>) {
        if self.wiring.tab.shown() {
            return; // the hidden layout stays as it is
        }
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ws_id) = mgr.active_workspace_id() {
            if let Some(cur) = mgr.workspace(ws_id).and_then(|w| w.layout.ratio()) {
                let _ = mgr.resize_root(ws_id, (cur + delta).clamp(0.15, 0.85));
            }
        }
        drop(mgr);
        cx.notify();
    }
}
