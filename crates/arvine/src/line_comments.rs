//! Comments on the lines of one file's diff: the input, following the line after
//! a reload, and the message for the agent. Kept in memory only.

use arvine_mux::flatten_line;
use arvine_mux::text_diff::TextDiff;

use crate::comment_store::quote_matches;

pub use crate::terminal_input::{type_key, Typed, MAX_CHARS};
pub use arvine_mux::text_diff::Side;

const ROW_CHARS: usize = 100;
const QUOTE_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub side: Side,
    /// 1-based, on its side.
    pub line: usize,
    /// Text of the commented line.
    pub quoted: String,
    pub text: String,
    /// The line is no longer there ("line changed").
    pub lost: bool,
}

/// The comments of one file.
#[derive(Debug, Default)]
pub struct LineComments {
    list: Vec<Comment>,
    /// The comment being typed, and its place in `list` if it was saved before.
    draft: Option<(Option<usize>, Comment)>,
}

impl LineComments {
    /// Saved comments, in the order they were added.
    pub fn list(&self) -> &[Comment] {
        &self.list
    }

    pub fn count(&self) -> usize {
        self.list.len()
    }

    pub fn draft(&self) -> Option<(Option<usize>, &Comment)> {
        self.draft.as_ref().map(|(at, comment)| (*at, comment))
    }

    /// Opens the input of a line, with its comment if it has one. An input open
    /// elsewhere is saved first.
    pub fn start(&mut self, side: Side, line: usize, quoted: &str) {
        let here = |c: &Comment| !c.lost && c.side == side && c.line == line;
        if self.draft.as_ref().is_some_and(|(_, c)| here(c)) {
            return;
        }
        self.save();
        match self.list.iter().position(here) {
            Some(index) => self.edit(index),
            None => {
                let comment = Comment {
                    side,
                    line,
                    quoted: quoted.to_string(),
                    text: String::new(),
                    lost: false,
                };
                self.draft = Some((None, comment));
            }
        }
    }

    /// Opens a saved comment. An input open elsewhere is saved first.
    pub fn edit(&mut self, mut index: usize) {
        if self
            .draft
            .as_ref()
            .is_some_and(|(at, _)| *at == Some(index))
        {
            return;
        }
        if self.save().is_some_and(|removed| removed < index) {
            index -= 1;
        }
        self.draft = self.list.get(index).map(|c| (Some(index), c.clone()));
    }

    /// Adds a finished comment, unless it is empty or the same as one of the first `among`.
    pub fn add(&mut self, mut comment: Comment, among: usize) {
        comment.text = clean(&comment.text).trim().to_string();
        let same = |c: &Comment| {
            c.side == comment.side
                && c.line == comment.line
                && c.text == comment.text
                && (quote_matches(&c.quoted, &comment.quoted)
                    || quote_matches(&comment.quoted, &c.quoted))
        };
        if comment.text.is_empty() || self.list.iter().take(among).any(same) {
            return;
        }
        // The same one still being typed becomes an edit of this one.
        if let Some((at @ None, typed)) = self.draft.as_mut() {
            let typed = Comment {
                text: clean(&typed.text).trim().to_string(),
                ..typed.clone()
            };
            if same(&typed) {
                *at = Some(self.list.len());
            }
        }
        self.list.push(comment);
    }

    /// True while the input owns the keyboard; feeds it one key.
    pub fn key(&mut self, key: &str, key_char: Option<&str>, ctrl: bool, alt: bool) -> bool {
        let Some((_, comment)) = self.draft.as_mut() else {
            return false;
        };
        match type_key(&mut comment.text, key, key_char, ctrl, alt) {
            Typed::Edited => {}
            Typed::Cancel => self.draft = None,
            Typed::Save => {
                self.save();
            }
        }
        true
    }

    /// Closes the input and keeps its text. An emptied comment is removed, and
    /// its index returned.
    pub fn save(&mut self) -> Option<usize> {
        let (at, mut comment) = self.draft.take()?;
        comment.text = clean(&comment.text).trim().to_string();
        match at {
            Some(index) if comment.text.is_empty() => {
                self.list.remove(index);
                return Some(index);
            }
            Some(index) => {
                if let Some(saved) = self.list.get_mut(index) {
                    *saved = comment;
                }
            }
            None if !comment.text.is_empty() => self.list.push(comment),
            None => {}
        }
        None
    }

    /// Finds every commented line again in a reloaded diff: the nearest line of
    /// its side with the same text, the one above on a tie.
    pub fn follow(&mut self, diff: &TextDiff) {
        let (mut old, mut new) = (Vec::new(), Vec::new());
        for (before, after, changed) in (0..).map_while(|i| diff.pair(i)) {
            // Only a removed line of the old side is on screen.
            if changed {
                old.extend(before);
            }
            new.extend(after);
        }
        let draft = self.draft.as_mut().map(|(_, comment)| comment);
        for comment in self.list.iter_mut().chain(draft) {
            let lines = match comment.side {
                Side::Old => &old,
                Side::New => &new,
            };
            let found = lines
                .iter()
                .filter(|l| quote_matches(&l.text, &comment.quoted))
                .min_by_key(|l| (l.number.abs_diff(comment.line), l.number));
            comment.lost = found.is_none();
            if let Some(line) = found {
                comment.line = line.number;
            }
        }
    }

    /// For a diff without lines (binary, too large, unreadable): every line of the new side has
    /// changed and keeps its number. The original's lines stay.
    pub fn lose_new_lines(&mut self) {
        let draft = self.draft.as_mut().map(|(_, comment)| comment);
        for comment in self.list.iter_mut().chain(draft) {
            comment.lost |= comment.side == Side::New;
        }
    }

    /// Removes and returns all comments by line, with the open input saved.
    pub fn take(&mut self) -> Vec<Comment> {
        self.save();
        let mut list = std::mem::take(&mut self.list);
        list.sort_by_key(|c| (c.line, c.side == Side::New));
        list
    }
}

/// A comment as display rows, at least one (for the empty input).
// shortcut: cuts between characters, so a combined emoji can be split; cut on
// graphemes if that shows up.
pub fn rows(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().take(MAX_CHARS).collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    chars
        .chunks(ROW_CHARS)
        .map(|c| c.iter().collect())
        .collect()
}

/// What the agent is told after a decision; `None` without comments.
pub fn message(path: &str, accepted: bool, comments: &[Comment]) -> Option<String> {
    if comments.is_empty() {
        return None;
    }
    let decision = if accepted {
        "accepted"
    } else {
        "rejected and restored to its original"
    };
    let mut message = format!("arvine: {} was {decision}. Comments:", clean(path));
    for comment in comments {
        message.push('\n');
        message.push_str(&message_line(comment));
    }
    Some(message)
}

/// One comment as a line of a message: "- line N `quoted`: text".
pub fn message_line(comment: &Comment) -> String {
    let removed = match comment.side {
        Side::Old => "removed ",
        Side::New => "",
    };
    let mut line = format!("- {removed}line {}", comment.line);
    let quoted = clean(&comment.quoted);
    let quoted: String = quoted.trim().chars().take(QUOTE_CHARS).collect();
    if !quoted.is_empty() {
        line.push_str(&format!(" `{quoted}`"));
    }
    if comment.lost {
        line.push_str(" (changed since)");
    }
    line.push_str(&format!(": {}", clean(&comment.text).trim()));
    line
}

/// No control character, line break or bidi mark. Without its escape a paste
/// marker is plain text.
fn clean(text: &str) -> String {
    flatten_line(text)
        .chars()
        .filter(|&c| !is_bidi(c))
        .collect()
}

pub(crate) fn is_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}
