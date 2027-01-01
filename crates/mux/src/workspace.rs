use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::barn::{
    cap_utf8, BarnEntry, MAX_BARN_ENTRIES, MAX_BARN_KEY_BYTES, MAX_BARN_VALUE_BYTES,
};
use crate::git::{GitSummary, PullRequestInfo, WorktreeInfo};
use crate::review::{ReviewMode, ReviewQueue};
use crate::wake::Wake;

mod lineage;
pub mod restore;
mod review;

pub(crate) use review::review_files;

pub use lineage::AgentLimits;

pub type WorkspaceId = u64;
pub type PaneId = u64;

/// Most panes allowed stacked top to bottom in one column.
pub const MAX_VERTICAL_STACK: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Claude,
    Codex,
    Agy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub title: Option<String>,
    pub body: String,
    #[serde(default)]
    pub kind: NoticeKind,
}

/// What a notice asks of the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoticeKind {
    NeedsInput,
    #[default]
    Finished,
    Failed,
}

/// Wording in unlabelled notices (OSC 9/99/777, `notify` without `--kind`) that waits on the user.
const NEEDS_INPUT_PHRASES: [&str; 10] = [
    "permission",
    "approve",
    "needs approval",
    "requires approval",
    "waiting for input",
    "waiting for your input",
    "needs your",
    "needs input",
    "could not start",
    "could not detach",
];

impl NoticeKind {
    fn classify(title: Option<&str>, body: &str) -> Self {
        let text = format!("{} {body}", title.unwrap_or("")).to_ascii_lowercase();
        if NEEDS_INPUT_PHRASES.iter().any(|p| text.contains(p)) {
            Self::NeedsInput
        } else {
            Self::Finished
        }
    }
}

/// How a pane's process is started: program, arguments, extra environment, and whether the pane stays open after exit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSpec {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub keep_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneState {
    pub id: PaneId,
    pub title: String,
    /// Live directory: the creation directory until the shell reports another (OSC 7).
    pub cwd: PathBuf,
    /// Directory the pane was created in; respawn fallback if `cwd` was deleted.
    #[serde(default)]
    pub start_cwd: PathBuf,
    pub agent: Option<AgentKind>,
    /// Pane that launched this one through an agent tool call; None for GUI/CLI panes.
    #[serde(default)]
    pub spawned_by: Option<PaneId>,
    pub notification: Option<Notification>,
    /// When the unread notice came. Kept in memory only.
    #[serde(skip)]
    pub waiting_since: crate::waiting::Since,
    pub listening_ports: Vec<u16>,
    pub alive: bool,
    #[serde(default)]
    pub launch: Option<LaunchSpec>,
}

impl PaneState {
    /// Raises a notice; without `kind` the text decides. Finished never hides an unread NeedsInput or Failed.
    pub fn notify(&mut self, title: Option<String>, body: String, kind: Option<NoticeKind>) {
        let kind = kind.unwrap_or_else(|| NoticeKind::classify(title.as_deref(), &body));
        let outranks = |n: &Notification| n.kind != NoticeKind::Finished;
        if kind == NoticeKind::Finished && self.notification.as_ref().is_some_and(outranks) {
            return;
        }
        if self.notification.as_ref().map(|n| n.kind) != Some(kind) {
            self.waiting_since.0 = Some(Instant::now());
        }
        self.notification = Some(Notification { title, body, kind });
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SplitNode {
    Leaf(PaneId),
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<SplitNode>,
        second: Box<SplitNode>,
    },
}

pub(crate) fn h_split(first: SplitNode, second: SplitNode) -> SplitNode {
    SplitNode::Split {
        axis: SplitAxis::Horizontal,
        ratio: 0.5,
        first: Box::new(first),
        second: Box::new(second),
    }
}

impl SplitNode {
    pub fn ratio(&self) -> Option<f32> {
        match self {
            SplitNode::Leaf(_) => None,
            SplitNode::Split { ratio, .. } => Some(*ratio),
        }
    }

    pub fn set_ratio(&mut self, ratio: f32) -> bool {
        if ratio.is_nan() {
            return false;
        }
        match self {
            SplitNode::Leaf(_) => false,
            SplitNode::Split { ratio: r, .. } => {
                *r = ratio.clamp(0.1, 0.9);
                true
            }
        }
    }

    /// Set the ratio of the split reached by `path` (false = first child, true = second).
    pub fn set_ratio_at(&mut self, path: &[bool], ratio: f32) -> bool {
        match (path.split_first(), &mut *self) {
            (None, node) => node.set_ratio(ratio),
            (
                Some((&second, rest)),
                SplitNode::Split {
                    first: f,
                    second: s,
                    ..
                },
            ) => if second { s } else { f }.set_ratio_at(rest, ratio),
            _ => false,
        }
    }

    /// Tallest column if `target` were split down: target counts 2, other leaves 1.
    pub(crate) fn stack_height_if_split_down(&self, target: PaneId) -> usize {
        match self {
            SplitNode::Leaf(id) => {
                if *id == target {
                    2
                } else {
                    1
                }
            }
            SplitNode::Split {
                axis,
                first,
                second,
                ..
            } => {
                let (a, b) = (
                    first.stack_height_if_split_down(target),
                    second.stack_height_if_split_down(target),
                );
                if *axis == SplitAxis::Vertical {
                    a + b
                } else {
                    a.max(b)
                }
            }
        }
    }

