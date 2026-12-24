//! Records the files an agent's edit tools change, so each change can be kept or undone.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use arvine_mux::edits::{EditContext, EditStore};
use serde_json::Value;

const WAIT: Duration = Duration::from_secs(2);
const LOCK_WAIT: Duration = Duration::from_millis(500);

/// Handle one hook input. Returns why an edit was not recorded; never any file content.
pub fn run(home: &Path, workspace: u64, pane: u64, raw: &str) -> Option<String> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let key = match v["tool_name"].as_str()? {
        "Edit" | "Write" | "MultiEdit" => "file_path",
        "NotebookEdit" => "notebook_path",
        _ => return None,
    };
    let before = match v["hook_event_name"].as_str()? {
        "PreToolUse" => true,
        "PostToolUse" => false,
        _ => return None,
    };
    let mut path = PathBuf::from(v["tool_input"][key].as_str()?);
    let note = |why: &str| Some(format!("arvine hook: edit not recorded: {why}"));
    if path.is_relative() {
        match v["cwd"].as_str().map(Path::new) {
            Some(cwd) if cwd.is_absolute() => path = cwd.join(path),
            _ => return note("relative path without an absolute cwd"),
        }
    }
    let store = EditStore::new(home, LOCK_WAIT);
    // Only these tools come here, and only Claude has them.
    let context = EditContext {
        agent: "claude".to_string(),
        workspace,
        pane,
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = if before {
            store.begin_edit(&context, &path).map(drop)
        } else {
            store.finish_edit(&context, &path).map(drop)
        };
        let _ = tx.send(result);
    });
    match rx.recv_timeout(WAIT) {
        Ok(Ok(())) => None,
        Ok(Err(e)) => note(e.to_string().lines().next().unwrap_or("failed")),
        Err(_) => note("timed out"),
    }
}
