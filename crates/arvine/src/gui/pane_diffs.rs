//! The branch and line counts of every pane's folder; the header shows the counts.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use arvine_mux::git::{folder_git, FolderGit};
use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};

use super::ArvineView;

#[derive(Default)]
struct State {
    folders: BTreeMap<PathBuf, FolderGit>,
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

    fn run(&self, read: impl Fn(&Path) -> Option<FolderGit>, notify: impl Fn()) {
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
                .filter_map(|dir| read(&dir).map(|git| (dir, git)))
                .collect();
            let mut state = self.state();
            if state.folders != fresh {
                state.folders = fresh;
                state.changed = true;
                drop(state);
                notify();
            }
        }
    }

    /// True once after a branch or a number changed.
    pub(super) fn take_changed(&self) -> bool {
        std::mem::take(&mut self.state().changed)
    }

    fn get(&self, dir: &Path) -> Option<FolderGit> {
        self.state().folders.get(dir).cloned()
    }
}

/// A clean tree shows no number.
fn changed_lines_of(git: &FolderGit) -> Option<(usize, usize)> {
    Some((git.insertions, git.deletions)).filter(|&c| c != (0, 0))
}

fn distinct_cwds(mgr: &WorkspaceManager) -> BTreeSet<PathBuf> {
    let panes = mgr.workspaces().into_iter().flat_map(|w| w.panes.values());
    panes.map(|p| p.cwd.clone()).collect()
}

impl ArvineView {
    /// Looks up every pane's folder off the UI thread; at most one worker runs.
    pub(super) fn refresh_pane_diffs(&self, mgr: &WorkspaceManager) {
        if self.pane_diffs.request(distinct_cwds(mgr)) {
            let (diffs, wake) = (self.pane_diffs.clone(), self.wake.clone());
            self._runtime
                .spawn_blocking(move || diffs.run(folder_git, || wake.notify()));
        }
    }

    pub(super) fn pane_diff(&self, ws: WorkspaceId, pane: PaneId) -> Option<(usize, usize)> {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let git = self
            .pane_diffs
            .get(&mgr.workspace(ws)?.panes.get(&pane)?.cwd)?;
        changed_lines_of(&git)
    }

    /// What the last lookup found in `dir`; takes no manager lock.
    pub(super) fn folder_git(&self, dir: &Path) -> Option<FolderGit> {
        self.pane_diffs.get(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arvine_mux::workspace::SplitAxis;

    fn dirs(names: &[&str]) -> BTreeSet<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn git(branch: &str, insertions: usize, deletions: usize) -> FolderGit {
        FolderGit {
            branch: Some(branch.to_string()),
            insertions,
            deletions,
        }
    }

    fn changed_lines(dir: &Path) -> Option<(usize, usize)> {
        changed_lines_of(&folder_git(dir)?)
    }

    #[test]
    fn panes_sharing_a_folder_are_looked_up_once() {
        let mut mgr = WorkspaceManager::new();
        let (ws, pane) = mgr.create_workspace("w".to_string(), PathBuf::from("a"));
        mgr.split_pane(ws, pane, SplitAxis::Horizontal)
            .expect("split");
        assert_eq!(mgr.workspace(ws).expect("workspace").panes.len(), 2);
        assert_eq!(distinct_cwds(&mgr), dirs(&["a"]));
    }

    #[test]
    fn selfcheck_every_workspace_is_looked_up_each_folder_once() {
        let mut mgr = WorkspaceManager::new();
        assert_eq!(distinct_cwds(&mgr), dirs(&[]), "no workspace");
        for (name, dir) in [("one", "b"), ("two", "a"), ("three", "b"), ("four", "c")] {
            let (ws, pane) = mgr.create_workspace(name.to_string(), PathBuf::from(dir));
            mgr.split_pane(ws, pane, SplitAxis::Horizontal)
                .expect("split");
        }

        let diffs = PaneDiffs::default();
        let looked_up = std::cell::RefCell::new(Vec::new());
        assert!(diffs.request(distinct_cwds(&mgr)));
        diffs.run(
            |d| {
                looked_up.borrow_mut().push(d.to_path_buf());
                None
            },
            || {},
        );
        assert_eq!(looked_up.into_inner(), ["a", "b", "c"].map(PathBuf::from));
    }

    #[test]
    fn selfcheck_a_branch_change_alone_wakes_once() {
        let diffs = PaneDiffs::default();
        let wakes = std::cell::Cell::new(0);
        let dir = Path::new("a");
        // (case, what the lookup finds, whether it differs from the pass before)
        let passes = [
            ("first, clean", git("main", 0, 0), true),
            ("same again", git("main", 0, 0), false),
            ("branch only", git("topic", 0, 0), true),
            ("same branch", git("topic", 0, 0), false),
            ("detached", FolderGit::default(), true),
            ("deletions only", git("topic", 0, 1), true),
        ];
        let mut expected = 0;
        for (case, found, differs) in passes {
            assert!(diffs.request(dirs(&["a"])), "{case}");
            diffs.run(|_| Some(found.clone()), || wakes.set(wakes.get() + 1));
            expected += usize::from(differs);
            assert_eq!(wakes.get(), expected, "{case}");
            assert_eq!(diffs.take_changed(), differs, "{case}");
            assert_eq!(diffs.get(dir), Some(found), "{case}");
        }
    }

    #[test]
    fn selfcheck_only_changed_lines_make_a_number() {
        for (insertions, deletions, shown) in [
            (0, 0, None),
            (1, 0, Some((1, 0))),
            (0, 2, Some((0, 2))),
            (3, 4, Some((3, 4))),
        ] {
            let found = git("main", insertions, deletions);
            assert_eq!(changed_lines_of(&found), shown);
        }
    }

    #[test]
    fn reports_changes_only_and_drops_stale_folders() {
        let diffs = PaneDiffs::default();
        let pass = |names: &[&str], n: usize| {
            assert!(diffs.request(dirs(names)));
            diffs.run(
                |d| (d != Path::new("clean")).then(|| git("main", n, 0)),
                || {},
            );
            diffs.take_changed()
        };
        assert!(pass(&["a", "b", "clean"], 1));
        assert_eq!(diffs.get(Path::new("b")), Some(git("main", 1, 0)));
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
        diffs.run(|_| Some(git("main", 1, 1)), || {});
        assert_eq!(diffs.get(Path::new("a")), None);
        assert_eq!(diffs.get(Path::new("b")), Some(git("main", 1, 1)));
        assert!(diffs.request(dirs(&["a"])), "idle again");
    }
}
