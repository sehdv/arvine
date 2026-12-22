//! Class check for the rename finding: every way a name enters the mux is cleaned the same way.
use arvine_mux::workspace::{WorkspaceManager, MAX_WORKSPACE_NAME_CHARS};

#[test]
fn create_workspace_cleans_name_and_pane_title() {
    let mut m = WorkspaceManager::new();
    for raw in ["\u{1b}[31mred\u{7}", "two\nlines", "c1\u{9b}31m", "\u{1b}"] {
        let (ws, pane) = m.create_workspace(raw, std::env::temp_dir());
        let w = m.workspace(ws).expect("workspace");
        assert!(!w.name.is_empty(), "empty name for {raw:?}");
        assert!(
            !w.name.chars().any(char::is_control),
            "name {raw:?} -> {:?}",
            w.name
        );
        let title = &w.panes[&pane].title;
        assert!(
            !title.chars().any(char::is_control),
            "title {raw:?} -> {title:?}"
        );
    }
}

#[test]
fn create_workspace_caps_long_names() {
    let mut m = WorkspaceManager::new();
    let (ws, _) = m.create_workspace("x".repeat(500), std::env::temp_dir());
    assert_eq!(
        m.workspace(ws).expect("workspace").name.chars().count(),
        MAX_WORKSPACE_NAME_CHARS
    );
}
