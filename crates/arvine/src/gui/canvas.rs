//! Canvas chrome: image paste, agent breakdown, workspace status rings, column pagination.

use std::time::Duration;

use arvine_mux::workspace::{AgentKind, Workspace, WorkspaceId};
use gpui::{div, point, prelude::*, px, AnyElement, Context, Image, MouseButton, ScrollHandle};

use super::ArvineView;
use crate::paste_image::{quote_path, save_png};
use crate::theme::Radius;

/// A pane counts as streaming for this long after its last output.
pub(super) const STREAMING: Duration = Duration::from_millis(1500);

/// "3 claude · 1 codex"; None when no live pane runs an agent.
pub(super) fn agent_breakdown(ws: &Workspace) -> Option<String> {
    let live = ws.panes.values().filter(|p| p.alive);
    breakdown(&live.filter_map(|p| p.agent).collect::<Vec<_>>())
}

fn breakdown(agents: &[AgentKind]) -> Option<String> {
    let parts: Vec<String> = [
        (AgentKind::Claude, "claude"),
        (AgentKind::Codex, "codex"),
        (AgentKind::Agy, "agy"),
    ]
    .into_iter()
    .filter_map(|(kind, name)| {
        let n = agents.iter().filter(|&&a| a == kind).count();
        (n > 0).then(|| format!("{n} {name}"))
    })
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// What a workspace's ring says, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WsStatus {
    Unread,
    Review,
    Streaming,
    Idle,
}

pub(super) fn ws_status(unread: bool, review: bool, streaming: bool) -> WsStatus {
    match (unread, review, streaming) {
        (true, _, _) => WsStatus::Unread,
        (_, true, _) => WsStatus::Review,
        (_, _, true) => WsStatus::Streaming,
        _ => WsStatus::Idle,
    }
}

/// `(pages, current page)` for a viewport `view` px wide scrolled `scrolled` of `max` px;
/// None when everything fits.
fn pages(view: f32, max: f32, scrolled: f32) -> Option<(usize, usize)> {
    if view <= 0.0 || max < 1.0 {
        return None;
    }
    // Sub-pixel layout noise must not add a page.
    let count = ((view + max - 1.0) / view).ceil() as usize;
    let current = if scrolled >= max - 1.0 {
        count - 1
    } else {
        ((scrolled / view).round().max(0.0) as usize).min(count - 1)
    };
    Some((count, current))
}

impl ArvineView {
    pub(super) fn workspaces_in_review(&self) -> Vec<WorkspaceId> {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        mgr.reviews().map(|r| r.ws_id).collect()
    }

    pub(super) fn is_streaming(&self, ws: &Workspace) -> bool {
        ws.panes.keys().any(|pid| {
            let at = self.last_activity.get(pid);
            at.is_some_and(|at| at.elapsed() < STREAMING)
        })
    }

    /// Dots over the bottom of the canvas when pane columns overflow it.
    pub(super) fn render_pagination(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let view = f32::from(self.canvas_scroll.bounds().size.width);
        let max = f32::from(self.canvas_scroll.max_offset().x);
        let scrolled = -f32::from(self.canvas_scroll.offset().x);
        let (count, current) = pages(view, max, scrolled)?;
        let dot = |i: usize| {
            let scroll: ScrollHandle = self.canvas_scroll.clone();
            div()
                .id(("canvas-page", i))
                .w(px(if i == current { 18. } else { 8. }))
                .h(px(8.))
                .rounded(Radius::pill())
                .bg(if i == current {
                    t.text_primary()
                } else {
                    t.text_muted()
                })
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        let x = (i as f32 * view).min(max);
                        scroll.set_offset(point(px(-x), scroll.offset().y));
                        cx.notify();
                    }),
                )
        };
        Some(
            div()
                .absolute()
                .bottom(px(4.))
                .left(px(0.))
                .w_full()
                .flex()
                .justify_center()
                .gap(px(6.))
                .children((0..count).map(dot))
                .into_any_element(),
        )
    }

    /// Saves a clipboard image off the UI thread, then types its path into the active pane.
    pub(super) fn paste_image(&mut self, image: Image, cx: &mut Context<Self>) {
        let save = cx
            .background_executor()
            .spawn(async move { save_png(&image, &std::env::temp_dir()) });
        cx.spawn(async move |view, cx| {
            let saved = save.await;
            // Fails only when the window is already gone.
            let _ = view.update(cx, |this, cx| {
                match saved {
                    Ok(path) => {
                        let text = quote_path(&path);
                        this.write_active_pty_each(|s| {
                            crate::paste::paste_bytes(&text, s.bracketed_paste())
                        });
                    }
                    Err(err) => {
                        let mut mgr = this.manager.lock().unwrap_or_else(|e| e.into_inner());
                        let active = mgr.active_workspace_id();
                        let target =
                            active.and_then(|ws| Some((ws, mgr.workspace(ws)?.active_pane)));
                        if let Some((ws, pane)) = target {
                            let title = Some("image paste failed".into());
                            let _ = mgr.notify_pane(ws, pane, title, err.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakdown_counts_each_agent_in_fixed_order() {
        use AgentKind::{Agy, Claude, Codex};
        assert_eq!(breakdown(&[]), None);
        assert_eq!(
            breakdown(&[Codex, Claude, Claude, Claude]).as_deref(),
            Some("3 claude · 1 codex")
        );
        assert_eq!(breakdown(&[Agy]).as_deref(), Some("1 agy"));
    }

    #[test]
    fn status_picks_the_most_urgent() {
        assert_eq!(ws_status(true, true, true), WsStatus::Unread);
        assert_eq!(ws_status(false, true, true), WsStatus::Review);
        assert_eq!(ws_status(false, false, true), WsStatus::Streaming);
        assert_eq!(ws_status(false, false, false), WsStatus::Idle);
    }

    #[test]
    fn pagination_appears_only_on_overflow_and_tracks_scroll() {
        assert_eq!(pages(800.0, 0.0, 0.0), None);
        assert_eq!(pages(0.0, 500.0, 0.0), None);
        assert_eq!(pages(800.0, 400.0, 0.0), Some((2, 0)));
        assert_eq!(pages(800.0, 400.0, 400.0), Some((2, 1)));
        assert_eq!(pages(800.0, 800.4, 0.0), Some((2, 0)));
        assert_eq!(pages(800.0, 1700.0, 800.0), Some((4, 1)));
        assert_eq!(pages(800.0, 1700.0, 1700.0), Some((4, 3)));
    }
}
