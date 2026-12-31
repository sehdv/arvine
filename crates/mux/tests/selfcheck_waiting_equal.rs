//! When a notice came is not part of what a pane shows.

use std::time::Instant;

use arvine_mux::workspace::{NoticeKind, PaneState, WorkspaceManager};
use NoticeKind::{Finished, NeedsInput};

#[test]
fn panes_that_show_the_same_are_equal_whenever_their_notices_came() {
    let mut m = WorkspaceManager::new();
    let folder = std::env::current_dir().expect("folder");
    let (ws, id) = m.create_workspace("w", folder);
    let bare = m.workspace(ws).expect("tab").panes[&id].clone();
    let notified = |kind, body: &str| -> PaneState {
        let mut pane = bare.clone();
        let start = Instant::now();
        while Instant::now() == start {}
        pane.notify(None, body.into(), Some(kind));
        pane
    };
    for kind in [NeedsInput, Finished] {
        let (first, later) = (notified(kind, "q"), notified(kind, "q"));
        assert_eq!(first, later, "{kind:?}");
        let json = serde_json::to_string(&first).expect("json");
        let back: PaneState = serde_json::from_str(&json).expect("pane");
        assert_eq!(back, first, "{kind:?} after a round trip");
        // What the pane shows still counts.
        assert_ne!(first, bare, "{kind:?}");
        assert_ne!(first, notified(kind, "other"), "{kind:?}");
    }
    assert_ne!(notified(NeedsInput, "q"), notified(Finished, "q"));
}
