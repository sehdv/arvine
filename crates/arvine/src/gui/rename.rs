//! Wiring for the inline pane-name editor.
use arvine_mux::workspace::PaneId;
use gpui::{Context, KeyDownEvent, Window};

use super::ArvineView;
use crate::rename::{EditOutcome, NameEdit};

impl ArvineView {
    /// Opens the field on `pane`'s row, holding the name the row shows.
    pub(super) fn begin_rename(&mut self, pane: PaneId, name: &str) {
        self.rename_edit = Some((NameEdit::new(pane, name), name.to_string()));
    }

    /// Text shown for a pane row: the live buffer with a caret while it is being edited.
    pub(super) fn sidebar_label(&self, pane: PaneId, name: &str) -> String {
        match &self.rename_edit {
            Some((e, _)) if e.ws == pane => format!("{}█", e.buf),
            _ => name.to_string(),
        }
    }

    /// Route a key press to the editor; true when it was consumed.
    pub(super) fn rename_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((edit, start)) = self.rename_edit.as_mut() else {
            return false;
        };
        let pane = edit.ws;
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        // A pane that closed took its field with it: the key is not the editor's.
        if !mgr.workspaces().iter().any(|w| w.panes.contains_key(&pane)) {
            self.rename_edit = None;
            return false;
        }
        let ks = &ev.keystroke;
        let done = press(
            start,
            edit,
            &ks.key,
            ks.key_char.as_deref(),
            ks.modifiers.control,
            ks.modifiers.alt,
        );
        if let Some(save) = done {
            self.rename_edit = None;
            if let Some(name) = save {
                let _ = mgr.rename_pane(pane, &name);
            }
        }
        drop(mgr);
        window.focus(&self.focus_handle, cx);
        cx.notify();
        true
    }
}

/// One key press on an edit that began as `start`. None keeps the field open; else it closes,
/// with the name to save, if any. An empty name removes the pane's own.
fn press(
    start: &str,
    edit: &mut NameEdit,
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
) -> Option<Option<String>> {
    match edit.key(key, key_char, ctrl, alt) {
        EditOutcome::Cancel => Some(None),
        _ if !key.eq_ignore_ascii_case("enter") => None,
        // Saving what was there must not fix the program's title as the pane's name.
        _ if edit.buf == start => Some(None),
        EditOutcome::Commit(name) => Some(Some(name)),
        // Enter on a blank name, which `NameEdit` refuses.
        EditOutcome::Continue => Some(Some(String::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::{press, NameEdit};

    #[test]
    fn a_key_saves_keeps_or_drops_the_edit() {
        let long = "x".repeat(60);
        let save = |name: &str| Some(Some(name.to_string()));
        let (open, closed) = (None, Some(None));
        // Start text, typed text, key, outcome.
        let table = [
            ("zsh", "api", "enter", save("api")),
            ("zsh", "  api  ", "Enter", save("api")),
            ("zsh", "zsh2", "enter", save("zsh2")),
            ("zsh", "zsh", "enter", closed.clone()),
            (" zsh ", " zsh ", "enter", closed.clone()),
            (long.as_str(), long.as_str(), "enter", closed.clone()),
            ("", "", "enter", closed.clone()),
            ("zsh", "", "enter", save("")),
            ("zsh", "   ", "enter", save("")),
            ("zsh", "api", "escape", closed.clone()),
            ("zsh", "", "Escape", closed.clone()),
            ("zsh", "zsh", "escape", closed),
            ("zsh", "api", "tab", open.clone()),
            ("zsh", "", "backspace", open.clone()),
            ("zsh", "zsh", "left", open),
        ];
        for (start, typed, key, want) in table {
            let mut edit = NameEdit::new(1, typed);
            let got = press(start, &mut edit, key, None, false, false);
            assert_eq!(got, want, "{start:?} {typed:?} {key}");
        }
    }

    #[test]
    fn typing_keeps_the_field_open_and_edits_the_text() {
        let mut edit = NameEdit::new(1, "zsh");
        assert_eq!(press("zsh", &mut edit, "a", Some("a"), false, false), None);
        assert_eq!(edit.buf, "zsha");
    }
}