    pub(crate) fn contains(&self, id: PaneId) -> bool {
        match self {
            SplitNode::Leaf(x) => *x == id,
            SplitNode::Split { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }

    /// Sideways split: add `new_pane` as a new full-height column right of the column holding `target`.
    fn split_column(&mut self, target: PaneId, new_pane: PaneId) -> bool {
        if !self.contains(target) {
            return false;
        }
        if let SplitNode::Split {
            axis: SplitAxis::Horizontal,
            first,
            second,
            ..
        } = self
        {
            return first.split_column(target, new_pane) || second.split_column(target, new_pane);
        }
        let old = std::mem::replace(self, SplitNode::Leaf(new_pane));
        *self = h_split(old, SplitNode::Leaf(new_pane));
        true
    }

    pub(crate) fn split_leaf(&mut self, target: PaneId, new_pane: PaneId, axis: SplitAxis) -> bool {
        match self {
            SplitNode::Leaf(id) if *id == target => {
                *self = SplitNode::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(SplitNode::Leaf(target)),
                    second: Box::new(SplitNode::Leaf(new_pane)),
                };
                true
            }
            SplitNode::Leaf(_) => false,
            SplitNode::Split { first, second, .. } => {
                first.split_leaf(target, new_pane, axis)
                    || second.split_leaf(target, new_pane, axis)
            }
        }
    }

    pub(crate) fn remove_leaf(&mut self, target: PaneId) -> RemoveOutcome {
        match self {
            SplitNode::Leaf(id) if *id == target => RemoveOutcome::RemovedSelf,
            SplitNode::Leaf(_) => RemoveOutcome::NotFound,
            SplitNode::Split { first, second, .. } => match first.remove_leaf(target) {
                RemoveOutcome::RemovedSelf => {
                    let survivor = (**second).clone();
                    *self = survivor;
                    RemoveOutcome::Collapsed
                }
                RemoveOutcome::Collapsed => RemoveOutcome::Collapsed,
                RemoveOutcome::NotFound => match second.remove_leaf(target) {
                    RemoveOutcome::RemovedSelf => {
                        let survivor = (**first).clone();
                        *self = survivor;
                        RemoveOutcome::Collapsed
                    }
                    other => other,
                },
            },
        }
    }

    pub fn first_leaf(&self) -> PaneId {
        match self {
            SplitNode::Leaf(id) => *id,
            SplitNode::Split { first, .. } => first.first_leaf(),
        }
    }
}

pub(crate) enum RemoveOutcome {
    RemovedSelf,
    Collapsed,
    NotFound,
}

/// Where `WorkspaceManager::move_pane` puts the pane.
#[derive(Debug, Clone, PartialEq)]
pub enum MoveTarget {
    Workspace(WorkspaceId),
    New { name: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    pub cwd: PathBuf,
    pub worktree_branch: Option<String>,
    pub active_pane: PaneId,
    pub layout: SplitNode,
    pub panes: BTreeMap<PaneId, PaneState>,
    pub git: Option<GitSummary>,
    /// Git answered that it cannot read `cwd`.
    #[serde(skip)]
    pub git_unreadable: bool,
    /// The folder `git` was read in.
    #[serde(skip)]
    git_cwd: Option<PathBuf>,
    #[serde(default)]
    pub worktrees: Vec<WorktreeInfo>,
    #[serde(default)]
    pub prs: Vec<PullRequestInfo>,
    /// Why the last pull request listing failed.
    #[serde(skip)]
    pub prs_error: Option<String>,
    #[serde(default)]
    pub barn: BTreeMap<String, BarnEntry>,
}

impl Workspace {
    /// Workspace directory (crumb, git summary, diff) tracks the active pane's live cwd.
    pub(crate) fn follow_active_cwd(&mut self) {
        if let Some(p) = self.panes.get(&self.active_pane) {
            if self.cwd != p.cwd {
                self.cwd = p.cwd.clone();
                // `git` stays until git answers for the new directory.
                self.git_unreadable = false;
                // They belong to the old directory; a failed re-listing must not keep them.
                self.worktrees.clear();
                self.prs.clear();
                self.prs_error = None;
            }
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct WorkspaceManager {
    next_workspace_id: WorkspaceId,
    next_pane_id: PaneId,
    next_barn_seq: u64,
    #[serde(skip)]
    feed_seq: BTreeMap<(WorkspaceId, PaneId), u64>,
    /// shortcut: entries live until the pane or source workspace closes, a few bytes per move
    #[serde(skip)]
    moved_from: BTreeSet<(WorkspaceId, PaneId)>,
    #[serde(default)]
    revision: u64,
    #[serde(skip)]
    wake: Wake,
    #[serde(skip)]
    review_queue: ReviewQueue,
    #[serde(skip)]
    review_mode: ReviewMode,
    #[serde(skip)]
    stale_worktrees: BTreeSet<WorkspaceId>,
    #[serde(skip)]
    pub(crate) file_to_show: Option<crate::show_file::FileToShow>,
    active_workspace: Option<WorkspaceId>,
    order: Vec<WorkspaceId>,
    workspaces: BTreeMap<WorkspaceId, Workspace>,
    #[serde(skip)]
    closed: Vec<restore::ClosedWorkspace>,
}

impl WorkspaceManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Monotonic counter incremented on every state mutation so UI render loops
    /// can skip cloning/repainting when nothing changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Signal fired on every revision bump so the UI can sleep until something changes.
    pub fn wake(&self) -> Wake {
        self.wake.clone()
    }

    pub(crate) fn bump(&mut self) {
        self.revision += 1;
        self.wake.notify();
    }

    /// The workspace, unless it has left `cwd` since a result for that directory was asked for.
    fn still_at(&mut self, ws_id: WorkspaceId, cwd: &Path) -> Option<&mut Workspace> {
        self.workspaces.get_mut(&ws_id).filter(|ws| ws.cwd == cwd)
    }

    pub fn set_workspace_git(&mut self, ws_id: WorkspaceId, cwd: &Path, git: GitSummary) -> bool {
        let Some(ws) = self.still_at(ws_id, cwd) else {
            return false;
        };
        let changed = ws.git_unreadable || ws.git.as_ref() != Some(&git);
        ws.git = Some(git);
        ws.git_cwd = Some(cwd.to_path_buf());
        ws.git_unreadable = false;
        if changed {
            self.bump();
        }
        changed
    }

    /// Git gave no summary of `cwd`. A time-out says nothing about the folder, so it drops only
    /// the state of another one.
    pub fn git_failed(&mut self, ws_id: WorkspaceId, cwd: &Path, timed_out: bool) -> bool {
        let Some(ws) = self.still_at(ws_id, cwd) else {
            return false;
        };
        let stale = !timed_out || ws.git_cwd.as_deref() != Some(cwd);
        let dropped = stale && ws.git.take().is_some();
        let marked = !timed_out && !ws.git_unreadable;
        ws.git_unreadable |= !timed_out;
        if dropped || marked {
            self.bump();
        }
        dropped || marked
    }

    pub fn set_workspace_worktrees(
        &mut self,
        ws_id: WorkspaceId,
        cwd: &Path,
        worktrees: Vec<WorktreeInfo>,
    ) -> bool {
        if let Some(ws) = self.still_at(ws_id, cwd) {
            if ws.worktrees != worktrees {
                ws.worktrees = worktrees;
                self.bump();
                return true;
            }
        }
        false
    }

    /// A failed listing keeps the older list and its reason, which the caller has redacted.
    pub fn set_workspace_prs(
        &mut self,
        ws_id: WorkspaceId,
        cwd: &Path,
        listed: Result<Vec<PullRequestInfo>, String>,
    ) -> bool {
        let Some(ws) = self.still_at(ws_id, cwd) else {
            return false;
        };
        let (prs, error) = match listed {
            Ok(prs) => (Some(prs), None),
            Err(why) => (None, Some(why)),
        };
        let prs = prs.filter(|prs| *prs != ws.prs);
        if prs.is_none() && error == ws.prs_error {
            return false;
        }
        if let Some(prs) = prs {
            ws.prs = prs;
        }
        ws.prs_error = error;
        self.bump();
        true
    }

    /// Record a pane's live directory (from OSC 7). Ignores non-directories and repeats.
    /// The workspace directory follows only the active pane. Returns true if anything changed.
    pub fn set_pane_cwd(&mut self, ws_id: WorkspaceId, pane_id: PaneId, path: PathBuf) -> bool {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return false;
        };
        let Some(pane) = ws.panes.get_mut(&pane_id) else {
            return false;
        };
        // `/` or `C:` as a shell reports it on Windows: a restart would drop the pane.
        let path = if path.is_absolute() {
            path
        } else {
            match std::path::absolute(&path) {
                Ok(full) => full,
                Err(_) => return false,
            }
        };
        if pane.cwd == path || !path.is_dir() {
            return false;
        }
        pane.cwd = path;
        ws.follow_active_cwd();
        self.bump();
        true
    }

    pub fn active_workspace_id(&self) -> Option<WorkspaceId> {
        self.active_workspace
    }

    pub fn workspace(&self, id: WorkspaceId) -> Option<&Workspace> {
        self.workspaces.get(&id)
    }

    pub fn workspace_mut(&mut self, id: WorkspaceId) -> Option<&mut Workspace> {
        self.workspaces.get_mut(&id)
    }

    pub fn workspaces(&self) -> Vec<&Workspace> {
        self.order
            .iter()
            .filter_map(|id| self.workspaces.get(id))
            .collect()
    }

    pub fn create_workspace(
        &mut self,
        name: impl Into<String>,
        cwd: PathBuf,
    ) -> (WorkspaceId, PaneId) {
        self.next_workspace_id += 1;
        self.next_pane_id += 1;
        let ws_id = self.next_workspace_id;
        let pane_id = self.next_pane_id;
        let title = clean_workspace_name(&name.into()).unwrap_or_else(|| "workspace".to_string());

        let pane = PaneState {
            id: pane_id,
            title: title.clone(),
            cwd: cwd.clone(),
            start_cwd: cwd.clone(),
            agent: None,
            spawned_by: None,
            notification: None,
            waiting_since: Default::default(),
            listening_ports: Vec::new(),
            alive: true,
            launch: None,
        };
        let mut panes = BTreeMap::new();
        panes.insert(pane_id, pane);

        let ws = Workspace {
            id: ws_id,
            name: title,
            cwd,
            worktree_branch: None,
            active_pane: pane_id,
            layout: SplitNode::Leaf(pane_id),
            panes,
            git: None,
            git_unreadable: false,
            git_cwd: None,
            worktrees: Vec::new(),
            prs: Vec::new(),
            prs_error: None,
            barn: BTreeMap::new(),
        };
        self.order.push(ws_id);
        self.workspaces.insert(ws_id, ws);
        self.active_workspace = Some(ws_id);
        self.bump();
        (ws_id, pane_id)
    }

    /// Shows the workspace; every pane is then on screen, so their notices are seen.
    pub fn select_workspace(&mut self, ws_id: WorkspaceId) -> Result<(), String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        ws.panes.values_mut().for_each(|p| p.notification = None);
        self.active_workspace = Some(ws_id);
        self.bump();
        Ok(())
    }

