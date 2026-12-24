use std::path::{Path, PathBuf};

use arvine::gui::cwd::{active_pane_cwd, apply_reports, cwd_changed, spawn_dir};
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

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

#[test]
fn reports_say_whether_any_pane_changed_folder() {
    let t = tempfile::tempdir().expect("tmp");
    let [a, b, gone] = ["a", "b", "gone"].map(|n| t.path().join(n));
    std::fs::create_dir(&a).expect("a");
    std::fs::create_dir(&b).expect("b");
    let mut m = WorkspaceManager::new();
    let (ws, first) = m.create_workspace("w", a.clone());
    let second = m
        .split_pane(ws, first, SplitAxis::Horizontal)
        .expect("split");
    let focused = m.workspace(ws).expect("ws").active_pane;
    let unfocused = if focused == first { second } else { first };
    let report = |pane, dir: &Path| (ws, pane, dir.to_string_lossy().into_owned());

    // (case, reports of one poll, whether a folder changed); each row follows the last
    let polls = [
        ("no report", vec![], false),
        ("focused, same folder", vec![report(focused, &a)], false),
        ("focused, new folder", vec![report(focused, &b)], true),
        ("focused, repeated", vec![report(focused, &b)], false),
        ("unfocused, new folder", vec![report(unfocused, &b)], true),
        ("unfocused, repeated", vec![report(unfocused, &b)], false),
        ("not a folder", vec![report(focused, &gone)], false),
        ("unknown pane", vec![report(999, &a)], false),
        (
            "unknown workspace",
            vec![(999, first, a.to_string_lossy().into_owned())],
            false,
        ),
        (
            "change before a repeat",
            vec![report(unfocused, &a), report(focused, &b)],
            true,
        ),
        (
            "change after a repeat",
            vec![report(focused, &b), report(unfocused, &b)],
            true,
        ),
    ];
    for (case, reports, changed) in polls {
        assert_eq!(apply_reports(&mut m, reports), changed, "{case}");
    }
    let panes = &m.workspace(ws).expect("ws").panes;
    assert!(panes.values().all(|p| p.cwd == b), "every report applied");
}
