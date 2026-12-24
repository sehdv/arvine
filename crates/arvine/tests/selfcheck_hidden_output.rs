//! Output of a pane that is not on screen does not redraw the window.

use std::path::PathBuf;

use arvine::gui::poll_dirty::{apply_events, drawn_panes, redraws};
use arvine_mux::osc::OscEvent;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

#[test]
fn only_a_drawn_pane_or_a_sidebar_change_redraws() {
    // (drawn, output, sidebar changed) -> redraw
    let table = [
        (false, false, false, false),
        (false, true, false, false),
        (true, false, false, false),
        (true, true, false, true),
        (false, false, true, true),
        (false, true, true, true),
        (true, false, true, true),
        (true, true, true, true),
    ];
    for (drawn, output, sidebar, want) in table {
        assert_eq!(
            redraws(drawn, output, sidebar),
            want,
            "drawn {drawn}, output {output}, sidebar {sidebar}"
        );
    }
}

#[test]
fn drawn_panes_follow_workspace_zoom_and_peek() {
    let mut m = WorkspaceManager::new();
    assert!(drawn_panes(&m, None, false).is_empty(), "no workspace");
    let (first, a) = m.create_workspace("first", PathBuf::from("."));
    let b = m
        .split_pane(first, a, SplitAxis::Horizontal)
        .expect("split");
    let (other, c) = m.create_workspace("other", PathBuf::from("."));
    m.select_workspace(first).expect("select");

    let sorted = |mut v: Vec<u64>| {
        v.sort();
        v
    };
    let both = sorted(vec![a, b]);
    // split_pane left b focused
    assert_eq!(sorted(drawn_panes(&m, None, false)), both);
    assert_eq!(drawn_panes(&m, Some(b), false), [b]);
    // a zoom that lost the focus, or names another workspace, is dropped by render
    assert_eq!(sorted(drawn_panes(&m, Some(a), false)), both);
    assert_eq!(sorted(drawn_panes(&m, Some(c), false)), both);
    assert!(drawn_panes(&m, None, true).is_empty(), "peek");
    assert!(drawn_panes(&m, Some(b), true).is_empty(), "peek, zoomed");

    m.select_workspace(other).expect("select");
    assert_eq!(drawn_panes(&m, None, false), [c]);
}

#[test]
fn events_report_a_change_only_when_the_sidebar_differs() {
    let mut m = WorkspaceManager::new();
    let (ws, pid) = m.create_workspace("w", PathBuf::from("."));
    let pane = m
        .workspace_mut(ws)
        .and_then(|w| w.panes.get_mut(&pid))
        .expect("pane");
    let title = |s: &str| OscEvent::Title(s.into());
    let notice = |s: &str| OscEvent::Notification {
        title: None,
        body: s.into(),
    };
    let mut cwds = Vec::new();
    let steps = [
        (vec![], false),
        (vec![title("build")], true),
        (vec![title("build")], false),
        (vec![title("claude")], true),
        (vec![notice("done")], true),
        (vec![notice("done")], false),
        (vec![notice("needs your permission")], true),
        // an unread question is not replaced by a later "done"
        (vec![notice("done")], false),
        (vec![OscEvent::Cwd("/tmp".into())], false),
    ];
    for (i, (events, want)) in steps.into_iter().enumerate() {
        assert_eq!(apply_events(ws, pane, events, &mut cwds), want, "step {i}");
    }
    assert_eq!(pane.title, "claude");
    assert_eq!(cwds, [(ws, pid, "/tmp".to_string())]);
}
