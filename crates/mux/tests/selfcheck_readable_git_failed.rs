//! A failed refresh reaches the workspace through `readable_git`: it keeps no rule of its own.

use arvine_mux::git::{readable_git, GitSummary, GIT_TIMED_OUT};
use arvine_mux::workspace::{WorkspaceId, WorkspaceManager};

fn state(mgr: &WorkspaceManager, id: WorkspaceId) -> (Option<GitSummary>, bool) {
    let ws = mgr.workspace(id).expect("workspace");
    (ws.git.clone(), ws.git_unreadable)
}

#[test]
fn every_failure_is_judged_as_git_failed_judges_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let left = tmp.path().join("left");
    let next = tmp.path().join("next");
    std::fs::create_dir(&next).expect("mkdir");
    // A clean detached HEAD stores the same value as an empty summary.
    let detached = GitSummary::default();
    let changed = GitSummary {
        branch: Some("main".into()),
        insertions: 1,
        ..GitSummary::default()
    };
    let errors = [
        GIT_TIMED_OUT.to_string(),
        "fatal: not a git repository".to_string(),
        format!("fatal: {GIT_TIMED_OUT}"),
        format!("{GIT_TIMED_OUT}: no such folder"),
        String::new(),
    ];
    for old in [None, Some(detached), Some(changed)] {
        for moved in [false, true] {
            for error in &errors {
                let case = format!("{old:?}, moved: {moved}, {error:?}");
                let timed_out = error == GIT_TIMED_OUT;
                let mut mgr = WorkspaceManager::new();
                let (id, pane) = mgr.create_workspace("w", left.clone());
                if let Some(old) = &old {
                    assert!(mgr.set_workspace_git(id, &left, old.clone()), "{case}");
                }
                let cwd = if moved { &next } else { &left };
                if moved {
                    assert!(mgr.set_pane_cwd(id, pane, next.clone()), "{case}");
                }
                let kept = old.clone().filter(|_| timed_out && !moved);
                let want = (kept, !timed_out);
                let redraw = want != state(&mgr, id);

                let before = mgr.revision();
                let got = readable_git(&mut mgr, id, cwd, Err(error.clone()));
                assert_eq!(got, None, "{case}");
                assert_eq!(state(&mgr, id), want, "{case}");
                assert_eq!(mgr.revision() > before, redraw, "{case}: redraw");

                let before = mgr.revision();
                readable_git(&mut mgr, id, cwd, Err(error.clone()));
                assert_eq!(mgr.revision(), before, "{case}: the same answer again");
            }
        }
    }
}

#[test]
fn an_answer_for_another_folder_or_an_ok_stores_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cwd = tmp.path().to_path_buf();
    let mut mgr = WorkspaceManager::new();
    let (id, _) = mgr.create_workspace("w", cwd.clone());
    let before = mgr.revision();
    let fresh = GitSummary::default();
    let got = readable_git(&mut mgr, id, &cwd, Ok(fresh.clone()));
    assert_eq!(got, Some(fresh));
    for error in [GIT_TIMED_OUT, "fatal: x"] {
        let elsewhere = cwd.join("left");
        readable_git(&mut mgr, id, &elsewhere, Err(error.to_string()));
        readable_git(&mut mgr, id + 1, &cwd, Err(error.to_string()));
    }
    assert_eq!(state(&mgr, id), (None, false));
    assert_eq!(mgr.revision(), before);
}
