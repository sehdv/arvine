//! Wiring for the inline workspace-name editor.
use arvine_mux::workspace::WorkspaceId;
use gpui::{Context, KeyDownEvent, Window};

use super::ArvineView;
use crate::rename::{EditOutcome, NameEdit};

impl ArvineView {
    pub(super) fn begin_rename(&mut self, ws: WorkspaceId, name: &str) {
        self.rename_edit = Some(NameEdit::new(ws, name));
    }

    /// Text shown for a workspace row: the live buffer with a caret while it is being edited.
    pub(super) fn sidebar_label(&self, ws: WorkspaceId, name: &str) -> String {
        match &self.rename_edit {
            Some(e) if e.ws == ws => format!("{}█", e.buf),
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
        let Some(edit) = self.rename_edit.as_mut() else {
            return false;
        };
        let ks = &ev.keystroke;
        let ws = edit.ws;
        match edit.key(
            &ks.key,
            ks.key_char.as_deref(),
            ks.modifiers.control,
            ks.modifiers.alt,
        ) {
            EditOutcome::Continue => {}
            EditOutcome::Cancel => self.rename_edit = None,
            EditOutcome::Commit(name) => {
                self.rename_edit = None;
                let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                let _ = mgr.rename_workspace(ws, &name);
            }
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
        true
    }
}
