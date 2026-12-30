//! A pane's folder stays absolute however its shell names it.

use std::path::{Component, Path, PathBuf};

use arvine_mux::workspace::restore::SavedLayout;
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId, WorkspaceManager};

fn cwd_of(m: &WorkspaceManager, ws: WorkspaceId, pane: PaneId) -> PathBuf {
    m.workspace(ws).expect("ws").panes[&pane].cwd.clone()
}

/// Every report that names a folder, with what the pane must hold afterwards.
fn folders(dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    let here = std::env::current_dir().expect("current dir");
    let without_drive: PathBuf = here
        .components()
        .filter(|c| !matches!(c, Component::Prefix(_)))
        .collect();
    let mut relative = vec![
        PathBuf::from("/"),
        without_drive,
        PathBuf::from("src"),
        PathBuf::from("."),
    ];
    if let Some(Component::Prefix(drive)) = here.components().next() {
        relative.push(PathBuf::from(drive.as_os_str()));
    }
    let mut trailing = dir.join("a").into_os_string();
    trailing.push(std::path::MAIN_SEPARATOR_STR);
    let absolute = [
        dir.join("a"),
        PathBuf::from(trailing),
        dir.join("a").join(".."),
    ];
    absolute
        .into_iter()
        .map(|p| (p.clone(), p))
        .chain(relative.into_iter().map(|p| {
            let full = std::path::absolute(&p).expect("absolute");
            (p, full)
        }))
        .collect()
}

#[test]
fn a_reported_folder_is_stored_absolute_and_only_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let start = dir.path().join("start");
    std::fs::create_dir(&start).expect("mkdir");
    std::fs::create_dir(dir.path().join("a")).expect("mkdir");

    for (report, want) in folders(dir.path()) {
        for active in [true, false] {
            let what = format!("{report:?}, active {active}");
            let mut m = WorkspaceManager::new();
            let (ws, first) = m.create_workspace("w", start.clone());
            let second = m.split_pane(ws, first, SplitAxis::Vertical).expect("split");
            let (pane, other) = (first, second);
            m.focus_pane(ws, if active { pane } else { other })
                .expect("focus");
            let rev = m.revision();

            assert!(m.set_pane_cwd(ws, pane, report.clone()), "{what}");
            let got = cwd_of(&m, ws, pane);
            assert_eq!(got.as_os_str(), want.as_os_str(), "{what}");
            assert!(got.is_absolute() && got.is_dir(), "{what}: {got:?}");
            assert_eq!(m.revision(), rev + 1, "{what}");
            let shown = if active { &want } else { &start };
            assert_eq!(
                m.workspace(ws).expect("ws").cwd.as_os_str(),
                shown.as_os_str(),
                "{what}"
            );
            assert_eq!(cwd_of(&m, ws, other), start, "{what}");

            assert!(!m.set_pane_cwd(ws, pane, report.clone()), "{what}: again");
            assert!(!m.set_pane_cwd(ws, pane, want.clone()), "{what}: full form");
            assert_eq!(m.revision(), rev + 1, "{what}");

            let text = serde_json::to_string(&m.saved_layout()).expect("serialize");
            let saved: SavedLayout = serde_json::from_str(&text).expect("parse");
            let mut after = WorkspaceManager::new();
            after.restore_layout(&saved);
            let restored = after.workspaces();
            assert_eq!(restored.len(), 1, "{what}");
            assert_eq!(restored[0].panes.len(), 2, "{what}");
            assert!(
                restored[0].panes.values().any(|p| p.cwd == want),
                "{what}: {restored:?}"
            );
        }
    }
}

#[test]
fn what_is_not_a_folder_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("file");
    std::fs::write(&file, "x").expect("write");
    let reports = [
        dir.path().join("nope"),
        file,
        PathBuf::new(),
        PathBuf::from("no/such/folder"),
        PathBuf::from("/no/such/folder"),
        PathBuf::from("Cargo.toml"),
    ];
    let mut m = WorkspaceManager::new();
    let (ws, pane) = m.create_workspace("w", dir.path().to_path_buf());
    let rev = m.revision();
    for report in reports {
        for _ in 0..2 {
            assert!(!m.set_pane_cwd(ws, pane, report.clone()), "{report:?}");
        }
        assert_eq!(cwd_of(&m, ws, pane), dir.path(), "{report:?}");
        assert_eq!(m.workspace(ws).expect("ws").cwd, dir.path(), "{report:?}");
    }
    assert!(!m.set_pane_cwd(ws, 999, PathBuf::from("src")));
    assert!(!m.set_pane_cwd(999, pane, PathBuf::from("src")));
    assert_eq!(m.revision(), rev);
}

/// The answer and the folder follow the folder that was named, however it is spelled.
#[test]
fn any_spelling_is_taken_only_when_it_names_a_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let here = std::env::current_dir().expect("current dir");
    let drive = match here.components().next() {
        Some(Component::Prefix(p)) => p.as_os_str().to_str().expect("utf-8").to_string(),
        _ => String::new(),
    };
    let heads = [
        String::new(),
        "/".to_string(),
        "\\".to_string(),
        "./".to_string(),
        "../".to_string(),
        drive.clone(),
        format!("{drive}/"),
        "1:".to_string(),
    ];
    let bodies = [
        "",
        "src",
        "tests",
        "nope",
        "Cargo.toml",
        "src/../src",
        "nope/..",
        "src ",
        "src.",
        " ",
        "...",
        "é 日本",
        "NUL",
        "a\0b",
    ];
    let tails = ["", "/", "/.", "/.."];
    let (mut cases, mut taken, mut refused) = (0, 0, 0);
    for head in &heads {
        for body in bodies {
            for tail in tails {
                let report = PathBuf::from(format!("{head}{body}{tail}"));
                let mut m = WorkspaceManager::new();
                let (ws, pane) = m.create_workspace("w", dir.path().to_path_buf());
                let rev = m.revision();
                let named = report.is_dir();

                assert_eq!(
                    m.set_pane_cwd(ws, pane, report.clone()),
                    named,
                    "{report:?}"
                );
                let got = cwd_of(&m, ws, pane);
                if named {
                    assert!(got.is_absolute() && got.is_dir(), "{report:?}: {got:?}");
                    assert_eq!(
                        got.canonicalize().expect("stored"),
                        report.canonicalize().expect("reported"),
                        "{report:?}: {got:?}"
                    );
                    if report.is_absolute() {
                        assert_eq!(got.as_os_str(), report.as_os_str(), "{report:?}");
                    }
                    taken += 1;
                } else {
                    assert_eq!(got.as_os_str(), dir.path().as_os_str(), "{report:?}");
                    refused += 1;
                }
                assert!(
                    !m.set_pane_cwd(ws, pane, report.clone()),
                    "{report:?}: again"
                );
                assert_eq!(m.revision(), rev + u64::from(named), "{report:?}");
                assert_eq!(m.workspace(ws).expect("ws").cwd, got, "{report:?}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, heads.len() * bodies.len() * tails.len());
    assert!(taken > 50 && refused > 50, "{taken} {refused}");
}