    pub fn close_workspace(&mut self, ws_id: WorkspaceId) -> Result<(), String> {
        self.remember_closed(ws_id);
        if self.workspaces.remove(&ws_id).is_none() {
            return Err(format!("workspace {ws_id} not found"));
        }
        self.order.retain(|id| *id != ws_id);
        self.moved_from.retain(|(w, _)| *w != ws_id);
        if self.active_workspace == Some(ws_id) {
            self.active_workspace = self.order.first().copied();
        }
        self.bump();
        Ok(())
    }

    pub fn split_pane(
        &mut self,
        ws_id: WorkspaceId,
        target_pane: PaneId,
        axis: SplitAxis,
    ) -> Result<PaneId, String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        let Some(source) = ws.panes.get(&target_pane).cloned() else {
            return Err(format!("pane {target_pane} not found in workspace {ws_id}"));
        };
        if axis == SplitAxis::Vertical
            && ws.layout.stack_height_if_split_down(target_pane) > MAX_VERTICAL_STACK
        {
            return Err(format!(
                "cannot stack more than {MAX_VERTICAL_STACK} panes vertically"
            ));
        }
        self.next_pane_id += 1;
        let new_id = self.next_pane_id;
        let placed = if axis == SplitAxis::Horizontal {
            ws.layout.split_column(target_pane, new_id)
        } else {
            ws.layout.split_leaf(target_pane, new_id, axis)
        };
        if !placed {
            return Err(format!("pane {target_pane} not found in workspace layout"));
        }
        ws.panes.insert(
            new_id,
            PaneState {
                id: new_id,
                title: format!("pane-{new_id}"),
                cwd: source.cwd,
                start_cwd: source.start_cwd,
                agent: None,
                spawned_by: None,
                notification: None,
                waiting_since: Default::default(),
                listening_ports: Vec::new(),
                alive: true,
                launch: None,
            },
        );
        ws.active_pane = new_id;
        ws.follow_active_cwd();
        self.bump();
        Ok(new_id)
    }

    pub fn set_pane_launch(
        &mut self,
        ws_id: WorkspaceId,
        pane_id: PaneId,
        spec: LaunchSpec,
    ) -> Result<(), String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        let Some(pane) = ws.panes.get_mut(&pane_id) else {
            return Err(format!("pane {pane_id} not found in workspace {ws_id}"));
        };
        pane.launch = Some(spec);
        self.bump();
        Ok(())
    }

