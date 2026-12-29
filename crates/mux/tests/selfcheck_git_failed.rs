//! A workspace tells apart "git not asked yet", "git cannot read this folder" and "state of the
//! folder it left".

use std::path::Path;

use arvine_mux::git::GitSummary;
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId, WorkspaceManager};

#[derive(Debug, Clone, Copy)]
enum Old {
    Nothing,
    Unreadable,
    CleanDetached,
    Changes,
}

#[derive(Debug, Clone, Copy)]
enum Answer {
    Same,
    Other,
    Unreadable,
    TimedOut,
}

fn summary(branch: &str) -> GitSummary {
    GitSummary {
        branch: Some(branch.to_string()),
        insertions: 1,
        ..GitSummary::default()
    }
}

fn state(mgr: &WorkspaceManager, id: WorkspaceId) -> (Option<GitSummary>, bool) {
    let ws = mgr.workspace(id).expect("workspace");
    (ws.git.clone(), ws.git_unreadable)
}

fn start(old: Old, cwd: &Path) -> (WorkspaceManager, WorkspaceId, PaneId) {
    let mut mgr = WorkspaceManager::new();
    let (id, pane) = mgr.create_workspace("w", cwd.to_path_buf());
    match old {
        Old::Nothing => {}
        Old::Unreadable => assert!(mgr.git_failed(id, cwd, false)),
        Old::CleanDetached => assert!(mgr.set_workspace_git(id, cwd, GitSummary::default())),
        Old::Changes => assert!(mgr.set_workspace_git(id, cwd, summary("main"))),
    }
    (mgr, id, pane)
}

fn send(
    mgr: &mut WorkspaceManager,
    id: WorkspaceId,
    cwd: &Path,
    answer: Answer,
    same: &GitSummary,
) -> bool {
    match answer {
        Answer::Same => mgr.set_workspace_git(id, cwd, same.clone()),
        Answer::Other => mgr.set_workspace_git(id, cwd, summary("other")),
        Answer::Unreadable => mgr.git_failed(id, cwd, false),
        Answer::TimedOut => mgr.git_failed(id, cwd, true),
    }
}

#[test]
fn every_answer_changes_the_state_and_redraws_exactly_when_it_must() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let next = tmp.path().join("next");
    std::fs::create_dir(&next).expect("mkdir");
    let olds = [
        Old::Nothing,
        Old::Unreadable,
        Old::CleanDetached,
        Old::Changes,
    ];
    let answers = [
        Answer::Same,
        Answer::Other,
        Answer::Unreadable,
        Answer::TimedOut,
    ];
    for old in olds {
        for answer in answers {
            for moved in [false, true] {
                let case = format!("{old:?}, {answer:?}, moved: {moved}");
                let (mut mgr, id, pane) = start(old, tmp.path());
                let (git, unreadable) = state(&mgr, id);
                let same = git.clone().unwrap_or_default();
                let mut cwd = tmp.path();
                let mut was_unreadable = unreadable;
                if moved {
                    assert!(mgr.set_pane_cwd(id, pane, next.clone()), "{case}");
                    cwd = &next;
                    was_unreadable = false;
                    assert_eq!(state(&mgr, id), (git.clone(), false), "{case}: on the move");

                    // Nothing that answers for the folder left behind is taken.
                    let before = mgr.revision();
                    for late in answers {
                        assert!(!send(&mut mgr, id, tmp.path(), late, &same), "{case}");
                    }
                    assert_eq!(state(&mgr, id), (git.clone(), false), "{case}: late");
                    assert_eq!(mgr.revision(), before, "{case}: late");
                }

                let want = match answer {
                    Answer::Same => (Some(same.clone()), false),
                    Answer::Other => (Some(summary("other")), false),
                    Answer::Unreadable => (None, true),
                    Answer::TimedOut => (git.clone().filter(|_| !moved), was_unreadable),
                };
                let changed = want != (git.clone(), was_unreadable);

                let before = mgr.revision();
                assert_eq!(send(&mut mgr, id, cwd, answer, &same), changed, "{case}");
                assert_eq!(state(&mgr, id), want, "{case}");
                assert_eq!(mgr.revision() > before, changed, "{case}: redraw");

                // The same answer again, then a time-out, say nothing new.
                let before = mgr.revision();
                assert!(!send(&mut mgr, id, cwd, answer, &same), "{case}: twice");
                assert!(!mgr.git_failed(id, cwd, true), "{case}: time-out after");
                assert_eq!(state(&mgr, id), want, "{case}: after");
                assert_eq!(mgr.revision(), before, "{case}: after");
            }
        }
    }
}

#[test]
fn an_unknown_workspace_takes_no_failure() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut mgr, id, _) = start(Old::Changes, tmp.path());
    let before = mgr.revision();
    for timed_out in [false, true] {
        assert!(!mgr.git_failed(id + 1, tmp.path(), timed_out));
    }
    assert_eq!(mgr.revision(), before);
}

#[test]
fn neither_new_field_is_listed_or_saved_and_old_data_loads() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for old in [Old::Unreadable, Old::Changes] {
        let (mgr, id, _) = start(old, tmp.path());
        let listed = serde_json::to_string(&mgr.workspaces()).expect("list");
        let saved = serde_json::to_string(&mgr).expect("save");
        for text in [&listed, &saved] {
            assert!(!text.contains("git_unreadable"), "{text}");
            assert!(!text.contains("git_cwd"), "{text}");
        }
        let loaded: WorkspaceManager = serde_json::from_str(&saved).expect("load");
        assert_eq!(state(&loaded, id), (state(&mgr, id).0, false), "{old:?}");
    }
}

#[test]
fn only_a_change_of_folder_resets_the_mark_and_going_back_keeps_the_state() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let next = tmp.path().join("next");
    std::fs::create_dir(&next).expect("mkdir");
    let (mut mgr, id, first) = start(Old::Unreadable, tmp.path());

    // A second pane in the same folder: splitting, focusing and closing change no folder.
    let twin = mgr
        .split_pane(id, first, SplitAxis::Horizontal)
        .expect("split");
    mgr.focus_pane(id, first).expect("focus");
    mgr.focus_pane(id, twin).expect("focus");
    mgr.close_pane(id, twin).expect("close");
    assert_eq!(state(&mgr, id), (None, true));
    assert!(mgr.set_pane_cwd(id, first, next.clone()));
    assert_eq!(state(&mgr, id), (None, false));

    // Away and back before git answers: the state is still the one of this folder.
    assert!(mgr.set_workspace_git(id, &next, summary("main")));
    for cwd in [tmp.path(), next.as_path()] {
        assert!(mgr.set_pane_cwd(id, first, cwd.to_path_buf()));
    }
    assert!(!mgr.git_failed(id, &next, true));
    assert_eq!(state(&mgr, id), (Some(summary("main")), false));
}
