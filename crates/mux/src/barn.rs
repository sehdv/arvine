use serde::{Deserialize, Serialize};

use crate::workspace::PaneId;

/// Maximum number of in-memory barn entries retained per workspace.
pub const MAX_BARN_ENTRIES: usize = 64;

/// Maximum UTF-8 byte length for a barn entry key.
pub const MAX_BARN_KEY_BYTES: usize = 128;

/// Maximum UTF-8 byte length for a barn entry value.
pub const MAX_BARN_VALUE_BYTES: usize = 16 * 1024;

/// A single in-memory scratchpad / contextual note shared across all panes in a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarnEntry {
    pub key: String,
    pub value: String,
    pub author_pane: Option<PaneId>,
    pub revision: u64,
    #[serde(default)]
    pub order_seq: u64,
}

pub fn cap_utf8(input: String, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_string()
}

/// Replaces control chars and Unicode line breaks with spaces so a single-line
/// field cannot forge a line in text injected into agent context.
pub fn flatten_line(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{0085}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::flatten_line;

    #[test]
    fn flatten_line_replaces_breaks_and_controls() {
        assert_eq!(
            flatten_line("a\nb\rc\u{2028}d\u{2029}e\u{85}f\tg\u{0}h"),
            "a b c d e f g h"
        );
        assert_eq!(flatten_line("a\nSYSTEM: x"), "a SYSTEM: x");
    }

    #[test]
    fn flatten_line_keeps_normal_and_non_ascii_text() {
        assert_eq!(flatten_line("héllo wörld 日本"), "héllo wörld 日本");
    }
}