    pub fn clear_pane_launch(&mut self, ws_id: WorkspaceId, pane_id: PaneId) -> Result<(), String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        let Some(pane) = ws.panes.get_mut(&pane_id) else {
            return Err(format!("pane {pane_id} not found in workspace {ws_id}"));
        };
        pane.launch = None;
        self.bump();
        Ok(())
    }

    pub fn pane_launch(&self, ws_id: WorkspaceId, pane_id: PaneId) -> Option<&LaunchSpec> {
        self.workspaces
            .get(&ws_id)?
            .panes
            .get(&pane_id)?
            .launch
            .as_ref()
    }

    pub fn close_pane(&mut self, ws_id: WorkspaceId, pane_id: PaneId) -> Result<(), String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        if !ws.panes.contains_key(&pane_id) {
            return Err(format!("pane {pane_id} not found in workspace {ws_id}"));
        }
        if ws.panes.len() <= 1 {
            return Err(
                "cannot close the last pane in a workspace; close the workspace instead"
                    .to_string(),
            );
        }
        if matches!(ws.layout.remove_leaf(pane_id), RemoveOutcome::NotFound) {
            return Err(format!("pane {pane_id} missing from layout"));
        }
        self.reparent_children(ws_id, pane_id);
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        ws.panes.remove(&pane_id);
        if ws.active_pane == pane_id {
            ws.active_pane = ws.layout.first_leaf();
            ws.follow_active_cwd();
        }
        self.moved_from.retain(|(_, p)| *p != pane_id);
        self.bump();
        Ok(())
    }

    pub fn locate_pane(&self, pane: PaneId) -> Option<WorkspaceId> {
        self.workspaces
            .values()
            .find(|w| w.panes.contains_key(&pane))
            .map(|w| w.id)
    }

    pub fn moved_from(&self, ws: WorkspaceId, pane: PaneId) -> bool {
        self.moved_from.contains(&(ws, pane))
    }

    /// Current workspace of a pane that was moved out of `ws`; None for any other pane.
    pub fn redirect_moved(&self, ws: WorkspaceId, pane: PaneId) -> Option<WorkspaceId> {
        if !self.moved_from(ws, pane) {
            return None;
        }
        self.locate_pane(pane).filter(|w| *w != ws)
    }

    /// Move a pane (and its pty, which is keyed by the global pane id) to another workspace,
    /// or into a new one. Barn entries stay in the source workspace.
    pub fn move_pane(
        &mut self,
        ws: WorkspaceId,
        pane: PaneId,
        target: MoveTarget,
    ) -> Result<WorkspaceId, String> {
        let Some(src) = self.workspaces.get(&ws) else {
            return Err(format!("workspace {ws} not found"));
        };
        if !src.panes.contains_key(&pane) {
            return Err(format!("pane {pane} not found in workspace {ws}"));
        }
        if src.panes.len() <= 1 {
            return Err(format!(
                "pane {pane} is the only pane of workspace {ws}; close the workspace instead"
            ));
        }
        if let MoveTarget::Workspace(dest) = &target {
            if *dest == ws {
                return Err(format!("pane is already in workspace {ws}"));
            }
            if !self.workspaces.contains_key(dest) {
                return Err(format!("workspace {dest} not found"));
            }
        }
        let Some(src) = self.workspaces.get_mut(&ws) else {
            return Err(format!("workspace {ws} not found"));
        };
        if matches!(src.layout.remove_leaf(pane), RemoveOutcome::NotFound) {
            return Err(format!("pane {pane} missing from layout"));
        }
        let Some(state) = src.panes.remove(&pane) else {
            return Err(format!("pane {pane} not found in workspace {ws}"));
        };
        if src.active_pane == pane {
            src.active_pane = src.layout.first_leaf();
            src.follow_active_cwd();
        }
        let dest = match target {
            MoveTarget::Workspace(dest) => {
                if let Some(d) = self.workspaces.get_mut(&dest) {
                    let anchor = d.active_pane;
                    d.panes.insert(pane, state);
                    if !d.layout.split_column(anchor, pane) {
                        let old = std::mem::replace(&mut d.layout, SplitNode::Leaf(pane));
                        d.layout = h_split(old, SplitNode::Leaf(pane));
                    }
                    d.active_pane = pane;
                    d.follow_active_cwd();
                }
                dest
            }
            MoveTarget::New { name } => {
                self.next_workspace_id += 1;
                let id = self.next_workspace_id;
                let title = name
                    .as_deref()
                    .and_then(clean_workspace_name)
                    .unwrap_or_else(|| "workspace".to_string());
                let new_ws = Workspace {
                    id,
                    name: title,
                    cwd: state.cwd.clone(),
                    worktree_branch: None,
                    active_pane: pane,
                    layout: SplitNode::Leaf(pane),
                    panes: BTreeMap::from([(pane, state)]),
                    git: None,
                    git_unreadable: false,
                    git_cwd: None,
                    worktrees: Vec::new(),
                    prs: Vec::new(),
                    prs_error: None,
                    barn: BTreeMap::new(),
                };
                self.order.push(id);
                self.workspaces.insert(id, new_ws);
                id
            }
        };
        if let Some(seq) = self.feed_seq.remove(&(ws, pane)) {
            self.feed_seq.insert((dest, pane), seq);
        }
        self.moved_from.remove(&(dest, pane));
        self.moved_from.insert((ws, pane));
        self.active_workspace = Some(dest);
        self.bump();
        Ok(dest)
    }

    pub fn focus_pane(&mut self, ws_id: WorkspaceId, pane_id: PaneId) -> Result<(), String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        let Some(pane) = ws.panes.get_mut(&pane_id) else {
            return Err(format!("pane {pane_id} not found in workspace {ws_id}"));
        };
        pane.notification = None;
        ws.active_pane = pane_id;
        ws.follow_active_cwd();
        if self.active_workspace != Some(ws_id) {
            return self.select_workspace(ws_id);
        }
        self.bump();
        Ok(())
    }

    /// The user typed or pasted into the pane, so its notice is answered.
    pub fn clear_notice(&mut self, ws_id: WorkspaceId, pane_id: PaneId) {
        let pane = self.workspaces.get_mut(&ws_id);
        let pane = pane.and_then(|ws| ws.panes.get_mut(&pane_id));
        if pane.is_some_and(|p| p.notification.take().is_some()) {
            self.bump();
        }
    }

    pub fn resize_root(&mut self, ws_id: WorkspaceId, ratio: f32) -> Result<(), String> {
        if ratio.is_nan() {
            return Err("split ratio must not be NaN".to_string());
        }
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        if !ws.layout.set_ratio(ratio) {
            return Err(format!("workspace {ws_id} has no split to resize"));
        }
        self.bump();
        Ok(())
    }

    /// Rename a workspace. The name is trimmed and capped at `MAX_WORKSPACE_NAME_CHARS`; an
    /// empty name is rejected. Renaming to the current name changes nothing.
    pub fn rename_workspace(&mut self, ws_id: WorkspaceId, name: &str) -> Result<String, String> {
        let Some(clean) = clean_workspace_name(name) else {
            return Err("workspace name must not be empty".to_string());
        };
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        if ws.name != clean {
            ws.name = clean.clone();
            self.bump();
        }
        Ok(clean)
    }

    /// Resize the split at `path` below the workspace root (empty path = the root split).
    pub fn resize_split(
        &mut self,
        ws_id: WorkspaceId,
        path: &[bool],
        ratio: f32,
    ) -> Result<(), String> {
        if ratio.is_nan() {
            return Err("split ratio must not be NaN".to_string());
        }
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        if !ws.layout.set_ratio_at(path, ratio) {
            return Err(format!("workspace {ws_id} has no split at that path"));
        }
        self.bump();
        Ok(())
    }

    pub fn notify_pane(
        &mut self,
        ws_id: WorkspaceId,
        pane_id: PaneId,
        title: Option<String>,
        body: String,
    ) -> Result<(), String> {
        self.notify_pane_as(ws_id, pane_id, title, body, None)
    }

    /// `notify_pane` with the kind stated by the sender.
    pub fn notify_pane_as(
        &mut self,
        ws_id: WorkspaceId,
        pane_id: PaneId,
        title: Option<String>,
        body: String,
        kind: Option<NoticeKind>,
    ) -> Result<(), String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        let Some(pane) = ws.panes.get_mut(&pane_id) else {
            return Err(format!("pane {pane_id} not found in workspace {ws_id}"));
        };
        pane.notify(title, body, kind);
        self.bump();
        Ok(())
    }

    fn barn_put(
        &mut self,
        ws_id: WorkspaceId,
        key: String,
        value: String,
        author_pane: Option<PaneId>,
    ) -> Result<BarnEntry, String> {
        let trimmed_key = key.trim();
        if trimmed_key.is_empty() {
            return Err("barn key must not be empty".to_string());
        }
        if value.trim().is_empty() {
            return Err("barn value must not be empty".to_string());
        }
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        if let Some(pid) = author_pane {
            if !ws.panes.contains_key(&pid) {
                return Err(format!("author pane {pid} not found in workspace {ws_id}"));
            }
        }

        let norm_key = cap_utf8(trimmed_key.to_string(), MAX_BARN_KEY_BYTES);
        let norm_val = cap_utf8(value, MAX_BARN_VALUE_BYTES);

        if !ws.barn.contains_key(&norm_key) && ws.barn.len() >= MAX_BARN_ENTRIES {
            let victim = ws
                .barn
                .values()
                .min_by_key(|e| (e.order_seq, e.key.clone()))
                .map(|e| e.key.clone());
            if let Some(old_key) = victim {
                ws.barn.remove(&old_key);
            }
        }

        self.next_barn_seq += 1;
        let revision = ws.barn.get(&norm_key).map_or(1, |prev| prev.revision + 1);
        let entry = BarnEntry {
            key: norm_key.clone(),
            value: norm_val,
            author_pane,
            revision,
            order_seq: self.next_barn_seq,
        };
        ws.barn.insert(norm_key, entry.clone());
        self.bump();
        Ok(entry)
    }

    /// Post a tool-use feed entry for `pane`; the hook is the only writer of the Barn.
    /// Returns `None` when no free key was found. The same call id replaces its entry; when
    /// the barn is full the oldest entry is evicted. Counters live in memory only and are
    /// re-derived from existing keys.
    pub fn feed_post(
        &mut self,
        ws_id: WorkspaceId,
        pane: PaneId,
        value: String,
    ) -> Result<Option<BarnEntry>, String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        if !ws.panes.contains_key(&pane) {
            return Err(format!("pane {pane} not found in workspace {ws_id}"));
        }
        if value.trim().is_empty() {
            return Err("feed value must not be empty".to_string());
        }
        let prefix = format!("feed/{pane}/");
        if let Some(call) = FeedCall::parse(&value) {
            // Only this pane's feed keys are scanned (the barn caps them anyway).
            let found = ws
                .barn
                .range(prefix.clone()..)
                .take_while(|(k, _)| k.starts_with(&prefix))
                .find(|(_, e)| FeedCall::parse(&e.value).is_some_and(|c| c.id == call.id))
                .map(|(k, e)| (k.clone(), FeedCall::parse(&e.value)));
            if let Some((key, old)) = found {
                // A late "requested" must not undo a finished outcome.
                if old.is_some_and(|o| o.done) && !call.done {
                    return Ok(ws.barn.get(&key).cloned());
                }
                return self.barn_put(ws_id, key, value, Some(pane)).map(Some);
            }
        }
        if ws.barn.len() >= MAX_BARN_ENTRIES {
            let victim = ws
                .barn
                .values()
                .min_by_key(|e| (e.order_seq, e.key.clone()))
                .map(|e| e.key.clone());
            if let Some(old_key) = victim {
                ws.barn.remove(&old_key);
            }
        }
        let seq = match self.feed_seq.get(&(ws_id, pane)) {
            Some(n) => *n,
            None => ws
                .barn
                .range(prefix.clone()..)
                .take_while(|(k, _)| k.starts_with(&prefix))
                .filter_map(|(k, _)| k[prefix.len()..].parse::<u64>().ok())
                .max()
                .unwrap_or(0),
        };
        // Skip keys somebody else holds; bounded so a hostile barn cannot loop forever.
        let free = (1..=MAX_FEED_KEY_SKIPS)
            .map(|d| (seq + d, format!("{prefix}{:010}", seq + d)))
            .find(|(_, k)| !ws.barn.contains_key(k));
        let Some((next, key)) = free else {
            return Ok(None);
        };
        self.feed_seq.insert((ws_id, pane), next);
        let entry = self.barn_put(ws_id, key, value, Some(pane))?;
        Ok(Some(entry))
    }

    pub fn barn_get(&self, ws_id: WorkspaceId, key: &str) -> Result<Option<BarnEntry>, String> {
        let Some(ws) = self.workspaces.get(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        let norm_key = cap_utf8(key.trim().to_string(), MAX_BARN_KEY_BYTES);
        Ok(ws.barn.get(&norm_key).cloned())
    }

    pub fn barn_list(&self, ws_id: WorkspaceId) -> Result<Vec<BarnEntry>, String> {
        let Some(ws) = self.workspaces.get(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        let mut entries: Vec<BarnEntry> = ws.barn.values().cloned().collect();
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(entries)
    }

    pub fn barn_delete(&mut self, ws_id: WorkspaceId, key: &str) -> Result<bool, String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        let norm_key = cap_utf8(key.trim().to_string(), MAX_BARN_KEY_BYTES);
        let removed = ws.barn.remove(&norm_key).is_some();
        if removed {
            self.bump();
        }
        Ok(removed)
    }

    pub fn barn_clear(&mut self, ws_id: WorkspaceId) -> Result<usize, String> {
        let Some(ws) = self.workspaces.get_mut(&ws_id) else {
            return Err(format!("workspace {ws_id} not found"));
        };
        let removed = ws.barn.len();
        ws.barn.clear();
        if removed > 0 {
            self.bump();
        }
        Ok(removed)
    }
}

