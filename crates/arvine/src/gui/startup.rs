//! What the app opens with, and saving it for the next start.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use arvine_mux::git::inspect_git;
use arvine_mux::workspace::{pane_env, PaneId, WorkspaceId, WorkspaceManager};
use arvine_pty::{PtyConfig, PtySession};
use gpui::App;

use super::ArvineView;
use crate::session;

/// What to do about the folder the app was started in, once workspaces were restored.
#[derive(Debug, PartialEq)]
enum Choice {
    Keep,
    Add,
    Activate(WorkspaceId, PaneId),
}

/// A folder in the form it is compared in: Windows ignores case and the slash direction.
fn folded(path: &Path) -> PathBuf {
    if cfg!(windows) {
        let lower = path.to_string_lossy().to_lowercase().replace('/', "\\");
        Path::new(&lower).components().collect()
    } else {
        path.components().collect()
    }
}

/// `own` are folders that are no project (the user's home, the executable's), and so is
/// everything inside `system`. `active` is the restored pane that wins over earlier ones.
fn decide(
    panes: &[(WorkspaceId, PaneId, PathBuf)],
    active: Option<(WorkspaceId, PaneId)>,
    cwd: &Path,
    own: &[Option<PathBuf>],
    system: Option<&Path>,
) -> Choice {
    let here = folded(cwd);
    if own.iter().flatten().any(|dir| folded(dir) == here)
        || system.is_some_and(|dir| here.starts_with(folded(dir)))
    {
        return Choice::Keep;
    }
    let mut matches = panes.iter().filter(|(_, _, dir)| folded(dir) == here);
    let first = matches.clone().next();
    matches
        .find(|&&(ws, pane, _)| active == Some((ws, pane)))
        .or(first)
        .map_or(Choice::Add, |&(ws, pane, _)| Choice::Activate(ws, pane))
}

/// The same variables, in the same order, as the home folder in main.rs.
fn user_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn open_current_dir(mgr: &mut WorkspaceManager, cwd: PathBuf) -> (WorkspaceId, PaneId) {
    let name = cwd
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("workspace")
        .to_string();
    mgr.create_workspace(name, cwd)
}

/// Shows the folder the app was started in beside the restored workspaces.
fn follow_current_dir(mgr: &mut WorkspaceManager, cwd: PathBuf) {
    let panes: Vec<_> = mgr
        .workspaces()
        .iter()
        .flat_map(|ws| ws.panes.values().map(move |p| (ws.id, p.id, p.cwd.clone())))
        .collect();
    let active = mgr
        .active_workspace_id()
        .and_then(|id| mgr.workspace(id).map(|ws| (id, ws.active_pane)));
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let system = std::env::var_os("SystemRoot")
        .filter(|dir| cfg!(windows) && !dir.is_empty())
        .map(PathBuf::from);
    match decide(
        &panes,
        active,
        &cwd,
        &[user_home(), exe_dir],
        system.as_deref(),
    ) {
        Choice::Keep => {}
        Choice::Add => {
            open_current_dir(mgr, cwd);
        }
        Choice::Activate(ws, pane) => {
            let _ = mgr.focus_pane(ws, pane);
        }
    }
}

/// The workspaces the app opens with: the saved ones, else one for the current folder.
/// Only that fresh one gets its shell here; restored panes get theirs from the first poll.
pub(super) fn start(home: &Path) -> (WorkspaceManager, BTreeMap<PaneId, PtySession>) {
    let current = std::env::current_dir().ok();
    let mut mgr = WorkspaceManager::new();
    let mut ptys = BTreeMap::new();
    let restored = session::load(home).map_or(0, |layout| mgr.restore_layout(&layout));
    let mut fresh = None;
    if restored == 0 {
        let cwd = current.unwrap_or_else(|| PathBuf::from("."));
        fresh = Some((open_current_dir(&mut mgr, cwd.clone()), cwd));
    } else if let Some(cwd) = current {
        follow_current_dir(&mut mgr, cwd);
    }
    let active = mgr
        .active_workspace_id()
        .and_then(|id| mgr.workspace(id).map(|ws| (id, ws.cwd.clone())));
    if let Some((id, cwd)) = active {
        if let Ok(git) = inspect_git(&cwd) {
            mgr.set_workspace_git(id, &cwd, git);
        }
    }
    if let Some(((ws_id, pane_id), cwd)) = fresh {
        let env = pane_env(home, Some(&ws_id.to_string()), Some(&pane_id.to_string()));
        if let Ok(session) = PtySession::spawn(PtyConfig {
            cwd,
            cols: 110,
            rows: 32,
            env,
            wake: Some(mgr.wake()),
            ..Default::default()
        }) {
            ptys.insert(pane_id, session);
        }
    }
    (mgr, ptys)
}

/// Saves once more when the app quits; the 2 s tick covers the time before. Registered on the
/// app, not the view: closing the window drops the view before the app quits.
pub(super) fn save_on_quit(home: PathBuf, manager: Arc<Mutex<WorkspaceManager>>, cx: &App) {
    App::on_app_quit(cx, move |_| {
        let layout = manager
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .saved_layout();
        let _ = session::save(&home, &layout);
        async {}
    })
    .detach();
}

