//! Notice kinds: classification of unlabelled text and the unread NeedsInput rule.

use std::path::PathBuf;

use arvine_mux::workspace::{NoticeKind, Notification, PaneId, WorkspaceId, WorkspaceManager};
use NoticeKind::{Finished, NeedsInput};

fn kind_of(m: &WorkspaceManager, ws: WorkspaceId, pane: PaneId) -> Option<NoticeKind> {
    let pane = &m.workspace(ws).expect("ws").panes[&pane];
    pane.notification.as_ref().map(|n| n.kind)
}

#[test]
fn unlabelled_text_is_classified() {
    let cases = [
        (None, "Claude needs your permission to use Bash", NeedsInput),
        (None, "Claude is waiting for your input", NeedsInput),
        (None, "Waiting for input", NeedsInput),
        (Some("Codex"), "Approve this command?", NeedsInput),
        (Some("Needs your attention"), "", NeedsInput),
        (Some("could not start"), "program not found", NeedsInput),
        (Some("could not detach"), "no such pane", NeedsInput),
        (
            Some("review"),
            "Review #1: 2 file(s) await approval",
            Finished,
        ),
        (None, "Build finished", Finished),
    ];
    for (title, body, want) in cases {
        let mut m = WorkspaceManager::new();
        let (ws, p) = m.create_workspace("w", PathBuf::from("."));
        m.notify_pane(ws, p, title.map(String::from), body.into())
            .expect("notify");
        assert_eq!(kind_of(&m, ws, p), Some(want), "{title:?} {body}");
    }
}

#[test]
fn stated_kind_beats_the_text() {
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    m.notify_pane_as(ws, p, None, "permission".into(), Some(Finished))
        .expect("notify");
    assert_eq!(kind_of(&m, ws, p), Some(Finished));
}

#[test]
fn finished_never_replaces_an_unread_needs_input() {
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    m.notify_pane_as(ws, p, None, "question".into(), Some(NeedsInput))
        .expect("notify");
    m.notify_pane(ws, p, None, "done".into()).expect("notify");
    let body = |m: &WorkspaceManager| {
        let n = m.workspace(ws).expect("ws").panes[&p].notification.clone();
        n.map(|n| n.body)
    };
    assert_eq!(body(&m).as_deref(), Some("question"));
    m.focus_pane(ws, p).expect("focus");
    m.notify_pane(ws, p, None, "done".into()).expect("notify");
    assert_eq!(body(&m).as_deref(), Some("done"));
}

#[test]
fn a_notice_without_kind_loads_as_finished() {
    let n: Notification = serde_json::from_str(r#"{"title":null,"body":"x"}"#).expect("json");
    assert_eq!(n.kind, Finished);
}

#[test]
fn user_input_clears_only_that_panes_notice() {
    let mut m = WorkspaceManager::new();
    let (ws, a) = m.create_workspace("w", PathBuf::from("."));
    let b = m
        .split_pane(ws, a, arvine_mux::workspace::SplitAxis::Horizontal)
        .expect("split");
    for pane in [a, b] {
        m.notify_pane_as(ws, pane, None, "?".into(), Some(NeedsInput))
            .expect("notify");
    }
    let before = m.revision();
    m.clear_notice(ws, a);
    assert_eq!(kind_of(&m, ws, a), None);
    assert_eq!(kind_of(&m, ws, b), Some(NeedsInput));
    assert!(m.revision() > before, "the ring must redraw");
    let cleared = m.revision();
    m.clear_notice(ws, a);
    m.clear_notice(ws + 99, a);
    assert_eq!(
        m.revision(),
        cleared,
        "typing without a notice costs nothing"
    );
}

#[test]
fn showing_a_workspace_clears_all_its_notices() {
    let mut m = WorkspaceManager::new();
    let (ws, a) = m.create_workspace("w", PathBuf::from("."));
    let b = m
        .split_pane(ws, a, arvine_mux::workspace::SplitAxis::Horizontal)
        .expect("split");
    let (other, c) = m.create_workspace("x", PathBuf::from("."));
    let raise = |m: &mut WorkspaceManager| {
        for (w, p) in [(ws, a), (ws, b), (other, c)] {
            m.notify_pane_as(w, p, None, "?".into(), Some(NeedsInput))
                .expect("notify");
        }
    };
    raise(&mut m);
    m.select_workspace(ws).expect("select");
    assert_eq!((kind_of(&m, ws, a), kind_of(&m, ws, b)), (None, None));
    assert_eq!(kind_of(&m, other, c), Some(NeedsInput));

    // Focusing a pane in another workspace shows that whole workspace.
    m.select_workspace(other).expect("select");
    raise(&mut m);
    m.focus_pane(ws, a).expect("focus");
    assert_eq!((kind_of(&m, ws, a), kind_of(&m, ws, b)), (None, None));

    // Focusing inside the shown workspace clears only that pane.
    raise(&mut m);
    m.focus_pane(ws, a).expect("focus");
    assert_eq!(kind_of(&m, ws, b), Some(NeedsInput));
}
