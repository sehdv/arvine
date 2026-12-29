//! The workspaces as a small saved form and back: names, folders and the split layout.
//! Nothing a pane ran, showed or was told is part of it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{clean_workspace_name, PaneId, PaneState, SplitNode, Workspace, WorkspaceManager};

/// Most splits above a pane; a JSON reader that stops at 128 levels still takes the form.
const MAX_SPLIT_DEPTH: usize = 40;
const MAX_RESTORED_WORKSPACES: usize = 64;
const MAX_RESTORED_PANES: usize = 256;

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

impl WorkspaceManager {
    /// The workspaces in display order. A pane whose folder is not UTF-8 cannot be
    /// written out, so it is left out, and with it a workspace that has no other.
    pub fn saved_layout(&self) -> SavedLayout {
        let mut active = 0;
        let mut workspaces = Vec::new();
        for ws in self.workspaces() {
            let mut panes = BTreeMap::new();
            let layout = prune(&ws.layout, 0, &mut |id| {
                let cwd = &ws.panes.get(&id)?.cwd;
                cwd.to_str()?;
                panes.insert(id, cwd.clone());
                Some(id)
            });
            let Some(layout) = layout else {
                continue;
            };
            if self.active_workspace == Some(ws.id) {
                active = workspaces.len();
            }
            let active_pane = if panes.contains_key(&ws.active_pane) {
                ws.active_pane
            } else {
                layout.first_leaf()
            };
            // As on restore, the branch goes when the active pane's folder cannot be kept.
            let folder = ws.panes.get(&ws.active_pane).map(|p| &p.cwd);
            let same_folder = panes.get(&active_pane) == folder;
            workspaces.push(SavedWorkspace {
                name: ws.name.clone(),
                worktree_branch: ws.worktree_branch.clone().filter(|_| same_folder),
                active_pane,
                layout,
                panes,
            });
        }
        SavedLayout { active, workspaces }
    }

    /// Appends the saved workspaces under new ids, every pane a plain shell, and returns
    /// how many. `saved` may come from a damaged file: what cannot be repaired is dropped.
    pub fn restore_layout(&mut self, saved: &SavedLayout) -> usize {
        let (mut restored, mut pane_count) = (0, 0);
        let (mut first_id, mut active_id) = (None, None);
        for (index, ws) in saved.workspaces.iter().enumerate() {
            if restored == MAX_RESTORED_WORKSPACES {
                break;
            }
            // Saved pane id to new one.
            let mut ids = BTreeMap::new();
            let mut panes = BTreeMap::new();
            let layout = prune(&ws.layout, 0, &mut |old| {
                if pane_count == MAX_RESTORED_PANES || ids.contains_key(&old) {
                    return None;
                }
                let cwd = existing_folder(ws.panes.get(&old)?)?.to_path_buf();
                self.next_pane_id += 1;
                let id = self.next_pane_id;
                pane_count += 1;
                ids.insert(old, id);
                let pane = PaneState {
                    id,
                    title: format!("pane-{id}"),
                    cwd: cwd.clone(),
                    start_cwd: cwd,
                    agent: None,
                    spawned_by: None,
                    notification: None,
                    listening_ports: Vec::new(),
                    alive: true,
                    launch: None,
                };
                panes.insert(id, pane);
                Some(id)
            });
            let Some(layout) = layout else {
                continue;
            };
            let active_pane = match ids.get(&ws.active_pane) {
                Some(id) => *id,
                None => layout.first_leaf(),
            };
            let Some(cwd) = panes.get(&active_pane).map(|p| p.cwd.clone()) else {
                continue;
            };
            // The branch belongs to the folder saved for the pane that was active.
            let saved_cwd = ws.panes.get(&ws.active_pane).or_else(|| {
                let (old, _) = ids.iter().find(|(_, new)| **new == active_pane)?;
                ws.panes.get(old)
            });
            let worktree_branch = ws.worktree_branch.clone().filter(|branch| {
                saved_cwd == Some(&cwd)
                    && !branch.is_empty()
                    && !branch.chars().any(char::is_control)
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
