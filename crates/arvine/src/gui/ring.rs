//! Pane and workspace status, drawn as a border on the logo tile.

use arvine_mux::workspace::{NoticeKind, PaneId, PaneState, Workspace, WorkspaceId};
use gpui::{Rgba, Styled};

use super::ArvineView;
use crate::theme::Theme;

/// What a pane's or workspace's ring says, declared most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum WsStatus {
    NeedsInput,
    Review,
    Finished,
    Working,
    Idle,
}

pub(super) fn pane_status(pane: &PaneState, review: bool, working: bool) -> WsStatus {
    let unread = pane.notification.as_ref().map(|n| n.kind);
    if unread == Some(NoticeKind::NeedsInput) {
        WsStatus::NeedsInput
    } else if review {
        WsStatus::Review
    } else if unread == Some(NoticeKind::Finished) {
        WsStatus::Finished
    } else if working {
        WsStatus::Working
    } else {
        WsStatus::Idle
    }
}

/// The most urgent status of the workspace's panes. A review outlives a closed pane, so one
/// naming a pane the workspace no longer has still counts.
fn ws_status(
    ws: &Workspace,
    in_review: &[(WorkspaceId, PaneId)],
    status: impl Fn(&PaneState) -> WsStatus,
) -> WsStatus {
    let orphan = in_review
        .iter()
        .any(|(w, p)| *w == ws.id && !ws.panes.contains_key(p));
    let panes = ws.panes.values().map(status);
    let all = panes.chain(orphan.then_some(WsStatus::Review));
    all.min().unwrap_or(WsStatus::Idle)
}

impl WsStatus {
    pub(super) fn label(self) -> Option<&'static str> {
        match self {
            Self::NeedsInput => Some("needs input"),
            Self::Review => Some("review pending"),
            Self::Finished => Some("finished"),
            Self::Working => Some("working"),
            Self::Idle => None,
        }
    }

    fn color(self, t: Theme) -> Option<Rgba> {
        match self {
            Self::NeedsInput => Some(t.ring_needs_input()),
            Self::Review => Some(t.ring_review()),
            Self::Finished => Some(t.ring_finished()),
            Self::Working => Some(t.ring_working()),
            Self::Idle => None,
        }
    }

    /// `tile` with this status colour as a 2px inner edge; idle leaves it alone.
    fn outline<E: Styled>(self, t: Theme, tile: E) -> E {
        match self.color(t) {
            Some(color) => tile.border_2().border_color(color),
            None => tile,
        }
    }
}

impl ArvineView {
    pub(super) fn pane_status_of(
        &self,
        pane: &PaneState,
        in_review: &[(WorkspaceId, PaneId)],
    ) -> WsStatus {
        let review = in_review.iter().any(|&(_, p)| p == pane.id);
        pane_status(pane, review, self.is_streaming(pane.id))
    }

    pub(super) fn status_of(
        &self,
        ws: &Workspace,
        in_review: &[(WorkspaceId, PaneId)],
    ) -> WsStatus {
        ws_status(ws, in_review, |pane| self.pane_status_of(pane, in_review))
    }

