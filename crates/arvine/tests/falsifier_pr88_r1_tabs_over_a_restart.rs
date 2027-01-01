#![allow(warnings, clippy::all)]
//! The whole way of a tab: named after its folder, renamed, switched with Ctrl+Tab, closed,
//! written to the session file and opened again, also while other work changes the tabs.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use arvine::gui::tab_name;
use arvine::session::{load, Saver};
use arvine::terminal_input::tab_step;
use arvine_mux::workspace::{SplitAxis, WorkspaceId, WorkspaceManager};

/// The next start: the file read into a new manager.
fn restarted(home: &Path) -> WorkspaceManager {
    let layout = load(home).expect("the saved file loads");
    let mut mgr = WorkspaceManager::new();
    assert_eq!(mgr.restore_layout(&layout), layout.workspaces.len());
    mgr
}

/// Name, number of panes and folder of every tab as drawn, and the place of the active one.
fn row(mgr: &WorkspaceManager) -> (Vec<(String, usize, PathBuf)>, Option<usize>) {
    let all = mgr.workspaces();
    let active = mgr.active_workspace_id();
    let place = all.iter().position(|ws| Some(ws.id) == active);
    let tabs = all
        .iter()
        .map(|ws| (ws.name.clone(), ws.panes.len(), ws.cwd.clone()))
        .collect();
    (tabs, place)
}

fn ids(mgr: &WorkspaceManager) -> Vec<WorkspaceId> {
    mgr.workspaces().iter().map(|ws| ws.id).collect()
}

/// The names that Ctrl+Tab shows on one way round, starting after the active tab.
fn round(mgr: &mut WorkspaceManager, forward: bool) -> Vec<String> {
    let all = ids(mgr);
    let mut names = Vec::new();
    for _ in 0..all.len() {
        let to = tab_step(&all, mgr.active_workspace_id(), false, false, forward);
        let id = to.expect("a step").expect("a terminal tab");
        mgr.select_workspace(id).expect("select");
        names.push(mgr.workspace(id).expect("tab").name.clone());
    }
    names
}

#[test]
fn keeps_names_order_and_the_shown_tab_over_two_restarts() {
    let root = tempfile::tempdir().expect("tempdir");
    let long = "a".repeat(47);
    // Letters around the longest name a tab keeps (48), spaces at the cut, other scripts.
    let folders = [
        "api".to_string(),
        "two words".to_string(),
        "日本語 é".to_string(),
        long.clone(),
        format!("{long}b"),
        format!("{long}bc"),
        format!("{long} c"),
        format!("{}日本", "é".repeat(47)),
        "-x".to_string(),
    ];
    let mut cases = 0;
    for shown in 0..folders.len() {
        for renamed in [None, Some("my name"), Some("  “x” · y  ")] {
            let home = tempfile::tempdir().expect("home");
            let mut before = WorkspaceManager::new();
            for (at, name) in folders.iter().enumerate() {
                let dir = root.path().join(name);
                std::fs::create_dir_all(&dir).expect("mkdir");
                let (ws, pane) = before.create_workspace(tab_name(&dir), dir);
                let want: String = name.chars().take(48).collect();
                let got = &before.workspace(ws).expect("tab").name;
                assert_eq!(got, want.trim_end(), "{name}");
                if at % 2 == 1 {
                    before
                        .split_pane(ws, pane, SplitAxis::Horizontal)
                        .expect("split");
                }
            }
            let all = ids(&before);
            if let Some(name) = renamed {
                let clean = before.rename_workspace(all[shown], name).expect("rename");
                assert_eq!(clean, name.trim());
            }
            before.select_workspace(all[shown]).expect("select");
            // A tab beside the shown one goes, the shown one stays shown.
            let gone = (shown + 1) % all.len();
            before.close_workspace(all[gone]).expect("close");
            let what = format!("shown {shown}, renamed {renamed:?}");
            assert_eq!(before.active_workspace_id(), Some(all[shown]), "{what}");

            assert_eq!(
                Saver::default().save_if_changed(home.path(), &before.saved_layout()),
                Ok(true)
            );
            let mut after = restarted(home.path());
            assert_eq!(row(&after), row(&before), "{what}");
            Saver::default()
                .save_if_changed(home.path(), &after.saved_layout())
                .expect("save");
            assert_eq!(row(&restarted(home.path())), row(&before), "{what}, twice");

            for forward in [true, false] {
                let mut old: Vec<String> = row(&before).0.into_iter().map(|t| t.0).collect();
                let start = row(&before).1.expect("shown");
                old.rotate_left(start);
                if forward {
                    old.rotate_left(1);
                } else {
                    old.reverse();
                }
                assert_eq!(round(&mut after, forward), old, "{what}, {forward}");
                assert_eq!(row(&after).1, Some(start), "{what}: all the way round");
            }
            cases += 1;
        }
    }
    assert_eq!(cases, folders.len() * 3);
}

#[test]
fn keeps_every_save_whole_while_tabs_open_close_and_get_names() {
    let root = tempfile::tempdir().expect("tempdir");
    let home = tempfile::tempdir().expect("home");
    let folders: Vec<PathBuf> = (0..8).map(|n| root.path().join(format!("f{n}"))).collect();
    for folder in &folders {
        std::fs::create_dir(folder).expect("mkdir");
    }
    // A tab's name always begins with the name of its folder, so a mix-up shows.
    let name = |folder: &Path, step: usize| format!("{} {step}", tab_name(folder));
    let mut first = WorkspaceManager::new();
    for folder in &folders {
        first.create_workspace(name(folder, 0), folder.clone());
    }
    let mgr = Arc::new(Mutex::new(first));
    let busy = Arc::clone(&mgr);
    let dirs = folders.clone();
    let worker = std::thread::spawn(move || {
        for step in 1..=600_usize {
            let mut m = busy.lock().expect("lock");
            let all = ids(&m);
            let at = all[step * 7 % all.len()];
            let folder = m.workspace(at).expect("tab").cwd.clone();
            match step % 4 {
                0 => {
                    m.close_workspace(at).expect("close");
                    let next = &dirs[step % dirs.len()];
                    m.create_workspace(name(next, step), next.clone());
                }
                1 => m.select_workspace(at).expect("select"),
                _ => drop(
                    m.rename_workspace(at, &name(&folder, step))
                        .expect("rename"),
                ),
            }
            drop(m);
            std::thread::yield_now();
        }
    });
    let mut saver = Saver::default();
    let mut saves = 0;
    loop {
        let ended = worker.is_finished();
        let layout = mgr.lock().expect("lock").saved_layout();
        // Another program (a virus scanner) can hold the file for a moment; a save is tried again.
        let mut tries = 0;
        while let Err(why) = saver.save_if_changed(home.path(), &layout) {
            tries += 1;
            assert!(tries < 200, "save {saves}: {why}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(load(home.path()).as_ref(), Some(&layout), "save {saves}");
        assert_eq!(layout.workspaces.len(), folders.len(), "save {saves}");
        for ws in &layout.workspaces {
            let folder = &ws.panes[&ws.active_pane];
            let start = format!("{} ", tab_name(folder));
            assert!(ws.name.starts_with(&start), "save {saves}: {ws:?}");
        }
        saves += 1;
        if ended {
            break;
        }
    }
    worker.join().expect("worker");
    assert_eq!(
        row(&restarted(home.path())),
        row(&mgr.lock().expect("lock"))
    );
}
