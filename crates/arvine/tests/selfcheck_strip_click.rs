//! Tabs in the top bar replaced the sidebar, whose strip opened on hover. What is left to check
//! here: nothing of it stays behind, and the window keeps its drawn title bar.

fn read(path: &str) -> String {
    let full = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"));
    text.split_whitespace().collect()
}

#[test]
fn nothing_of_the_sidebar_is_left() {
    for file in ["mod.rs", "panels.rs", "menu.rs"] {
        let text = read(&format!("src/gui/{file}"));
        for gone in [
            "sidebar_hover",
            "sidebar_rest",
            "show_sidebar",
            "SIDEBAR_W_PX",
            "SIDEBAR_COMPACT_W_PX",
            "render_sidebar(",
            "render_compact_sidebar(",
        ] {
            assert!(!text.contains(gone), "{file}: {gone}");
        }
    }
}

#[test]
fn the_window_is_named_and_keeps_its_drawn_title_bar() {
    let root = read("src/gui/mod.rs");
    assert!(
        root.contains("TitlebarOptions{title:Some(\"Arvine\".into()),appears_transparent:true,")
    );
}