impl ArvineView {
    /// A failed save is silent; the next call tries again.
    pub(super) fn save_layout(&mut self) {
        let layout = self
            .manager
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .saved_layout();
        let _ = self.wiring.saver.save_if_changed(&self.home, &layout);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_folder_is_kept_activated_or_added() {
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        let at = |rest: &str| PathBuf::from(format!("{root}{rest}"));
        let panes = [
            (1, 1, at("work/app")),
            (1, 2, at("Users/me")),
            (2, 3, at("work/lib")),
            (3, 4, at("work/lib")),
            (3, 5, at("Windows")),
            (3, 6, at("opt/arvine")),
        ];
        let own = [Some(at("Users/me")), Some(at("opt/arvine"))];
        let system = at("Windows");
        use Choice::{Activate, Add, Keep};
        let windows_only = |yes: Choice| if cfg!(windows) { yes } else { Add };
        let table = [
            ("work/app", None, Activate(1, 1)),
            ("work/app/", None, Activate(1, 1)),
            ("work/lib", None, Activate(2, 3)),
            ("work/lib", Some((3, 4)), Activate(3, 4)),
            ("work/lib", Some((1, 1)), Activate(2, 3)),
            ("work", None, Add),
            ("work/app/src", None, Add),
            ("work/ap", None, Add),
            ("work/app2", None, Add),
            ("WORK/App", None, windows_only(Activate(1, 1))),
            ("Users/me", None, Keep),
            ("Users/me/", Some((1, 2)), Keep),
            ("Users/me/project", None, Add),
            ("opt/arvine", None, Keep),
            ("opt/arvine/project", None, Add),
            ("Windows", None, Keep),
            ("Windows/System32", None, Keep),
            ("WindowsApps", None, Add),
        ];
        for (cwd, active, expected) in table {
            let got = decide(&panes, active, &at(cwd), &own, Some(&system));
            assert_eq!(got, expected, "{cwd} {active:?}");
        }
        if cfg!(windows) {
            let back = Path::new("c:\\WORK\\app\\");
            assert_eq!(decide(&panes, None, back, &own, None), Activate(1, 1));
            let under = Path::new("c:/windows/system32");
            assert_eq!(decide(&[], None, under, &[], Some(&system)), Keep);
        }
        assert_eq!(decide(&[], None, &at("work"), &[None, None], None), Add);
    }

    #[test]
    fn every_spelling_of_a_folder_matches_and_no_neighbour_does() {
        let root = std::env::temp_dir();
        let mut cases = 0;
        for name in ["app", "my app", "Проект", "a.b", "app-2"] {
            let dir = root.join(name);
            let panes = [(7, 9, dir.clone())];
            let text = dir.to_string_lossy().into_owned();
            let mut same = vec![text.clone(), format!("{text}/"), format!("{text}/.")];
            if cfg!(windows) {
                same.push(text.to_uppercase());
                same.push(text.replace('\\', "/"));
                same.push(format!("{text}\\"));
            }
            for spelling in same {
                let got = decide(&panes, None, Path::new(&spelling), &[], None);
                assert_eq!(got, Choice::Activate(7, 9), "{spelling}");
                cases += 1;
            }
            for other in [root.clone(), dir.join("src"), root.join(format!("{name}x"))] {
                let got = decide(&panes, None, &other, &[], None);
                assert_eq!(got, Choice::Add, "{}", other.display());
                cases += 1;
            }
        }
        assert_eq!(cases, 5 * if cfg!(windows) { 9 } else { 6 });
    }

    #[test]
    fn a_start_without_a_usable_file_is_the_plain_one() {
        let home = tempfile::tempdir().expect("tempdir");
        let relative = r#"{"version":1,"layout":{"active":0,"workspaces":[{"name":"x",
            "worktree_branch":null,"active_pane":1,"layout":{"Leaf":1},"panes":{"1":"no/such"}}]}}"#;
        for file in [None, Some("not json"), Some(relative)] {
            if let Some(text) = file {
                std::fs::write(home.path().join("session.json"), text).expect("write");
            }
            let (mgr, ptys) = start(home.path());
            let all = mgr.workspaces();
            assert_eq!(all.len(), 1, "{file:?}");
            assert_eq!(Some(&all[0].cwd), std::env::current_dir().ok().as_ref());
            assert!(ptys.keys().eq(all[0].panes.keys()), "{file:?}");
        }
    }

    #[test]
    fn a_restored_start_adds_the_current_folder_and_starts_nothing_itself() {
        let home = tempfile::tempdir().expect("tempdir");
        let project = tempfile::tempdir().expect("tempdir");
        let mut before = WorkspaceManager::new();
        before.create_workspace("saved", project.path().to_path_buf());
        session::save(home.path(), &before.saved_layout()).expect("save");

        let (mgr, ptys) = start(home.path());

        assert!(ptys.is_empty());
        let all = mgr.workspaces();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "saved");
        assert_eq!(mgr.active_workspace_id(), Some(all[1].id));
        assert!(all
            .iter()
            .all(|w| w.panes.values().all(|p| p.launch.is_none())));
    }
}
