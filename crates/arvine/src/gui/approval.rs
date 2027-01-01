//! Modal confirmation for agent launches: pure key and text helpers, plus the overlay wiring.
use std::time::{Duration, Instant};

use arvine_mux::approval::{ApprovalRequest, Decision};
use gpui::{div, prelude::*, px, Context, KeyDownEvent, Window};

use super::sheen::sheen;
use super::ArvineView;
use crate::theme::{Radius, Space};

/// Keys are ignored this long after a request appears, so a keystroke typed into a terminal
/// a moment earlier (Enter, A, S, D) cannot answer a prompt the user has not seen.
const INPUT_GRACE: Duration = Duration::from_millis(500);

/// Map a key press to a decision. Modified keys map to nothing (they are swallowed).
pub fn decision_for_key(key: &str, ctrl: bool, alt: bool, platform: bool) -> Option<Decision> {
    if ctrl || alt || platform {
        return None;
    }
    match key.to_ascii_lowercase().as_str() {
        "enter" | "a" => Some(Decision::AllowOnce),
        "s" => Some(Decision::AllowSession),
        "escape" | "d" => Some(Decision::Deny),
        _ => None,
    }
}

pub fn accepts_input(shown_for: Duration) -> bool {
    shown_for >= INPUT_GRACE
}

/// Body lines of the overlay: command, origin, actions, and the queue length when longer than one.
pub fn overlay_lines(req: &ApprovalRequest, pending: usize) -> Vec<String> {
    let mut lines = vec![
        req.command.clone(),
        format!("from tab {} pane {}", req.workspace, req.pane),
        "Enter / A: allow once    S: allow for this session    Esc / D: deny".to_string(),
    ];
    if pending > 1 {
        lines.push(format!("{} more waiting", pending - 1));
    }
    lines
}

impl ArvineView {
    /// True when the oldest pending request changed since the last call (needs a repaint).
    pub(super) fn approval_changed(&mut self) -> bool {
        let head = self.approvals.pending().first().map(|r| r.id);
        let seen = self.approval_seen.map(|(id, _)| id);
        if head == seen {
            return false;
        }
        self.approval_seen = head.map(|id| (id, Instant::now()));
        true
    }

    /// While a request is pending every key is consumed; true when one was pending.
    pub(super) fn approval_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(req) = self.approvals.pending().into_iter().next() else {
            return false;
        };
        let ks = &ev.keystroke;
        let ready = self
            .approval_seen
            .is_some_and(|(id, at)| id == req.id && accepts_input(at.elapsed()));
        if let Some(d) = decision_for_key(
            &ks.key,
            ks.modifiers.control,
            ks.modifiers.alt,
            ks.modifiers.platform,
        )
        .filter(|_| ready)
        {
            self.approvals.answer(req.id, d);
            self.approval_changed();
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
        true
    }

    pub(super) fn render_approval_overlay(&self) -> Option<gpui::AnyElement> {
        let pending = self.approvals.pending();
        let req = pending.first()?;
        let t = self.theme;
        let lines = overlay_lines(req, pending.len());
        let mut body = div().flex().flex_col().gap(Space::sm());
        for (i, line) in lines.into_iter().enumerate() {
            let mut row = div().text_sm().text_color(t.text_primary()).child(line);
            if i == 0 {
                row = row.font_family("Consolas").bg(t.bg_card()).p(Space::sm());
            }
            body = body.child(row);
        }
        Some(
            div()
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .size_full()
                .bg(self.theme.scrim(0xaa))
                .flex()
                .justify_center()
                .items_center()
                .child(
                    div()
                        .w(px(620.))
                        .bg(t.bg_floating())
                        .shadow_lg()
                        .border_1()
                        .border_color(t.border_focus())
                        .rounded(Radius::lg())
                        .p(Space::md())
                        .flex()
                        .flex_col()
                        .gap(Space::sm())
                        .child(sheen(Radius::lg() - px(1.), t.light))
                        .child(
                            div()
                                .text_color(t.text_primary())
                                .child("An agent wants to launch a program"),
                        )
                        .child(body),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(n: u64) -> ApprovalRequest {
        ApprovalRequest {
            id: n,
            workspace: Default::default(),
            pane: Default::default(),
            entry: "claude".into(),
            command: "claude --model haiku".into(),
        }
    }

    #[test]
    fn keys_map_to_decisions() {
        let k = |s| decision_for_key(s, false, false, false);
        assert_eq!(k("enter"), Some(Decision::AllowOnce));
        assert_eq!(k("A"), Some(Decision::AllowOnce));
        assert_eq!(k("s"), Some(Decision::AllowSession));
        assert_eq!(k("escape"), Some(Decision::Deny));
        assert_eq!(k("D"), Some(Decision::Deny));
        assert_eq!(k("x"), None);
        assert_eq!(k("space"), None);
    }

    #[test]
    fn modified_keys_never_answer() {
        assert_eq!(decision_for_key("enter", true, false, false), None);
        assert_eq!(decision_for_key("a", false, true, false), None);
        assert_eq!(decision_for_key("s", false, false, true), None);
    }

    #[test]
    fn grace_period_blocks_early_keys() {
        assert!(!accepts_input(Duration::from_millis(10)));
        assert!(accepts_input(INPUT_GRACE));
    }

    #[test]
    fn lines_show_command_origin_and_queue() {
        let one = overlay_lines(&req(1), 1);
        assert_eq!(one[0], "claude --model haiku");
        assert!(one[2].contains("Enter") && one[2].contains("Esc"));
        assert_eq!(one.len(), 3);
        let three = overlay_lines(&req(1), 3);
        assert_eq!(three.last().map(String::as_str), Some("2 more waiting"));
    }

    #[test]
    fn origin_names_the_tab_and_nothing_else_changes() {
        let keys = "Enter / A: allow once    S: allow for this session    Esc / D: deny";
        for (workspace, pane) in [(0, 0), (3, 7), (7, 3), (u64::MAX, 1)] {
            let r = ApprovalRequest {
                workspace,
                pane,
                command: "echo workspace".into(),
                ..req(1)
            };
            let origin = format!("from tab {workspace} pane {pane}");
            let base = ["echo workspace", origin.as_str(), keys];
            assert_eq!(overlay_lines(&r, 1), base);
            assert_eq!(overlay_lines(&r, 2)[3], "1 more waiting");
            let mut queued = base.to_vec();
            queued.push("2 more waiting");
            assert_eq!(overlay_lines(&r, 3), queued);
        }
    }
}
