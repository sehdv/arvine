use std::path::{Path, PathBuf};

use arvine::gui::cwd::{active_pane_cwd, apply_reports, cwd_changed, spawn_dir};
use arvine_mux::workspace::WorkspaceManager;

#[test]
fn spawn_dir_prefers_live_then_start() {
    let t = tempfile::tempdir().expect("tmp");
    let live = t.path().join("live");
    let start = t.path().join("start");
    std::fs::create_dir(&start).expect("start");
    assert_eq!(spawn_dir(&live, &start), start, "live deleted");
    std::fs::create_dir(&live).expect("live");
    assert_eq!(spawn_dir(&live, &start), live);
    let gone = t.path().join("gone");
    assert_eq!(spawn_dir(&gone, &gone), gone, "both missing keeps live");
}

#[test]
fn reports_apply_and_bad_ones_are_ignored() {
    let t = tempfile::tempdir().expect("tmp");
    let b = t.path().join("b");
    std::fs::create_dir(&b).expect("b");
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", t.path().to_path_buf());
    apply_reports(
        &mut m,
        vec![
            (ws, p, t.path().join("nope").to_string_lossy().into_owned()),
            (ws, p, b.to_string_lossy().into_owned()),
        ],
    );
    assert_eq!(m.workspace(ws).expect("ws").cwd, b);
    assert_eq!(active_pane_cwd(&m), Some(b));
}

#[test]
fn cwd_change_forces_refresh_once() {
    let mut last: Option<(u64, PathBuf)> = None;
    assert!(!cwd_changed(&mut last, None));
    assert!(cwd_changed(&mut last, Some((1, Path::new("/a")))));
    assert!(!cwd_changed(&mut last, Some((1, Path::new("/a")))));
    assert!(cwd_changed(&mut last, Some((1, Path::new("/b")))));
    assert!(cwd_changed(&mut last, Some((2, Path::new("/b")))));
}
