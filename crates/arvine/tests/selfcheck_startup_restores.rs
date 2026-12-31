//! Start-up restores the saved workspaces, and the tick and the quit hook save them.

use std::fs;
use std::path::{Path, PathBuf};

use arvine::session::{load, Saver};
use arvine_mux::workspace::{SplitAxis, SplitNode, WorkspaceManager};

/// Name, folder of the active pane, pane folders and whether it is split top to bottom or side by
/// side, for each workspace.
type Shape = Vec<(String, PathBuf, Vec<PathBuf>, bool)>;

fn shape(mgr: &WorkspaceManager) -> Shape {
    mgr.workspaces()
        .iter()
        .map(|ws| {
            let panes: Vec<PathBuf> = ws.panes.values().map(|p| p.cwd.clone()).collect();
            let at = ws.panes[&ws.active_pane].cwd.clone();
            (
                ws.name.clone(),
                at,
                panes,
                matches!(
                    ws.layout,
                    SplitNode::Split {
                        axis: SplitAxis::Vertical,
                        ..
                    }
                ),
            )
        })
        .collect()
}

fn active_name(mgr: &WorkspaceManager) -> Option<String> {
    let ws = mgr.workspace(mgr.active_workspace_id()?)?;
    Some(ws.name.clone())
}

fn restored(home: &Path) -> WorkspaceManager {
    let mut mgr = WorkspaceManager::new();
    if let Some(layout) = load(home) {
        mgr.restore_layout(&layout);
    }
    mgr
}

#[test]
fn a_saved_session_comes_back_after_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    let (one, two, gone) = (
        dir.path().join("one"),
        dir.path().join("two"),
        dir.path().join("two").join("gone"),
    );
    fs::create_dir_all(&one).expect("one");
    fs::create_dir_all(&gone).expect("gone");

    let mut mgr = WorkspaceManager::new();
    let (first, pane) = mgr.create_workspace("first", one.clone());
    mgr.split_pane(first, pane, SplitAxis::Vertical)
        .expect("split");
    mgr.create_workspace("second", two.clone());
    mgr.create_workspace("third", gone.clone());
    mgr.select_workspace(first).expect("select");

    let mut saver = Saver::default();
    assert_eq!(saver.save_if_changed(&home, &mgr.saved_layout()), Ok(true));
    assert_eq!(saver.save_if_changed(&home, &mgr.saved_layout()), Ok(false));

    let back = restored(&home);
    assert_eq!(shape(&back), shape(&mgr));
    assert_eq!(active_name(&back).as_deref(), Some("first"));

    // A folder that is gone falls back to its parent.
    fs::remove_dir(&gone).expect("remove");
    assert_eq!(shape(&restored(&home))[2].1, two);
}

#[test]
fn closing_every_workspace_makes_the_next_start_plain() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut mgr = WorkspaceManager::new();
    let (ws, _) = mgr.create_workspace("only", dir.path().to_path_buf());
    let mut saver = Saver::default();
    assert_eq!(
        saver.save_if_changed(dir.path(), &mgr.saved_layout()),
        Ok(true)
    );
    mgr.close_workspace(ws).expect("close");
    assert_eq!(
        saver.save_if_changed(dir.path(), &mgr.saved_layout()),
        Ok(true)
    );
    assert!(load(dir.path()).is_none());
    assert!(restored(dir.path()).workspaces().is_empty());
}

#[test]
fn a_failed_save_is_tried_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    fs::write(&home, "a file, not a folder").expect("write");
    let mut mgr = WorkspaceManager::new();
    mgr.create_workspace("w", dir.path().to_path_buf());
    let mut saver = Saver::default();
    assert!(saver.save_if_changed(&home, &mgr.saved_layout()).is_err());
    fs::remove_file(&home).expect("remove");
    assert_eq!(saver.save_if_changed(&home, &mgr.saved_layout()), Ok(true));
    assert!(load(&home).is_some());
}

fn source(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    fs::read_to_string(path)
        .expect("source")
        .replace("\r\n", "\n")
}
