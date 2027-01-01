//! `arvine pane key`: turns key names into the bytes the window would send for those keys.

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse};
use arvine_mux::workspace::{PaneId, WorkspaceId};

use crate::shortcuts::is_leader;
use crate::terminal_input::{map_keystroke, InputAction};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneKey {
    pub workspace_id: Option<WorkspaceId>,
    pub pane_id: PaneId,
    /// The bytes of all keys, in order.
    pub text: String,
}

/// The bytes of one key word; `None` when the word names no key that reaches the program.
fn key_text(word: &str) -> Option<String> {
    let (mut control, mut shift, mut alt) = (false, false, false);
    let mut key = word;
    // A modifier needs a key after it, so "+" alone is the plus key.
    while let Some((name, rest)) = key.split_once('+').filter(|(_, rest)| !rest.is_empty()) {
        let held = match name.to_ascii_lowercase().as_str() {
            "ctrl" => &mut control,
            "shift" => &mut shift,
            "alt" => &mut alt,
            _ => return None,
        };
        if std::mem::replace(held, true) {
            return None;
        }
        key = rest;
    }
    let mut chars = key.chars();
    let name = match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() => {
            // Shift on anything but a letter types another character, which only the keyboard
            // layout knows.
            let letter = (c.is_lowercase() || c.is_uppercase()) && c.to_uppercase().len() == 1;
            if shift && !control && !letter {
                return None;
            }
            key.to_string()
        }
        _ => match key.to_ascii_lowercase().as_str() {
            "esc" => "escape".to_string(),
            name @ ("enter" | "escape" | "tab" | "space" | "backspace" | "delete" | "up"
            | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown") => {
                name.to_string()
            }
            _ => return None,
        },
    };
    // The leader key is the window's own, though it has bytes too.
    if is_leader(&name, control, shift, alt) {
        return None;
    }
    match map_keystroke(&name, None, control, shift, alt) {
        InputAction::WritePty(bytes) => String::from_utf8(bytes).ok(),
        InputAction::Shortcut(_) | InputAction::Ignore => None,
    }
}

/// The words after `pane key`; the error says what is wrong with them.
pub fn parse(rest: &[&str]) -> Result<PaneKey, String> {
    let bad = || "pane key needs a pane and at least one key".to_string();
    let (workspace_id, rest) = match rest {
        ["--workspace", id, rest @ ..] => (Some(id.parse().map_err(|_| bad())?), rest),
        _ => (None, rest),
    };
    let (pane, keys) = rest.split_first().ok_or_else(bad)?;
    if keys.is_empty() {
        return Err(bad());
    }
    let pane_id = pane.parse().map_err(|_| bad())?;
    let text = keys
        .iter()
        .map(|word| key_text(word).ok_or_else(|| format!("unknown key: {word}")))
        .collect::<Result<String, _>>()?;
    Ok(PaneKey {
        workspace_id,
        pane_id,
        text,
    })
}

/// Types the keys into a pane of the running window, all in one message.
pub(crate) async fn run(client: &IpcClient, key: &PaneKey) -> Result<String, String> {
    let command = IpcCommand::PaneSend {
        workspace_id: key.workspace_id,
        pane_id: key.pane_id,
        text: key.text.clone(),
        enter: false,
        agent: None,
    };
    match client.send(&command).await? {
        IpcResponse::Ok => Ok(format!("sent to pane {}", key.pane_id)),
        other => Err(format!("unexpected response: {other:?}")),
    }
}
