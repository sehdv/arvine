//! The menu and the toolbar speak of panes, never of workspaces.

/// `menu.rs` without its tests and line comments.
fn menu() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gui/menu.rs");
    let src = std::fs::read_to_string(path).expect("menu.rs");
    src.split("#[cfg(test)]")
        .next()
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn no_text_in_the_menu_or_toolbar_says_workspace() {
    let src = menu();
    // Every other piece between quotes is a string literal.
    let said: Vec<&str> = src
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|text| text.to_lowercase().contains("workspace"))
        .collect();
    assert!(said.is_empty(), "{said:?}");
}

#[test]
fn the_menu_and_toolbar_name_panes() {
    let src = menu();
    for text in [
        "\"PANES\"",
        "\"New Pane\"",
        "\"Barn\"",
        "\"Previous Pane\"",
        "\"Next Pane\"",
        "this.cycle_pane(-1, window, cx)",
        "this.cycle_pane(1, window, cx)",
    ] {
        assert!(src.contains(text), "menu.rs misses {text}");
    }
    assert_eq!(src.matches("\"PANES\"").count(), 1, "one section of panes");
}

#[test]
fn the_toolbar_path_is_the_focused_panes_folder_and_branch() {
    let src = menu();
    assert!(src.contains("self.folder_git(&pane.cwd)"));
    for holder in ["w.name", "w.git", "w.worktree_branch"] {
        assert!(!src.contains(holder), "the path reads the holder: {holder}");
    }
}

#[test]
fn previous_and_next_go_through_the_rows_click() {
    let src = menu();
    let (_, step) = src.split_once("fn cycle_pane(").expect("cycle_pane");
    let step = step.split_once("fn run_menu_item(").expect("end").0;
    let dropped = step.find("drop(mgr)").expect("lock released");
    let shown = step
        .find("self.show_pane(ws, pane, window, cx)")
        .expect("click");
    assert!(dropped < shown, "show_pane locks the manager itself");
    assert!(!step.contains("focus_pane("), "a copy of the click");
}
