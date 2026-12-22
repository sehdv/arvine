//! Inspector: names reaching the mux over IPC or CLI must be as clean as the GUI editor makes
//! them. `NameEdit::push` drops control chars, but `rename_workspace` and
//! `clean_workspace_name` keep ESC, newlines and other C0/C1 codes, which then reach `arvine ls`
//! and the sidebar.
use arvine_mux::workspace::{clean_workspace_name, WorkspaceManager};

const DIRTY: [&str; 6] = [
    "\u{1b}[31mred",
    "two\nlines",
    "tab\there",
    "bell\u{7}",
    "cr\rover",
    "c1\u{9b}31m",
];

#[test]
fn clean_workspace_name_drops_every_control_char() {
    for raw in DIRTY {
        if let Some(name) = clean_workspace_name(raw) {
            assert!(
                !name.chars().any(char::is_control),
                "control char kept for {raw:?}: {name:?}"
            );
        }
    }
    assert_eq!(clean_workspace_name("\u{1b}\n\t"), None);
}

#[test]
fn rename_workspace_never_stores_a_control_char() {
    let mut m = WorkspaceManager::new();
    let (ws, _) = m.create_workspace("old", std::env::temp_dir());
    for raw in DIRTY {
        let _ = m.rename_workspace(ws, raw);
        let name = &m.workspace(ws).expect("workspace").name;
        assert!(
            !name.chars().any(char::is_control),
            "control char stored for {raw:?}: {name:?}"
        );
    }
}