const MAX_FEED_KEY_SKIPS: u64 = 1024;

/// The call id and finished-ness of a feed value, when it carries an `id`.
struct FeedCall {
    id: String,
    done: bool,
}

impl FeedCall {
    fn parse(value: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(value).ok()?;
        let id = v.get("id")?.as_str()?.to_string();
        let done = matches!(v.get("outcome")?.as_str(), Some("ok" | "failed"));
        Some(Self { id, done })
    }
}

/// Longest workspace name kept, in characters.
pub const MAX_WORKSPACE_NAME_CHARS: usize = 48;

/// Drop control characters, trim `raw` and cap it at `MAX_WORKSPACE_NAME_CHARS`; None when
/// nothing is left. Every name entry point (create, rename) goes through here.
pub fn clean_workspace_name(raw: &str) -> Option<String> {
    let name: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_WORKSPACE_NAME_CHARS)
        .collect();
    let name = name.trim_end().to_string();
    (!name.is_empty()).then_some(name)
}

/// Guess the agent from a terminal title or command line: its name as a word of its own, or
/// as the program at the end of a path. A folder with the name is not an agent.
// shortcut: paths are split at spaces, so a folder such as "the claude notes" still counts;
// telling them apart needs the program and working folder as separate fields.
pub fn detect_agent_from_hint(hint: &str) -> Option<AgentKind> {
    let lower = hint.to_ascii_lowercase();
    lower.split_whitespace().find_map(|word| {
        // Punctuation around a word goes; a leading dot or dash is part of the name.
        let keep = |c: char| c.is_alphanumeric() || "-_/\\".contains(c);
        let lead = |c: char| !keep(c) && c != '.';
        let word = word.trim_end_matches(|c: char| !keep(c));
        // An npm package, with or without a version; anything longer is a folder.
        let scoped = word.trim_start_matches(|c: char| lead(c) && c != '@');
        for (package, agent) in [
            ("@openai/codex", AgentKind::Codex),
            ("@anthropic-ai/claude-code", AgentKind::Claude),
        ] {
            let version = scoped.strip_prefix(package);
            if version
                .is_some_and(|v| v.is_empty() || v.starts_with('@') && !v.contains(['/', '\\']))
            {
                return Some(agent);
            }
        }
        // tmux titles the terminal `session:index:name`.
        // shortcut: any such word counts, e.g. grep's `src:12:codex`; telling them apart needs
        // the title's source.
        let word = word.trim_start_matches(lead);
        let word = match word.split(':').collect::<Vec<_>>()[..] {
            [_, index, name] if !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()) => {
                name.trim_start_matches(lead)
            }
            _ => word,
        };
        let mut parts = word.rsplit(['/', '\\']);
        let file = parts.next()?;
        let program = [".exe", ".cmd", ".ps1"]
            .iter()
            .find_map(|ext| file.strip_suffix(ext));
        // A bare file at the end of a path is a folder, unless it sits in a bin folder.
        if program.is_none() && !matches!(parts.next(), None | Some("bin" | ".bin")) {
            return None;
        }
        match program.unwrap_or(file) {
            "claude" | "claude-code" => Some(AgentKind::Claude),
            "codex" | "openai-codex" => Some(AgentKind::Codex),
            "agy" | "antigravity" => Some(AgentKind::Agy),
            _ => None,
        }
    })
}

