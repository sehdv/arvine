//! What a minimised window stops doing, what it does on the way back, and which panes have ended.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use arvine_mux::workspace::{LaunchSpec, NoticeKind, PaneId, WorkspaceId, WorkspaceManager};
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

    /// An exit may send no signal (Windows), so the tick looks even while minimised: for an
    /// ended launch, and for a pane whose `alive` is out of date.
    pub(super) fn launch_exited(&self) -> bool {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        tick_needed(&mgr, &ptys, &self.launches_seen) || alive_stale(&mgr, &ptys)
    }
}

/// Ended with Ctrl+C, so not a failure. A death by Unix signal arrives here as code 1, and a
/// script stopped with Ctrl+C can end with an ordinary code; both count as failed.
const INTERRUPTED: [i32; 2] = [0xC000_013A_u32 as i32, 130];

/// The notice text for a launch that ended with `code`, if that is a failure.
pub fn failed_body(code: i32) -> Option<String> {
    let failed = code != 0 && !INTERRUPTED.contains(&code);
    failed.then(|| format!("ended with code {code}"))
}

/// Names only the program's file: arguments and environment can hold secrets.
fn notify_failed(
    mgr: &mut WorkspaceManager,
    ws: WorkspaceId,
    pane: PaneId,
    program: &str,
    body: String,
) {
    let name = Path::new(program).file_name();
    let title = name.map_or_else(|| program.into(), |n| n.to_string_lossy());
    let title = Some(title.into_owned());
    let _ = mgr.notify_pane_as(ws, pane, title, body, Some(NoticeKind::Failed));
}

/// The notice for a pane that could not be started; `why` is shown for a plain shell only.
pub fn could_not_start(
    mgr: &mut WorkspaceManager,
    ws: WorkspaceId,
    pane: PaneId,
    launch: Option<&LaunchSpec>,
    why: String,
) {
    match launch {
        Some(l) => {
            if let Some(state) = mgr.workspace_mut(ws).and_then(|w| w.panes.get_mut(&pane)) {
                state.alive = false;
            }
            notify_failed(mgr, ws, pane, &l.program, "could not be started".into());
        }
        None => {
            let _ = mgr.pane_could_not_start(ws, pane, why);
        }
    }
}

/// Launches that have ended. Exit codes are read for panes with a launch only.
fn ended_launches<'a>(
    mgr: &'a WorkspaceManager,
    ptys: &'a BTreeMap<PaneId, PtySession>,
) -> impl Iterator<Item = (WorkspaceId, PaneId, &'a LaunchSpec, i32)> {
    mgr.workspaces()
        .into_iter()
        .flat_map(|ws| ws.panes.keys().map(move |&pid| (ws.id, pid)))
        .filter_map(move |(ws, pid)| {
            let launch = mgr.pane_launch(ws, pid)?;
            let code = ptys.get(&pid)?.exit_code()?;
            Some((ws, pid, launch, code))
        })
}

/// True while an ended launch still waits for `sweep_launches` or for its plain shell.
pub fn tick_needed(
    mgr: &WorkspaceManager,
    ptys: &BTreeMap<PaneId, PtySession>,
    seen: &BTreeSet<PaneId>,
) -> bool {
    ended_launches(mgr, ptys).any(|(_, pid, l, _)| !l.keep_open || !seen.contains(&pid))
}

/// Raises one notice for each newly ended launch that failed. `seen` holds the ended ones,
/// so a later run in the same pane counts again. Returns the panes due to become a plain
/// shell (ended, without keep_open) and whether a notice was raised.
pub fn sweep_launches(
    mgr: &mut WorkspaceManager,
    ptys: &BTreeMap<PaneId, PtySession>,
    seen: &mut BTreeSet<PaneId>,
) -> (Vec<(WorkspaceId, PaneId)>, bool) {
    let (mut shells, mut failed, mut ended) = (Vec::new(), Vec::new(), BTreeSet::new());
    for (ws, pid, launch, code) in ended_launches(mgr, ptys) {
        ended.insert(pid);
        if !launch.keep_open {
            shells.push((ws, pid));
        }
        if !seen.contains(&pid) {
            if let Some(body) = failed_body(code) {
                failed.push((ws, pid, launch.program.clone(), body));
            }
        }
    }
    *seen = ended;
    let raised = !failed.is_empty();
    for (ws, pid, program, body) in failed {
        notify_failed(mgr, ws, pid, &program, body);
    }
    (shells, raised)
}
