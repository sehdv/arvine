//! Line counts of each visible pane's folder, shown in its header.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use arvine_mux::git::folder_git;
use arvine_mux::workspace::{PaneId, Workspace, WorkspaceId};

use super::ArvineView;

#[derive(Default)]
struct State {
    counts: BTreeMap<PathBuf, (usize, usize)>,
    /// Latest folders asked for; a busy worker picks them up when its pass ends.
    next: Option<BTreeSet<PathBuf>>,
    running: bool,
    changed: bool,
}

#[derive(Clone, Default)]
pub(super) struct PaneDiffs(Arc<Mutex<State>>);

impl PaneDiffs {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// True when the caller must start a worker.
    fn request(&self, dirs: BTreeSet<PathBuf>) -> bool {
        let mut state = self.state();
        state.next = Some(dirs);
        !std::mem::replace(&mut state.running, true)
    }

    fn run(&self, count: impl Fn(&Path) -> Option<(usize, usize)>, notify: impl Fn()) {
        loop {
            let dirs = {
                let mut state = self.state();
                let Some(dirs) = state.next.take() else {
                    state.running = false;
                    return;
                };
                dirs
            };
            let fresh: BTreeMap<_, _> = dirs
                .into_iter()
                .filter_map(|dir| count(&dir).map(|c| (dir, c)))
                .collect();
            let mut state = self.state();
            if state.counts != fresh {
                state.counts = fresh;
                state.changed = true;
                drop(state);
                notify();
            }
        }
    }

    /// True once after the numbers changed.
    pub(super) fn take_changed(&self) -> bool {
        std::mem::take(&mut self.state().changed)
    }

    fn get(&self, dir: &Path) -> Option<(usize, usize)> {
        self.state().counts.get(dir).copied()
    }
}

/// The changed lines of `dir`; a clean tree shows no number.
fn changed_lines(dir: &Path) -> Option<(usize, usize)> {
    let git = folder_git(dir)?;
    Some((git.insertions, git.deletions)).filter(|&c| c != (0, 0))
}

fn distinct_cwds(ws: &Workspace) -> BTreeSet<PathBuf> {
    ws.panes.values().map(|p| p.cwd.clone()).collect()
}

impl ArvineView {
    /// Looks up `ws`'s folders off the UI thread; at most one worker runs.
    pub(super) fn refresh_pane_diffs(&self, ws: Option<&Workspace>) {
        let Some(ws) = ws else { return };
        if self.pane_diffs.request(distinct_cwds(ws)) {
            let (diffs, wake) = (self.pane_diffs.clone(), self.wake.clone());
            self._runtime
                .spawn_blocking(move || diffs.run(changed_lines, || wake.notify()));
        }
    }

    pub(super) fn pane_diff(&self, ws: WorkspaceId, pane: PaneId) -> Option<(usize, usize)> {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        self.pane_diffs
            .get(&mgr.workspace(ws)?.panes.get(&pane)?.cwd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

    fn dirs(names: &[&str]) -> BTreeSet<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn panes_sharing_a_folder_are_looked_up_once() {
        let mut mgr = WorkspaceManager::new();
        let (ws, pane) = mgr.create_workspace("w".to_string(), PathBuf::from("a"));
        mgr.split_pane(ws, pane, SplitAxis::Horizontal)
            .expect("split");
        let ws = mgr.workspace(ws).expect("workspace");
        assert_eq!(ws.panes.len(), 2);
        assert_eq!(distinct_cwds(ws), dirs(&["a"]));
    }

    #[test]
    fn reports_changes_only_and_drops_stale_folders() {
        let diffs = PaneDiffs::default();
        let pass = |names: &[&str], n: usize| {
            assert!(diffs.request(dirs(names)));
            diffs.run(|d| (d != Path::new("clean")).then_some((n, 0)), || {});
            diffs.take_changed()
        };
        assert!(pass(&["a", "b", "clean"], 1));
        assert_eq!(diffs.get(Path::new("b")), Some((1, 0)));
        assert_eq!(diffs.get(Path::new("clean")), None);
        assert!(!pass(&["a", "b"], 1), "same numbers");
        assert!(pass(&["a", "b"], 2), "new numbers");
        assert!(pass(&["a"], 2), "b is gone");
        assert_eq!(diffs.get(Path::new("b")), None);
    }

    #[test]
    fn selfcheck_a_clean_folder_shows_no_number() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(root)
                .args(args)
                .status()
                .expect("git");
            assert!(status.success(), "{args:?}");
        };
        assert_eq!(changed_lines(root), None, "not a repository");
        git(&["init", "-q"]);
        assert_eq!(changed_lines(root), None, "clean tree");
        std::fs::write(root.join("f"), "a\n").expect("write");
        git(&["add", "f"]);
        assert_eq!(changed_lines(root), Some((1, 0)));
    }

    #[test]
    fn a_request_while_busy_is_run_by_the_same_worker() {
        let diffs = PaneDiffs::default();
        assert!(diffs.request(dirs(&["a"])));
        assert!(!diffs.request(dirs(&["b"])), "no second worker");
        diffs.run(|_| Some((1, 1)), || {});
        assert_eq!(diffs.get(Path::new("a")), None);
        assert_eq!(diffs.get(Path::new("b")), Some((1, 1)));
        assert!(diffs.request(dirs(&["a"])), "idle again");
    }
}
