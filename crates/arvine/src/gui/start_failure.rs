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

fn notice_heading() -> Div {
    div().flex_shrink_0().font_weight(FontWeight::BOLD)
}

/// As high as its text, less when the pane is small. The text is aligned to the end, so the
/// cut takes the start of the command line and leaves the system's reason.
fn reason_box() -> Div {
    div()
        .w_full()
        .min_h_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .justify_end()
}

/// Keeps its full height inside the box, which does the cutting.
fn reason_text() -> Div {
    div().w_full().flex_shrink_0()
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
                .child(notice_heading().child("Could not start"))
                .child(reason_box().child(reason_text().child(reason))),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{px, FlexDirection, JustifyContent, Length, Overflow, Styled};

    use super::*;

    #[test]
    fn only_the_reason_box_gives_up_height() {
        for (name, mut part) in [("heading", notice_heading()), ("text", reason_text())] {
            assert_eq!(part.style().flex_shrink, Some(0.0), "{name}");
        }
        let mut boxed = reason_box();
        let style = boxed.style();
        // None is the default of 1: it shrinks.
        assert!(style.flex_shrink.is_none_or(|s| s > 0.0));
        assert_eq!(style.min_size.height, Some(Length::from(px(0.))));
    }

    #[test]
    fn no_part_has_a_height_of_its_own() {
        // A fixed or largest height would cut the reason or leave a hole above it.
        let parts = [
            ("heading", notice_heading()),
            ("box", reason_box()),
            ("text", reason_text()),
        ];
        for (name, mut part) in parts {
            let style = part.style();
            assert_eq!(style.size.height, None, "{name}");
            assert_eq!(style.max_size.height, None, "{name}");
            // Only the box cuts: a part that cuts itself would lose its end.
            let cuts = style.overflow.y == Some(Overflow::Hidden);
            assert_eq!(cuts, name == "box", "{name}");
        }
    }

    #[test]
    fn a_short_reason_stays_under_the_heading() {
        let mut boxed = reason_box();
        assert!(boxed.style().flex_grow.is_none_or(|g| g == 0.0));
        assert_eq!(boxed.style().flex_basis, None);
        assert_eq!(boxed.style().size.height, None);
    }

    #[test]
    fn a_cut_reason_loses_its_start_not_its_end() {
        let mut boxed = reason_box();
        let style = boxed.style();
        assert_eq!(style.overflow.y, Some(Overflow::Hidden));
        assert_eq!(style.display, Some(gpui::Display::Flex));
        assert_eq!(style.flex_direction, Some(FlexDirection::Column));
        assert_eq!(style.justify_content, Some(JustifyContent::End));
    }
}
