//! Pure gating for background git inspection (children are costly on a timer).

use std::time::{Duration, Instant};

use arvine_mux::workspace::WorkspaceId;

pub const GIT_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

/// Refresh when the active workspace changed, the window regained focus, or 30 s passed.
pub fn git_refresh_due(
    last: Option<(WorkspaceId, Instant)>,
    active: Option<WorkspaceId>,
    focus_gained: bool,
    now: Instant,
) -> bool {
    let Some(active) = active else {
        return false;
    };
    match last {
        None => true,
        Some((ws, at)) => {
            ws != active
                || focus_gained
                || now.saturating_duration_since(at) >= GIT_REFRESH_INTERVAL
        }
    }
}

/// A minimised window refreshes only a workspace or folder it has not inspected yet (`last` is
/// none or names another one); time and focus wait until it is shown.
pub fn may_refresh(
    shown: bool,
    last: Option<(WorkspaceId, Instant)>,
    active: Option<WorkspaceId>,
) -> bool {
    shown || last.map(|(ws, _)| ws) != active
}

/// True on the change from minimised to shown, when what was skipped is run once.
pub fn came_back(was_shown: bool, shown: bool) -> bool {
    shown && !was_shown
}
