//! The title bar keeps its sync and zen toggles (glass settings live in the bottom-bar View popover).
use std::path::Path;

#[test]
fn title_bar_has_sync_and_zen_buttons() {
    let src =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/menu.rs"))
            .expect("menu.rs is readable");
    // Once in the menu table, once in the title bar.
    for glyph in ["icons::SYNC,", "icons::ZEN,"] {
        assert!(
            src.matches(glyph).count() >= 2,
            "title bar lost its {glyph} button"
        );
    }
    assert!(
        !src.contains("tb-glass"),
        "glass toggle button should live in View settings, not the title bar"
    );
}
