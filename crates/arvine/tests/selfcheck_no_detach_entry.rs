//! The terminal right-click menu offers no way to make a new workspace.

use arvine::context_menu::{menu_entries, MenuAction};
use MenuAction::{ClearSelection, ClosePane, Copy, Paste, SelectAll, SplitDown, SplitRight};

#[test]
fn the_menu_is_exactly_these_entries() {
    for sel in [false, true] {
        let got: Vec<_> = menu_entries(sel)
            .iter()
            .map(|e| (e.action, e.label, e.enabled, e.divider))
            .collect();
        assert_eq!(
            got,
            [
                (Copy, "Copy", sel, false),
                (Paste, "Paste", true, false),
                (SelectAll, "Select All", true, false),
                (ClearSelection, "Clear Selection", sel, false),
                (SplitRight, "Split Right", true, true),
                (SplitDown, "Split Down", true, false),
                (ClosePane, "Close Pane", true, false),
            ],
            "selection: {sel}"
        );
    }
}

#[test]
fn no_entry_speaks_of_workspaces_or_detaching() {
    for sel in [false, true] {
        for e in menu_entries(sel) {
            let text = format!("{:?} {}", e.action, e.label).to_lowercase();
            assert!(
                !text.contains("workspace") && !text.contains("detach"),
                "{text}"
            );
        }
    }
}
