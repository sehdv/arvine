//! Workspace status, drawn as a border on the logo tile.

use arvine_mux::workspace::{NoticeKind, Workspace, WorkspaceId};
use gpui::{Rgba, Styled};

use super::ArvineView;
use crate::theme::Theme;

/// What a workspace's ring says, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WsStatus {
    NeedsInput,
    Review,
    Finished,
    Working,
    Idle,
}

pub(super) fn ws_status(ws: &Workspace, review: bool, working: bool) -> WsStatus {
    let unread = |kind| {
        let mut notices = ws.panes.values().filter_map(|p| p.notification.as_ref());
        notices.any(|n| n.kind == kind)
    };
    if unread(NoticeKind::NeedsInput) {
        WsStatus::NeedsInput
    } else if review {
        WsStatus::Review
    } else if unread(NoticeKind::Finished) {
        WsStatus::Finished
    } else if working {
        WsStatus::Working
    } else {
        WsStatus::Idle
    }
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
    pub(super) fn status_of(&self, ws: &Workspace, in_review: &[WorkspaceId]) -> WsStatus {
        ws_status(ws, in_review.contains(&ws.id), self.is_streaming(ws))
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
            ws_status(m.workspace(id).expect("ws"), review, working)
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
