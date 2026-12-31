//! What a pane says when its program or shell could not be started.
use arvine_mux::workspace::PaneId;
use gpui::{div, prelude::*, Div, FontWeight};

use super::code_peek_diff::visible;
use super::ArvineView;
use crate::theme::Space;

const MAX_CHARS: usize = 1000;
const HEAD_CHARS: usize = 200;

/// The reason as a pane shows it: none once it has a session. The text is untrusted, so
/// credentials are redacted, invisible characters get a mark and the length is limited.
pub fn reason_to_show(failure: Option<&str>, has_session: bool) -> Option<String> {
    let why = failure.filter(|_| !has_session)?;
    // The heading already says it.
    let why = why.strip_prefix("could not start ").unwrap_or(why);
    // Redacted before the cut, so the cut cannot leave part of a secret unrecognised.
    let redacted = arvine_feed::redact_output(why);
    let lines: Vec<String> = redacted.lines().map(visible).collect();
    let text = lines.join("\n");
    let count = text.chars().count();
    if count <= MAX_CHARS {
        return Some(text);
    }
    // The middle goes: the system's reason is at the end, after the whole command line.
    let head: String = text.chars().take(HEAD_CHARS).collect();
    let tail: String = text
        .chars()
        .skip(count - (MAX_CHARS - HEAD_CHARS))
        .collect();
    Some(format!("{head}…{tail}"))
}

impl ArvineView {
    /// The heading and the reason, clipped to the pane.
    pub(super) fn start_notice(&self, pane: PaneId, has_session: bool) -> Option<Div> {
        // Copied, so the lock is free again before anything else happens.
        let failure = self
            .spawn_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&pane)
            .cloned();
        let reason = reason_to_show(failure.as_deref(), has_session)?;
        Some(
            div()
                .flex_1()
                .w_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(Space::xs())
                .child(div().font_weight(FontWeight::BOLD).child("Could not start"))
                .child(div().w_full().child(reason)),
        )
    }
}