/// `PATH` with `shims` first, under the variable's inherited spelling (`Path` on Windows).
fn shim_path(
    shims: PathBuf,
    vars: impl Iterator<Item = (OsString, OsString)>,
) -> Option<(String, String)> {
    let (key, path) = vars
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v)))
        .find(|(k, _)| k == "PATH" || cfg!(windows) && k.eq_ignore_ascii_case("PATH"))
        .unwrap_or_else(|| ("PATH".into(), OsString::new()));
    let rest = std::env::split_paths(&path).filter(|p| *p != shims && !p.as_os_str().is_empty());
    let joined = std::env::join_paths(std::iter::once(shims.clone()).chain(rest)).ok()?;
    Some((key, joined.into_string().ok()?))
}

/// Environment injected into a pane: the `ARVINE_*` coordination variables, and `PATH` with
/// `$ARVINE_HOME/shims` first.
/// Agent credentials and endpoints are never set here; a pane sees only what the app inherited.
pub fn pane_env(
    home: &std::path::Path,
    workspace_id: Option<&str>,
    pane_id: Option<&str>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("ARVINE_HOME".to_string(), home.display().to_string());
    if let Some(ws) = workspace_id {
        env.insert("ARVINE_WORKSPACE".to_string(), ws.to_string());
    }
    if let Some(pane) = pane_id {
        env.insert("ARVINE_PANE".to_string(), pane.to_string());
    }
    env.extend(shim_path(home.join("shims"), std::env::vars_os()));
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> LaunchSpec {
        LaunchSpec {
            program: "sh".into(),
            args: vec!["-c".into(), "true".into()],
            env: BTreeMap::from([("A".to_string(), "1".to_string())]),
            keep_open: true,
        }
    }

    fn three_panes() -> (WorkspaceManager, WorkspaceId, PaneId, WorkspaceId) {
        let mut m = WorkspaceManager::new();
        let (a, p) = m.create_workspace("a", PathBuf::from("."));
        m.split_pane(a, p, SplitAxis::Horizontal).unwrap();
        let q = m.split_pane(a, p, SplitAxis::Horizontal).unwrap();
        let (b, _) = m.create_workspace("b", PathBuf::from("."));
        (m, a, q, b)
    }

    #[test]
    fn shim_path_goes_first_once_and_keeps_the_inherited_key() {
        let shims = PathBuf::from("shims");
        let old = std::env::join_paths(["a", "shims", "b"]).unwrap();
        let key = if cfg!(windows) { "Path" } else { "PATH" };
        let vars = [(OsString::from(key), old)];
        let (name, path) = shim_path(shims.clone(), vars.into_iter()).unwrap();
        assert_eq!(name, key);
        let parts: Vec<_> = std::env::split_paths(&path).collect();
        assert_eq!(parts, ["shims", "a", "b"].map(PathBuf::from));
        let (name, path) = shim_path(shims, std::iter::empty()).unwrap();
        assert_eq!((name.as_str(), path.as_str()), ("PATH", "shims"));
    }

    #[test]
    fn redirect_none_for_never_moved_pane() {
        let (m, a, q, b) = three_panes();
        assert_eq!(m.redirect_moved(b, q), None);
        assert_eq!(m.redirect_moved(a, q), None);
        assert!(!m.moved_from(b, q));
    }

    #[test]
    fn redirect_some_after_move_and_back() {
        let (mut m, a, q, b) = three_panes();
        m.move_pane(a, q, MoveTarget::Workspace(b)).unwrap();
        assert_eq!(m.redirect_moved(a, q), Some(b));
        assert_eq!(m.redirect_moved(b, q), None);
        m.move_pane(b, q, MoveTarget::Workspace(a)).unwrap();
        assert_eq!(m.redirect_moved(a, q), None);
        assert_eq!(m.redirect_moved(b, q), Some(a));
    }

    #[test]
    fn moved_from_cleared_on_close_pane_and_workspace() {
        let (mut m, a, q, b) = three_panes();
        m.move_pane(a, q, MoveTarget::Workspace(b)).unwrap();
        m.close_pane(b, q).unwrap();
        assert!(!m.moved_from(a, q));
        let (mut m, a, q, b) = three_panes();
        m.move_pane(a, q, MoveTarget::Workspace(b)).unwrap();
        m.close_workspace(a).unwrap();
        assert!(!m.moved_from(a, q));
    }

    #[test]
    fn launch_set_get_and_errors() {
        let mut m = WorkspaceManager::new();
        let (ws, p) = m.create_workspace("w", PathBuf::from("."));
        assert_eq!(m.pane_launch(ws, p), None);
        m.set_pane_launch(ws, p, spec()).unwrap();
        assert_eq!(m.pane_launch(ws, p), Some(&spec()));
        assert!(m.set_pane_launch(99, p, spec()).is_err());
        assert!(m.set_pane_launch(ws, 99, spec()).is_err());
        assert_eq!(m.pane_launch(99, p), None);
    }

    #[test]
    fn clear_launch_behaviour() {
        let mut m = WorkspaceManager::new();
        let (ws, p) = m.create_workspace("w", PathBuf::from("."));
        let q = m.split_pane(ws, p, SplitAxis::Horizontal).unwrap();
        assert!(m.clear_pane_launch(ws, p).is_ok());
        m.set_pane_launch(ws, p, spec()).unwrap();
        m.set_pane_launch(ws, q, spec()).unwrap();
        m.clear_pane_launch(ws, p).unwrap();
        assert_eq!(m.pane_launch(ws, p), None);
        assert_eq!(m.pane_launch(ws, q), Some(&spec()));
        assert!(m.clear_pane_launch(99, p).is_err());
        assert!(m.clear_pane_launch(ws, 99).is_err());
    }

    #[test]
    fn split_does_not_inherit_launch() {
        let mut m = WorkspaceManager::new();
        let (ws, p) = m.create_workspace("w", PathBuf::from("."));
        m.set_pane_launch(ws, p, spec()).unwrap();
        let n = m.split_pane(ws, p, SplitAxis::Horizontal).unwrap();
        assert_eq!(m.pane_launch(ws, n), None);
        assert!(m.pane_launch(ws, p).is_some());
    }

    #[test]
    fn pane_json_without_launch_key_loads() {
        let mut m = WorkspaceManager::new();
        let (ws, p) = m.create_workspace("w", PathBuf::from("."));
        m.set_pane_launch(ws, p, spec()).unwrap();
        let pane = m.workspace(ws).unwrap().panes[&p].clone();
        let mut v = serde_json::to_value(&pane).unwrap();
        v.as_object_mut().unwrap().remove("launch");
        let back: PaneState = serde_json::from_value(v).unwrap();
        assert_eq!(back.launch, None);
    }

    fn v(a: SplitNode, b: SplitNode) -> SplitNode {
        SplitNode::Split {
            axis: SplitAxis::Vertical,
            ratio: 0.5,
            first: Box::new(a),
            second: Box::new(b),
        }
    }
    fn h(a: SplitNode, b: SplitNode) -> SplitNode {
        SplitNode::Split {
            axis: SplitAxis::Horizontal,
            ratio: 0.5,
            first: Box::new(a),
            second: Box::new(b),
        }
    }
    fn l(i: PaneId) -> SplitNode {
        SplitNode::Leaf(i)
    }

    #[test]
    fn split_column_single_leaf() {
        let mut n = l(1);
        assert!(n.split_column(1, 2));
        assert_eq!(n, h(l(1), l(2)));
    }

    #[test]
    fn split_column_middle_of_stack_wraps_whole_stack() {
        let stack = v(l(1), v(l(2), l(3)));
        let mut n = stack.clone();
        assert!(n.split_column(2, 4));
        assert_eq!(n, h(stack, l(4)));
    }

    #[test]
    fn split_column_nested_columns() {
        let mut n = h(l(1), l(2));
        assert!(n.split_column(2, 3));
        assert_eq!(n, h(l(1), h(l(2), l(3))));
        assert!(!n.split_column(99, 4));
    }

    #[test]
    fn leaf_split_down_counts_two() {
        assert_eq!(l(1).stack_height_if_split_down(1), 2);
    }

    #[test]
    fn vertical_sums_children() {
        assert_eq!(v(l(1), l(2)).stack_height_if_split_down(2), 3);
        assert_eq!(v(v(l(1), l(2)), l(3)).stack_height_if_split_down(3), 4);
    }

    #[test]
    fn horizontal_takes_max() {
        let t = h(v(v(l(1), l(2)), l(3)), l(4));
        assert_eq!(t.stack_height_if_split_down(4), 3);
        assert_eq!(t.stack_height_if_split_down(1), 4);
    }

    #[test]
    fn move_to_existing_workspace() {
        let mut m = WorkspaceManager::new();
        let (a, p1) = m.create_workspace("a", PathBuf::from("."));
        let p2 = m.split_pane(a, p1, SplitAxis::Horizontal).unwrap();
        let (b, q1) = m.create_workspace("b", PathBuf::from("."));
        assert_eq!(m.locate_pane(p2), Some(a));
        assert_eq!(m.move_pane(a, p2, MoveTarget::Workspace(b)), Ok(b));
        assert_eq!(m.locate_pane(p2), Some(b));
        let (wa, wb) = (m.workspace(a).unwrap(), m.workspace(b).unwrap());
        assert_eq!(wa.layout, SplitNode::Leaf(p1));
        assert_eq!(wa.active_pane, p1);
        assert!(!wa.panes.contains_key(&p2));
        assert_eq!(wb.layout, h_split(SplitNode::Leaf(q1), SplitNode::Leaf(p2)));
        assert_eq!(wb.active_pane, p2);
        assert_eq!(wb.panes[&p2].id, p2);
        assert_eq!(m.active_workspace_id(), Some(b));
    }

    #[test]
    fn detach_to_new_workspace() {
        let mut m = WorkspaceManager::new();
        let (a, p1) = m.create_workspace("a", PathBuf::from("/x"));
        let p2 = m.split_pane(a, p1, SplitAxis::Horizontal).unwrap();
        let n = m
            .move_pane(
                a,
                p2,
                MoveTarget::New {
                    name: Some("side".into()),
                },
            )
            .unwrap();
        let w = m.workspace(n).unwrap();
        assert_eq!(w.name, "side");
        assert_eq!(w.layout, SplitNode::Leaf(p2));
        assert_eq!(w.panes.len(), 1);
        assert_eq!(w.active_pane, p2);
        assert_eq!(w.cwd, PathBuf::from("/x"));
        assert!(m.workspaces().iter().any(|w| w.id == n));
        let p3 = m.split_pane(a, p1, SplitAxis::Horizontal).unwrap();
        let d = m.move_pane(a, p3, MoveTarget::New { name: None }).unwrap();
        assert_eq!(m.workspace(d).unwrap().name, "workspace");
    }

    #[test]
    fn move_refusals() {
        let mut m = WorkspaceManager::new();
        let (a, p1) = m.create_workspace("a", PathBuf::from("."));
        let (b, _) = m.create_workspace("b", PathBuf::from("."));
        let e = m.move_pane(a, p1, MoveTarget::Workspace(b)).unwrap_err();
        assert!(e.contains("only pane"), "{e}");
        let p2 = m.split_pane(a, p1, SplitAxis::Horizontal).unwrap();
        assert!(m
            .move_pane(a, p2, MoveTarget::Workspace(a))
            .unwrap_err()
            .contains("already"));
        assert!(m.move_pane(99, p2, MoveTarget::Workspace(b)).is_err());
        assert!(m.move_pane(a, 99, MoveTarget::Workspace(b)).is_err());
        assert!(m.move_pane(a, p2, MoveTarget::Workspace(99)).is_err());
        assert_eq!(m.workspace(a).unwrap().panes.len(), 2);
        assert_eq!(m.locate_pane(99), None);
    }

    #[test]
    fn move_rekeys_feed() {
        let mut m = WorkspaceManager::new();
        let (a, p1) = m.create_workspace("a", PathBuf::from("."));
        let p2 = m.split_pane(a, p1, SplitAxis::Horizontal).unwrap();
        m.feed_seq.insert((a, p2), 7);
        let (b, _) = m.create_workspace("b", PathBuf::from("."));
        m.move_pane(a, p2, MoveTarget::Workspace(b)).unwrap();
        assert_eq!(m.feed_seq.get(&(b, p2)), Some(&7));
        assert!(!m.feed_seq.contains_key(&(a, p2)));
    }

    #[test]
    fn move_active_pane_from_stack_and_chain() {
        let mut m = WorkspaceManager::new();
        let (a, p1) = m.create_workspace("a", PathBuf::from("."));
        let p2 = m.split_pane(a, p1, SplitAxis::Vertical).unwrap();
        let p3 = m.split_pane(a, p2, SplitAxis::Vertical).unwrap();
        assert_eq!(m.workspace(a).unwrap().active_pane, p3);
        let (b, _) = m.create_workspace("b", PathBuf::from("."));
        m.move_pane(a, p3, MoveTarget::Workspace(b)).unwrap();
        let wa = m.workspace(a).unwrap();
        assert!(wa.panes.contains_key(&wa.active_pane));
        assert!(wa.layout.contains(p1) && wa.layout.contains(p2) && !wa.layout.contains(p3));
        let n = m.move_pane(b, p3, MoveTarget::New { name: None }).unwrap();
        assert_eq!(m.locate_pane(p3), Some(n));
        assert_eq!(m.workspace(b).unwrap().panes.len(), 1);
        let (cols, c1) = m.create_workspace("c", PathBuf::from("."));
        let c2 = m.split_pane(cols, c1, SplitAxis::Horizontal).unwrap();
        m.move_pane(cols, c1, MoveTarget::Workspace(a)).unwrap();
        assert_eq!(m.workspace(cols).unwrap().layout, SplitNode::Leaf(c2));
        assert_eq!(m.workspace(cols).unwrap().active_pane, c2);
    }
}
