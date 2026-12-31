//! The panes with an unread notice, and which of them the user should see next.

use std::time::Instant;

use crate::workspace::{NoticeKind, PaneId, WorkspaceId, WorkspaceManager};

/// When a pane's unread notice came. Any two are equal: the time is not part of what a pane
/// shows, and a pane read back from JSON has none, so it must not make two panes differ.
#[derive(Debug, Clone, Copy, Default)]
pub struct Since(pub Option<Instant>);

impl PartialEq for Since {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Since {}

/// One pane that waits on the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub tab: WorkspaceId,
    pub pane: PaneId,
    pub kind: NoticeKind,
    /// None only for a notice that did not come through `PaneState::notify`.
    pub since: Option<Instant>,
    pub title: Option<String>,
    pub text: String,
}

impl WorkspaceManager {
    /// Panes that need input, then the others, each group longest waiting first.
    pub fn waiting(&self) -> Vec<Waiting> {
        let mut list: Vec<Waiting> = self
            .workspaces()
            .into_iter()
            .flat_map(|ws| ws.panes.values().map(move |pane| (ws.id, pane)))
            .filter_map(|(tab, pane)| {
                let notice = pane.notification.as_ref()?;
                Some(Waiting {
                    tab,
                    pane: pane.id,
                    kind: notice.kind,
                    since: pane.waiting_since.0,
                    title: notice.title.clone(),
                    text: notice.body.clone(),
                })
            })
            .collect();
        list.sort_by_key(|w| (w.kind != NoticeKind::NeedsInput, w.since));
        list
    }

    /// The entry after the active pane when that pane is listed, wrapping round; else the first.
    pub fn next_unread_pane(&self) -> Option<(WorkspaceId, PaneId)> {
        let list = self.waiting();
        let tab = self.active_workspace_id();
        let active = tab.and_then(|id| Some((id, self.workspace(id)?.active_pane)));
        let next = list
            .iter()
            .position(|w| active == Some((w.tab, w.pane)))
            .map_or(0, |i| (i + 1) % list.len());
        list.get(next).map(|w| (w.tab, w.pane))
    }
}
