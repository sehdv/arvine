//! The words of the open question and of a comparison.

use crate::edit_review::{Act, Ask, EditReview, Target};
use crate::gui::code_peek_diff::visible;

/// A question as asked above the diff, and the label of the button that says yes.
pub(super) struct Question {
    pub(super) title: &'static str,
    pub(super) text: String,
    pub(super) confirm: String,
}

pub(super) fn question(ask: &Ask, state: &EditReview) -> Question {
    match ask {
        Ask::Conflict(target) => {
            let (name, verb) = (visible(&target.name), target.act.label());
            // Reject is also refused for an outside change while the file matches the record.
            let (title, differs) = match target.act {
                Act::Accept => ("This file has changed.", "is no longer what was shown"),
                Act::Reject => (
                    "This file has other changes.",
                    "was also changed outside the agent's recorded edits",
                ),
                _ => (
                    "This file has changed.",
                    "no longer matches what this entry recorded",
                ),
            };
            let then = match target.act {
                Act::Accept => "would accept the current content, seen or not.",
                Act::Revert => "would leave the current content and make it pending.",
                Act::Reject => {
                    "would undo those changes too; a copy of the current content is kept."
                }
                Act::Reapply => "would replace the current content; a copy of it is kept.",
            };
            Question {
                title,
                text: format!("{name} {differs}. Nothing has been written. {verb} {then}"),
                confirm: format!("{verb} anyway"),
            }
        }
        Ask::Clear { pending } => {
            let log = if state.keep_history {
                "The log moves to History."
            } else {
                "History is off, so the log and its undo data are deleted."
            };
            Question {
                title: "Clear this session?",
                text: format!(
                    "{pending} pending file(s) stay on disk as they are and leave the list. {log}"
                ),
                confirm: "Clear session".into(),
            }
        }
        Ask::DeleteArchives => Question {
            title: "Delete all history?",
            text: format!(
                "{} archive(s) will be deleted. This cannot be undone.",
                state.archives.len()
            ),
            confirm: "Delete all".into(),
        },
    }
}

/// Says what the two sides of a comparison are.
pub(super) fn comparison(target: &Target, left: &str) -> String {
    let name = visible(&target.name);
    format!("{name}: left is {left}, right is what is on disk now.")
}