    /// `tile` with its status colour as a 2px inner edge; idle leaves it alone.
    pub(super) fn ring<E: Styled>(&self, status: WsStatus, tile: E) -> E {
        status.outline(self.theme, tile)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

    use super::*;
    use crate::theme::{Appearance, UiPrefs};

    #[test]
    fn most_urgent_status_wins() {
        use NoticeKind::{Finished, NeedsInput};
        let mut m = WorkspaceManager::new();
        let (id, a) = m.create_workspace("w", PathBuf::from("."));
        let b = m.split_pane(id, a, SplitAxis::Horizontal).expect("split");
        let status = |m: &WorkspaceManager, review, working| {
            let ws = m.workspace(id).expect("ws");
            ws_status(ws, &[], |p| pane_status(p, review, working))
        };
        assert_eq!(status(&m, false, false), WsStatus::Idle);
        assert_eq!(status(&m, false, true), WsStatus::Working);
        m.notify_pane_as(id, a, None, "done".into(), Some(Finished))
            .expect("notify");
        assert_eq!(status(&m, false, true), WsStatus::Finished);
        assert_eq!(status(&m, true, true), WsStatus::Review);
        m.notify_pane_as(id, b, None, "?".into(), Some(NeedsInput))
            .expect("notify");
        assert_eq!(status(&m, true, true), WsStatus::NeedsInput);
    }

    #[test]
    fn selfcheck_a_pane_shows_only_its_own_state() {
        use NoticeKind::{Finished, NeedsInput};
        // Every (notice, review, working) a pane can be in, with what it must show.
        let mut cases = Vec::new();
        for notice in [None, Some(Finished), Some(NeedsInput)] {
            for review in [false, true] {
                for working in [false, true] {
                    let want = match (notice, review, working) {
                        (Some(NeedsInput), ..) => WsStatus::NeedsInput,
                        (_, true, _) => WsStatus::Review,
                        (Some(Finished), ..) => WsStatus::Finished,
                        (_, _, true) => WsStatus::Working,
                        _ => WsStatus::Idle,
                    };
                    cases.push((notice, review, working, want));
                }
            }
        }
        for &first in &cases {
            for &second in &cases {
                let mut m = WorkspaceManager::new();
                let (id, a) = m.create_workspace("w", PathBuf::from("."));
                let b = m.split_pane(id, a, SplitAxis::Horizontal).expect("split");
                for (pane, (notice, ..)) in [(a, first), (b, second)] {
                    if let Some(kind) = notice {
                        m.notify_pane_as(id, pane, None, "n".into(), Some(kind))
                            .expect("notify");
                    }
                }
                let ws = m.workspace(id).expect("ws");
                let in_review: Vec<_> = [(a, first), (b, second)]
                    .into_iter()
                    .filter_map(|(pane, case)| case.1.then_some((id, pane)))
                    .collect();
                let status = |p: &PaneState| {
                    let case = if p.id == a { first } else { second };
                    pane_status(p, case.1, case.2)
                };
                let context = format!("{first:?} {second:?}");
                assert_eq!(status(&ws.panes[&a]), first.3, "{context}");
                assert_eq!(status(&ws.panes[&b]), second.3, "{context}");
                let want = first.3.min(second.3);
                assert_eq!(ws_status(ws, &in_review, status), want, "{context}");
            }
        }
    }

    #[test]
    fn selfcheck_a_review_of_a_closed_pane_stays_on_its_workspace() {
        use NoticeKind::{Finished, NeedsInput};
        let mut m = WorkspaceManager::new();
        let (id, a) = m.create_workspace("w", PathBuf::from("."));
        let b = m.split_pane(id, a, SplitAxis::Horizontal).expect("split");
        let (other, c) = m.create_workspace("o", PathBuf::from("."));
        m.close_pane(id, b).expect("close");
        let in_review = [(id, b)];
        let status = |m: &WorkspaceManager, ws, working| {
            let ws = m.workspace(ws).expect("ws");
            ws_status(ws, &in_review, |p| pane_status(p, false, working))
        };
        for working in [false, true] {
            assert_eq!(status(&m, id, working), WsStatus::Review);
        }
        assert_eq!(status(&m, other, false), WsStatus::Idle);
        assert_eq!(status(&m, other, true), WsStatus::Working);
        m.notify_pane_as(id, a, None, "done".into(), Some(Finished))
            .expect("notify");
        m.notify_pane_as(other, c, None, "done".into(), Some(Finished))
            .expect("notify");
        assert_eq!(status(&m, id, true), WsStatus::Review);
        assert_eq!(status(&m, other, true), WsStatus::Finished);
        m.notify_pane_as(id, a, None, "?".into(), Some(NeedsInput))
            .expect("notify");
        assert_eq!(status(&m, id, true), WsStatus::NeedsInput);
    }

    #[test]
    fn outline_borders_every_status_but_idle() {
        use WsStatus::{Finished, Idle, NeedsInput, Review, Working};
        let border = |mut tile: gpui::Div| {
            let style = tile.style();
            (style.border_widths.clone(), style.border_color)
        };
        let own = || gpui::div().border_1().border_color(gpui::red());
        for appearance in [Appearance::Dark, Appearance::Light] {
            let t = Theme::from_prefs(UiPrefs {
                appearance,
                ..UiPrefs::default()
            });
            for status in [NeedsInput, Review, Finished, Working] {
                let (widths, color) = border(status.outline(t, gpui::div()));
                let px2 = Some(gpui::px(2.).into());
                let edges = [widths.top, widths.right, widths.bottom, widths.left];
                assert_eq!(edges, [px2; 4], "{status:?}");
                assert_eq!(color, status.color(t).map(Into::into), "{status:?}");
            }
            assert_eq!(border(Idle.outline(t, gpui::div())), border(gpui::div()));
            assert_eq!(border(Idle.outline(t, own())), border(own()));
        }
    }

    #[test]
    fn only_idle_has_no_colour_and_colours_are_solid() {
        use WsStatus::{Finished, Idle, NeedsInput, Review, Working};
        for appearance in [Appearance::Dark, Appearance::Light] {
            let t = Theme::from_prefs(UiPrefs {
                appearance,
                ..UiPrefs::default()
            });
            assert_eq!(Idle.color(t), None);
            for status in [NeedsInput, Review, Finished, Working] {
                let color = status.color(t).expect("colour");
                assert_eq!(color.a, 1.0, "{status:?}");
            }
        }
    }
}
