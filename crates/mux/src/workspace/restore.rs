//! The workspaces as a small saved form and back: names, folders and the split layout.
//! Nothing a pane ran, showed or was told is part of it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{
    clean_workspace_name, PaneId, PaneState, SplitNode, Workspace, WorkspaceId, WorkspaceManager,
};

/// Most splits above a pane; a JSON reader that stops at 128 levels still takes the form.
const MAX_SPLIT_DEPTH: usize = 40;
const MAX_RESTORED_WORKSPACES: usize = 64;
const MAX_RESTORED_PANES: usize = 256;
/// Long, so that a sleeping server can wake: a pane whose folder is not found is gone
/// from the file after the next save.
const FOLDER_WAIT: Duration = Duration::from_secs(10);
const MAX_CLOSED_WORKSPACES: usize = 10;

/// Each saved folder that was found, and the folder its pane opens in.
pub type Folders = BTreeMap<PathBuf, PathBuf>;

/// A closed workspace, kept in memory only.
#[derive(Debug)]
pub struct ClosedWorkspace {
    /// Where it was in the row.
    position: usize,
    saved: SavedWorkspace,
}

impl ClosedWorkspace {
    /// Asks the disk for the folders. This can take `FOLDER_WAIT`, so call it without
    /// holding the manager's lock and off the window's thread.
    pub fn find_folders(&self) -> Folders {
        look_up(std::slice::from_ref(&self.saved))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedLayout {
    /// Position in `workspaces` of the one shown.
    pub active: usize,
    pub workspaces: Vec<SavedWorkspace>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedWorkspace {
    pub name: String,
    pub worktree_branch: Option<String>,
    pub active_pane: PaneId,
    pub layout: SplitNode,
    /// Each pane's live folder.
    pub panes: BTreeMap<PaneId, PathBuf>,
}

/// `node` with each leaf renamed by `keep`, asked left to right. A leaf it refuses, or
/// anything below the depth cap, is gone and its sibling takes the split's place.
fn prune(
    node: &SplitNode,
    depth: usize,
    keep: &mut impl FnMut(PaneId) -> Option<PaneId>,
) -> Option<SplitNode> {
    match node {
        SplitNode::Leaf(id) => keep(*id).map(SplitNode::Leaf),
        SplitNode::Split { .. } if depth == MAX_SPLIT_DEPTH => None,
        SplitNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let first = prune(first, depth + 1, keep);
            let second = prune(second, depth + 1, keep);
            match (first, second) {
                (Some(first), Some(second)) => Some(SplitNode::Split {
                    axis: *axis,
                    ratio: if ratio.is_nan() {
                        0.5
                    } else {
                        ratio.clamp(0.1, 0.9)
                    },
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (first, second) => first.or(second),
            }
        }
    }
}

/// `path` or its nearest parent that is a folder. A relative path would be resolved
/// against this process's own folder, so it has none.
fn existing_folder(path: &Path) -> Option<&Path> {
    path.is_absolute()
        .then(|| path.ancestors().find(|p| p.is_dir()))?
}

/// What `lookup` finds for each of the first `MAX_RESTORED_PANES` distinct `folders`, all
/// asked at once. A folder without an answer within `limit` is left out, and its thread
/// is left to end by itself: a server that does not answer cannot be interrupted.
fn find_folders<'a>(
    folders: impl IntoIterator<Item = &'a Path>,
    limit: Duration,
    lookup: impl Fn(&Path) -> Option<PathBuf> + Send + Sync + 'static,
) -> BTreeMap<PathBuf, PathBuf> {
    let deadline = Instant::now() + limit;
    let lookup = Arc::new(lookup);
    let (sender, answers) = mpsc::channel();
    let mut asked = BTreeSet::new();
    for folder in folders {
        if asked.len() == MAX_RESTORED_PANES {
            break;
        }
        if !asked.insert(folder) {
            continue;
        }
        let (folder, lookup, sender) = (folder.to_path_buf(), lookup.clone(), sender.clone());
        // A thread that cannot be started drops its sender: the folder is not found.
        let _ = std::thread::Builder::new().spawn(move || {
            if let Some(found) = lookup(&folder) {
                // Fails only when the wait is over.
                let _ = sender.send((folder, found));
            }
        });
    }
    // With this one gone, the channel closes as soon as every thread has answered.
    drop(sender);
    std::iter::from_fn(|| {
        let left = deadline.saturating_duration_since(Instant::now());
        answers.recv_timeout(left).ok()
    })
    .collect()
}

/// The folder of every pane in `workspaces`, asked in the order the panes are rebuilt.
fn look_up(workspaces: &[SavedWorkspace]) -> Folders {
    let mut asked = Vec::new();
    for ws in workspaces {
        prune(&ws.layout, 0, &mut |id| {
            asked.extend(ws.panes.get(&id).map(PathBuf::as_path));
            Some(id)
        });
    }
    find_folders(asked, FOLDER_WAIT, |path| {
        existing_folder(path).map(Path::to_path_buf)
    })
}

/// The saved form of `ws`; None when no pane's folder is UTF-8.
fn saved_workspace(ws: &Workspace) -> Option<SavedWorkspace> {
    let mut panes = BTreeMap::new();
    let layout = prune(&ws.layout, 0, &mut |id| {
        let cwd = &ws.panes.get(&id)?.cwd;
        cwd.to_str()?;
        panes.insert(id, cwd.clone());
        Some(id)
    })?;
    let active_pane = if panes.contains_key(&ws.active_pane) {
        ws.active_pane
    } else {
        layout.first_leaf()
    };
    // As on restore, the branch goes when the active pane's folder cannot be kept.
    let folder = ws.panes.get(&ws.active_pane).map(|p| &p.cwd);
    let same_folder = panes.get(&active_pane) == folder;
    Some(SavedWorkspace {
        name: ws.name.clone(),
        worktree_branch: ws.worktree_branch.clone().filter(|_| same_folder),
        active_pane,
        layout,
        panes,
    })
}

impl WorkspaceManager {
    /// The workspaces in display order. A pane whose folder is not UTF-8 cannot be
    /// written out, so it is left out, and with it a workspace that has no other.
    pub fn saved_layout(&self) -> SavedLayout {
        let mut active = 0;
        let mut workspaces = Vec::new();
        for ws in self.workspaces() {
            let Some(saved) = saved_workspace(ws) else {
                continue;
            };
            if self.active_workspace == Some(ws.id) {
                active = workspaces.len();
            }
            workspaces.push(saved);
        }
        SavedLayout { active, workspaces }
    }

    /// Remembers the workspace that is about to be closed, if it has a saved form.
    pub(super) fn remember_closed(&mut self, ws_id: WorkspaceId) {
        let Some(position) = self.order.iter().position(|id| *id == ws_id) else {
            return;
        };
        let Some(saved) = self.workspaces.get(&ws_id).and_then(saved_workspace) else {
            return;
        };
        if self.closed.len() == MAX_CLOSED_WORKSPACES {
            self.closed.remove(0);
        }
        self.closed.push(ClosedWorkspace { position, saved });
    }

    /// Takes the newest closed workspace out; None when there is none.
    pub fn take_closed(&mut self) -> Option<ClosedWorkspace> {
        self.closed.pop()
    }

    /// Puts `closed` back where it was, or last if the row is shorter now, and shows it.
    /// The rules are those of a restart. None, with nothing changed, when no pane has a
    /// folder in `folders`.
    pub fn reopen(&mut self, closed: ClosedWorkspace, folders: &Folders) -> Option<WorkspaceId> {
        let id = self.place(&closed.saved, folders, &mut 0)?;
        self.order.pop();
        let position = closed.position.min(self.order.len());
        self.order.insert(position, id);
        self.active_workspace = Some(id);
        self.bump();
        Some(id)
    }

    /// Appends `ws` under new ids, every pane a plain shell, and returns its id. None,
    /// with nothing changed, when no pane can be kept. `pane_count` counts up to the limit.
    fn place(
        &mut self,
        ws: &SavedWorkspace,
        folders: &Folders,
        pane_count: &mut usize,
    ) -> Option<WorkspaceId> {
        // Saved pane id to new one.
        let mut ids = BTreeMap::new();
        let mut panes = BTreeMap::new();
        let layout = prune(&ws.layout, 0, &mut |old| {
            if *pane_count == MAX_RESTORED_PANES || ids.contains_key(&old) {
                return None;
            }
            let cwd = folders.get(ws.panes.get(&old)?)?.clone();
            self.next_pane_id += 1;
            let id = self.next_pane_id;
            *pane_count += 1;
            ids.insert(old, id);
            let pane = PaneState {
                id,
                title: format!("pane-{id}"),
                cwd: cwd.clone(),
                start_cwd: cwd,
                agent: None,
                spawned_by: None,
                notification: None,
                waiting_since: Default::default(),
                listening_ports: Vec::new(),
                alive: true,
                launch: None,
            };
            panes.insert(id, pane);
            Some(id)
        });
        let layout = layout?;
        let active_pane = match ids.get(&ws.active_pane) {
            Some(id) => *id,
            None => layout.first_leaf(),
        };
        let cwd = panes.get(&active_pane)?.cwd.clone();
        // The branch belongs to the folder saved for the pane that was active.
        let saved_cwd = ws.panes.get(&ws.active_pane).or_else(|| {
            let (old, _) = ids.iter().find(|(_, new)| **new == active_pane)?;
            ws.panes.get(old)
        });
        let worktree_branch = ws.worktree_branch.clone().filter(|branch| {
            saved_cwd == Some(&cwd) && !branch.is_empty() && !branch.chars().any(char::is_control)
        });
        self.next_workspace_id += 1;
        let id = self.next_workspace_id;
        self.order.push(id);
        self.workspaces.insert(
            id,
            Workspace {
                id,
                name: clean_workspace_name(&ws.name).unwrap_or_else(|| "workspace".to_string()),
                cwd,
                worktree_branch,
                active_pane,
                layout,
                panes,
                git: None,
                git_unreadable: false,
                git_cwd: None,
                worktrees: Vec::new(),
                prs: Vec::new(),
                prs_error: None,
                barn: BTreeMap::new(),
            },
        );
        Some(id)
    }

    /// Appends the saved workspaces under new ids, every pane a plain shell, and returns
    /// how many. `saved` may come from a damaged file: what cannot be repaired is dropped.
    pub fn restore_layout(&mut self, saved: &SavedLayout) -> usize {
        let (mut restored, mut pane_count) = (0, 0);
        let (mut first_id, mut active_id) = (None, None);
        let folders = look_up(&saved.workspaces);
        for (index, ws) in saved.workspaces.iter().enumerate() {
            if restored == MAX_RESTORED_WORKSPACES {
                break;
            }
            let Some(id) = self.place(ws, &folders, &mut pane_count) else {
                continue;
            };
            restored += 1;
            first_id.get_or_insert(id);
            if index == saved.active {
                active_id = Some(id);
            }
        }
        if let Some(id) = active_id.or(first_id) {
            self.active_workspace = Some(id);
            self.bump();
        }
        restored
    }
}

#[cfg(test)]
#[path = "selfcheck_restore_does_not_wait.rs"]
#[allow(clippy::type_complexity)]
mod selfcheck;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(60);
    const SOON: Duration = Duration::from_secs(5);

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn keys(found: &BTreeMap<PathBuf, PathBuf>) -> Vec<PathBuf> {
        found.keys().cloned().collect()
    }

    #[test]
    fn folders_are_looked_up_at_the_same_time() {
        let all = paths(&["a", "b", "c", "d", "e", "f", "g", "h"]);
        let count = all.len();
        let (started, more) = (Mutex::new(0), Condvar::new());
        let found = find_folders(all.iter().map(PathBuf::as_path), LONG, move |p| {
            let mut now = started.lock().expect("lock");
            *now += 1;
            more.notify_all();
            // Times out, instead of hanging, when the others are never started.
            let waited = more.wait_timeout_while(now, SOON, |now| *now < count);
            (!waited.expect("lock").1.timed_out()).then(|| p.to_path_buf())
        });
        assert_eq!(keys(&found), all);
    }

    #[test]
    fn a_folder_that_hangs_is_not_waited_for_past_the_limit() {
        let all = paths(&["a", "hang1", "b", "hang2", "c"]);
        let limit = Duration::from_millis(200);
        let start = Instant::now();
        let found = find_folders(all.iter().map(PathBuf::as_path), limit, |p| {
            if p.to_string_lossy().starts_with("hang") {
                std::thread::sleep(Duration::from_secs(30));
            }
            Some(p.to_path_buf())
        });
        let took = start.elapsed();
        assert!(took >= limit && took < SOON, "{took:?}");
        assert_eq!(keys(&found), paths(&["a", "b", "c"]));
    }

    #[test]
    fn does_not_wait_for_the_limit_once_all_have_answered() {
        let cases: [(&[&str], &[&str]); 4] = [
            (&[], &[]),
            (&["a", "b"], &["a", "b"]),
            (&["a", "none"], &["a"]),
            (&["panic", "a"], &["a"]),
        ];
        for (asked, expected) in cases {
            let all = paths(asked);
            let start = Instant::now();
            let found = find_folders(all.iter().map(PathBuf::as_path), LONG, |p| {
                assert!(p != Path::new("panic"), "a lookup that fails");
                (p != Path::new("none")).then(|| p.to_path_buf())
            });
            assert!(start.elapsed() < SOON, "{asked:?}");
            assert_eq!(keys(&found), paths(expected), "{asked:?}");
        }
    }

    #[test]
    fn looks_up_each_folder_once_and_no_more_than_the_cap() {
        let many: Vec<String> = (0..MAX_RESTORED_PANES + 5)
            .map(|i| format!("{i:04}"))
            .collect();
        let twice: Vec<&str> = many.iter().flat_map(|n| [n.as_str(); 2]).collect();
        let first: Vec<&str> = many[..MAX_RESTORED_PANES]
            .iter()
            .map(String::as_str)
            .collect();
        for (asked, expected) in [(vec!["a", "b", "a", "a"], vec!["a", "b"]), (twice, first)] {
            let all = paths(&asked);
            let calls = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&calls);
            find_folders(all.iter().map(PathBuf::as_path), SOON, move |p| {
                seen.lock().expect("lock").push(p.to_path_buf());
                None
            });
            let mut calls = calls.lock().expect("lock").clone();
            calls.sort();
            assert_eq!(calls, paths(&expected));
        }
    }

    #[test]
    fn restores_each_pane_in_its_folder_or_the_nearest_parent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let here = dir.path().to_path_buf();
        let sub = here.join("sub");
        std::fs::create_dir(&sub).expect("mkdir");
        let cases = [
            (sub.clone(), Some(sub.clone())),
            (here.join("gone").join("deeper"), Some(here.clone())),
            (PathBuf::from("src"), None),
            (sub.clone(), Some(sub.clone())),
        ];
        let tree = (2..=4).fold(SplitNode::Leaf(1), |first, id| SplitNode::Split {
            axis: super::super::SplitAxis::Horizontal,
            ratio: 0.5,
            first: Box::new(first),
            second: Box::new(SplitNode::Leaf(id)),
        });
        let saved = SavedLayout {
            active: 0,
            workspaces: vec![SavedWorkspace {
                name: "w".into(),
                worktree_branch: None,
                active_pane: 1,
                layout: tree,
                panes: (1..).zip(cases.iter().map(|c| c.0.clone())).collect(),
            }],
        };
        let mut mgr = WorkspaceManager::new();
        assert_eq!(mgr.restore_layout(&saved), 1);
        let got: Vec<(PaneId, PathBuf)> = mgr.workspaces()[0]
            .panes
            .iter()
            .map(|(id, pane)| (*id, pane.cwd.clone()))
            .collect();
        let expected: Vec<(PaneId, PathBuf)> =
            (1..).zip(cases.into_iter().filter_map(|c| c.1)).collect();
        assert_eq!(got, expected);
    }
}
