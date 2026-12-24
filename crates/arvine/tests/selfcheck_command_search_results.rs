//! Command search shows every match and keeps the selected row in view.
//! Source checks: the window code has no headless harness here.

use std::path::Path;

fn between(file: &str, from: &str, to: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {file}: {e}"));
    let start = src
        .find(from)
        .unwrap_or_else(|| panic!("{file}: no {from}"));
    let len = src[start..]
        .find(to)
        .unwrap_or_else(|| panic!("{file}: no {to} after {from}"));
    src[start..start + len].to_string()
}

fn keys() -> String {
    between(
        "src/gui/mod.rs",
        "fn handle_palette_key(",
        "fn handle_key_down(",
    )
}

fn overlay() -> String {
    between(
        "src/gui/panels.rs",
        "fn render_palette_overlay(",
        "fn render_barn_drawer(",
    )
}

#[test]
fn no_cap_is_left_in_the_overlay_down_or_enter() {
    for (name, body) in [("overlay", overlay()), ("keys", keys())] {
        for cap in ["MAX_VISIBLE", ".take(", ".truncate(", "[..12]"] {
            assert!(!body.contains(cap), "{name} still caps the matches: {cap}");
        }
    }
}

#[test]
fn every_selection_change_scrolls_the_list() {
    let keys = keys();
    let toggle = between("src/gui/mod.rs", "fn toggle_palette(", "cx.notify()");
    let arm = |from: &str, to: &str| {
        let start = keys.find(from).unwrap_or_else(|| panic!("no {from}"));
        let len = keys[start..].find(to).unwrap_or(keys.len() - start);
        keys[start..start + len].to_string()
    };
    for (name, body, call) in [
        ("up", arm("\"up\" =>", "\"down\" =>"), "saturating_sub(1)"),
        ("down", arm("\"down\" =>", "\"backspace\" =>"), ".min("),
        ("backspace", arm("\"backspace\" =>", "\"enter\" =>"), "(0)"),
        ("typing", arm("push_str(ch)", "lower == \"space\""), "(0)"),
        (
            "space",
            arm("lower == \"space\"", "fn handle_key_down("),
            "(0)",
        ),
        ("open", toggle, "(0)"),
    ] {
        assert!(
            body.contains("self.select_palette(") && body.contains(call),
            "{name} must select through the scrolling helper:\n{body}"
        );
    }
    let helper = between("src/gui/mod.rs", "fn select_palette(", "\n    }");
    assert!(helper.contains("self.palette_selected = row;"));
    assert!(helper.contains("self.palette_scroll.scroll_to_item(row);"));
    assert!(
        !keys.contains("palette_selected ="),
        "a selection set past the helper would not scroll"
    );
}

#[test]
fn drawing_tracks_the_list_without_scrolling_it() {
    let overlay = overlay();
    assert!(overlay.contains(".track_scroll(&self.palette_scroll)"));
    for call in ["scroll_to", "select_palette(", "set_offset"] {
        assert!(!overlay.contains(call), "drawing must not scroll: {call}");
    }
    // One direct child per match, so child index = match index.
    assert!(overlay.contains(".children(matches.into_iter().enumerate()"));
}

/// A cap under another name or a bigger number would pass a list of known spellings.
#[test]
fn overlay_down_and_enter_each_use_the_whole_match_list() {
    let keys = keys();
    assert!(overlay().contains("let matches: Vec<_> = filtered.into_iter().cloned().collect();"));
    assert!(keys.contains("let visible_len = filter_palette(&all, &self.palette_query).len();"));
    assert!(keys.contains("let max_idx = visible_len.saturating_sub(1);"));
    assert!(keys.contains("let matches = filter_palette(&all, &self.palette_query);"));
}

/// An extra scroll on some other key or on a redraw would undo the mouse wheel.
#[test]
fn nothing_else_scrolls_the_list() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/mod.rs");
    let src = std::fs::read_to_string(path).expect("read mod.rs");
    assert_eq!(
        src.matches("self.select_palette(").count(),
        6,
        "open and five keys"
    );
    assert_eq!(
        src.matches("palette_scroll.scroll").count(),
        1,
        "only the helper"
    );
}
