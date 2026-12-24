//! What a poll of the panes found that the window has to redraw for.

use arvine_mux::osc::OscEvent;
use arvine_mux::workspace::{
    detect_agent_from_hint, PaneId, PaneState, WorkspaceId, WorkspaceManager,
};

/// Panes whose screens the window draws: the active workspace's, or only its zoomed one;
/// none while Code Peek covers them.
pub fn drawn_panes(mgr: &WorkspaceManager, zoomed: Option<PaneId>, peek: bool) -> Vec<PaneId> {
    let active = mgr.active_workspace_id().and_then(|id| mgr.workspace(id));
    let Some(ws) = active.filter(|_| !peek) else {
        return Vec::new();
    };
    // render drops a zoom that no longer holds the focus
    match zoomed.filter(|&z| z == ws.active_pane) {
        Some(z) => vec![z],
        None => ws.panes.keys().copied().collect(),
    }
}

/// True when the window has something new to show: the sidebar changed, or a drawn pane printed.
pub fn redraws(drawn: bool, output: bool, sidebar_changed: bool) -> bool {
    sidebar_changed || (drawn && output)
}

/// Applies what a pane's program reported and queues its directory reports.
/// True when what the sidebar shows of the pane changed.
pub fn apply_events(
    ws: WorkspaceId,
    pane: &mut PaneState,
    events: Vec<OscEvent>,
    cwd_reports: &mut Vec<(WorkspaceId, PaneId, String)>,
) -> bool {
    if events.is_empty() {
        return false;
    }
    let shown = |p: &PaneState| (p.title.clone(), p.agent, p.notification.clone());
    let before = shown(pane);
    for ev in events {
        match ev {
            OscEvent::Title(title) => {
                if let Some(agent) = detect_agent_from_hint(&title) {
                    pane.agent = Some(agent);
                }
                pane.title = title;
            }
            // the manager bumps its revision when the folder really changes
            OscEvent::Cwd(path) => cwd_reports.push((ws, pane.id, path)),
            OscEvent::Notification { title, body } => pane.notify(title, body, None),
        }
    }
    shown(pane) != before
}
