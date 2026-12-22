//! The attention ring around a workspace logo, and the timer that pulses it.

use std::time::Duration;

use arvine_mux::workspace::{NoticeKind, Workspace, WorkspaceId};
use gpui::{div, prelude::*, px, Context, Div, Rgba, Task};

use super::ArvineView;
use crate::theme::{Radius, Theme};

/// About ten redraws a second.
const PULSE_STEP: Duration = Duration::from_millis(100);
const PULSE_STEPS: u8 = 16;

#[derive(Default)]
pub(super) struct Pulse {
    phase: u8,
    /// Alive only while a ring is on screen; dropping it stops the timer.
    task: Option<Task<()>>,
}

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
}

/// Triangle wave between 1.0 and 0.4.
fn pulse_alpha(phase: u8) -> f32 {
    let step = phase % PULSE_STEPS;
    let from_peak = step.min(PULSE_STEPS - step);
    1.0 - 0.6 * f32::from(from_peak) / f32::from(PULSE_STEPS / 2)
}

impl ArvineView {
    pub(super) fn status_of(&self, ws: &Workspace, in_review: &[WorkspaceId]) -> WsStatus {
        ws_status(ws, in_review.contains(&ws.id), self.is_streaming(ws))
    }

    /// Runs the pulse timer only while a ring shows in a window that is on screen.
    pub(super) fn sync_pulse(
        &mut self,
        workspaces: &[Workspace],
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let in_review = self.workspaces_in_review();
        let ringed = |ws| self.status_of(ws, &in_review) != WsStatus::Idle;
        if !visible || !workspaces.iter().any(ringed) {
            self.pulse = Pulse::default();
        } else if self.pulse.task.is_none() {
            self.pulse.task = Some(cx.spawn(async move |view, cx| loop {
                cx.background_executor().timer(PULSE_STEP).await;
                let ticked = view.update(cx, |this, cx| {
                    this.pulse.phase = (this.pulse.phase + 1) % PULSE_STEPS;
                    cx.notify();
                });
                if ticked.is_err() {
                    break;
                }
            }));
        }
    }

    /// `logo` inside its ring; idle keeps the same size with a clear border.
    pub(super) fn ring(&self, status: WsStatus, logo: impl IntoElement) -> Div {
        let color = status.color(self.theme).map(|c| Rgba {
            a: pulse_alpha(self.pulse.phase),
            ..c
        });
        div()
            .flex_shrink_0()
            .p(px(1.))
            .rounded(Radius::sm())
            .border_2()
            .border_color(color.unwrap_or_default())
            .child(logo)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

    use super::*;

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
    fn pulse_stays_visible_and_loops() {
        assert_eq!(pulse_alpha(0), 1.0);
        assert!((pulse_alpha(PULSE_STEPS / 2) - 0.4).abs() < 1e-6);
        assert_eq!(pulse_alpha(PULSE_STEPS), pulse_alpha(0));
        assert!((0..=u8::MAX).all(|p| (0.39..=1.0).contains(&pulse_alpha(p))));
    }
}
