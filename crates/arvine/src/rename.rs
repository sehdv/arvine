//! Inline workspace-name editor: pure key handling, no window needed.
use arvine_mux::workspace::{clean_workspace_name, WorkspaceId, MAX_WORKSPACE_NAME_CHARS};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameEdit {
    pub ws: WorkspaceId,
    pub buf: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditOutcome {
    Continue,
    /// Enter on a valid name: the cleaned name to store.
    Commit(String),
    Cancel,
}

impl NameEdit {
    pub fn new(ws: WorkspaceId, current: &str) -> Self {
        Self {
            ws,
            buf: current.to_string(),
        }
    }

    /// Feed one key press. An empty or blank name is rejected on Enter: the edit stays open.
    pub fn key(&mut self, key: &str, key_char: Option<&str>, ctrl: bool, alt: bool) -> EditOutcome {
        match key.to_ascii_lowercase().as_str() {
            "escape" => return EditOutcome::Cancel,
            "enter" => {
                return match clean_workspace_name(&self.buf) {
                    Some(name) => EditOutcome::Commit(name),
                    None => EditOutcome::Continue,
                }
            }
            "backspace" => {
                self.buf.pop();
            }
            "space" if !ctrl && !alt => self.push(" "),
            _ if !ctrl && !alt => {
                if let Some(ch) = key_char {
                    self.push(ch);
                }
            }
            _ => {}
        }
        EditOutcome::Continue
    }

    fn push(&mut self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            if self.buf.chars().count() < MAX_WORKSPACE_NAME_CHARS {
                self.buf.push(c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(e: &mut NameEdit, s: &str) {
        for c in s.chars() {
            let k = c.to_string();
            e.key(&k, Some(&k), false, false);
        }
    }

    #[test]
    fn typing_and_backspace_edit_the_buffer() {
        let mut e = NameEdit::new(1, "");
        typed(&mut e, "abc");
        e.key("backspace", None, false, false);
        assert_eq!(e.buf, "ab");
        e.key("space", None, false, false);
        typed(&mut e, "d");
        assert_eq!(e.buf, "ab d");
    }

    #[test]
    fn enter_commits_the_trimmed_name_and_escape_cancels() {
        let mut e = NameEdit::new(1, "  api  ");
        assert_eq!(
            e.key("enter", None, false, false),
            EditOutcome::Commit("api".into())
        );
        assert_eq!(e.key("escape", None, false, false), EditOutcome::Cancel);
    }

    #[test]
    fn blank_name_is_rejected_and_the_edit_stays_open() {
        let mut e = NameEdit::new(1, "x");
        e.key("backspace", None, false, false);
        assert_eq!(e.key("enter", None, false, false), EditOutcome::Continue);
        typed(&mut e, "   ");
        assert_eq!(e.key("enter", None, false, false), EditOutcome::Continue);
    }

    #[test]
    fn length_is_capped_and_control_text_ignored() {
        let mut e = NameEdit::new(1, "");
        typed(&mut e, &"x".repeat(80));
        assert_eq!(e.buf.chars().count(), MAX_WORKSPACE_NAME_CHARS);
        let mut e = NameEdit::new(1, "");
        e.key("a", Some("\u{7}"), false, false);
        e.key("c", Some("c"), true, false);
        assert_eq!(e.buf, "");
    }
}
