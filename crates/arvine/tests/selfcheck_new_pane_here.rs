//! Ctrl+Shift+N opens a pane in the focused pane's folder and creates no workspace.

use std::path::{Path, PathBuf};

use arvine::gui::cwd::active_pane_cwd;
use arvine_mux::workspace::{NoticeKind, WorkspaceManager};

fn source() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/mod.rs");
    std::fs::read_to_string(path)
        .expect("read gui/mod.rs")
        .replace("\r\n", "\n")
}

#[test]
fn the_action_opens_a_pane_and_creates_no_workspace() {
    let src = source();
    let start = src.find("fn spawn_new_workspace(").expect("the action");
    let body = &src[start..];
    let body = &body[..body.find("\n    }").expect("end of the action")];
    for needed in [
        "self.wiring.tab.leave();",
        "cwd::active_pane_cwd(&mgr)",
        "std::env::current_dir()",
        "mgr.new_pane_in(&cwd)",
        "Some(\"could not start a pane\".into())",
        "focused_pane(&mgr)",
        "mgr.notify_pane(",
        "window.focus(&self.focus_handle, cx);",
    ] {
        assert!(body.contains(needed), "the action lacks {needed}");
    }
    assert!(!body.contains("create_workspace"));
    // git runs in the background refresh, never on the UI thread
    assert!(!body.contains("inspect_git"));
    // the first pane at start is the only workspace this file creates
    assert_eq!(src.matches("create_workspace(").count(), 1);
}

/// The same steps as the action, on the model.
fn act(mgr: &mut WorkspaceManager) {
    let cwd = active_pane_cwd(mgr)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    mgr.new_pane_in(&cwd).expect("open a pane");
}

#[test]
fn two_actions_from_one_pane_give_three_panes_in_its_folder() {
    let start = tempfile::tempdir().expect("start folder");
    let live = tempfile::tempdir().expect("live folder");
    // the pane's start folder, and a folder the pane has moved to since
    for moved in [false, true] {
        let mut mgr = WorkspaceManager::new();
        let (ws, first) = mgr.create_workspace("w", start.path().to_path_buf());
        let folder = if moved { live.path() } else { start.path() };
        if moved {
            mgr.set_pane_cwd(ws, first, folder.to_path_buf());
        }
        let folder = active_pane_cwd(&mgr).expect("folder of the first pane");

        act(&mut mgr);
        act(&mut mgr);

        assert_eq!(mgr.workspaces().len(), 1, "moved: {moved}");
        assert_eq!(mgr.active_workspace_id(), Some(ws));
        let panes = &mgr.workspace(ws).expect("workspace").panes;
        assert_eq!(panes.len(), 3, "moved: {moved}");
        for (id, pane) in panes {
            assert_eq!(pane.cwd, folder, "pane {id}, moved: {moved}");
        }
    }
}

#[test]
fn a_failed_open_is_a_notice_that_needs_input() {
    let mut mgr = WorkspaceManager::new();
    let (ws, pane) = mgr.create_workspace("w", std::env::temp_dir());
    mgr.notify_pane(
        ws,
        pane,
        Some("could not start a pane".into()),
        "not a folder: x".into(),
    )
    .expect("notify");
    let panes = &mgr.workspace(ws).expect("workspace").panes;
    let notice = panes[&pane].notification.as_ref().expect("notice");
    assert_eq!(notice.kind, NoticeKind::NeedsInput);
}
