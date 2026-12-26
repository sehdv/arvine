//! Scrolling a terminal, by wheel or by key, ends the selection.

use std::path::Path;

fn squash(s: &str) -> String {
    s.split_whitespace().collect()
}

#[test]
fn every_scroll_path_ends_the_selection_before_the_repaint() {
    let paths = [
        (
            include_str!("../src/gui/mod.rs"),
            "fn scroll_active_pty(",
            "fn copy_active_buffer(",
        ),
        (
            include_str!("../src/gui/mouse.rs"),
            "fn wheel_pane(",
            "fn pos_at(",
        ),
    ];
    for (source, from, to) in paths {
        let source = squash(source);
        let body = source
            .split_once(&squash(from))
            .and_then(|(_, rest)| rest.split_once(&squash(to)))
            .map_or("", |(body, _)| body);
        let up = body.find("session.scroll_up(");
        let down = body.find("session.scroll_down(");
        let ends = body.rfind("self.mouse.selection=None;");
        let repaint = body.rfind("cx.notify();");
        assert!(up.is_some() && down.is_some(), "{from} no longer scrolls");
        assert!(ends > up.max(down), "{from} keeps the selection");
        assert!(ends < repaint, "{from} repaints with the selection");
    }
}

/// Scroll calls in every source file under `dir`, as (file name, count).
fn scroll_calls(dir: &Path, found: &mut Vec<(String, usize)>) {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for path in entries.map(|e| e.path()) {
        if path.is_dir() {
            scroll_calls(&path, found);
            continue;
        }
        let source = squash(&std::fs::read_to_string(&path).unwrap_or_default());
        let count = source.matches(".scroll_up(").count() + source.matches(".scroll_down(").count();
        if count > 0 {
            let name = path.file_name().unwrap_or_default();
            found.push((name.to_string_lossy().into_owned(), count));
        }
    }
}

#[test]
fn no_other_place_scrolls_a_terminal() {
    let mut found = Vec::new();
    scroll_calls(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui"),
        &mut found,
    );
    found.sort();
    // A new scroll call must end the selection too, and be checked above.
    assert_eq!(
        found,
        [("mod.rs".to_string(), 2), ("mouse.rs".to_string(), 2)]
    );
}

#[test]
fn palette_scroll_to_bottom_goes_through_the_key_scroll() {
    let source = squash(include_str!("../src/gui/mod.rs"));
    let arm = source
        .split_once("PaletteAction::ScrollBottom=>")
        .and_then(|(_, rest)| rest.split_once("PaletteAction::FocusWorkspace("))
        .map_or("", |(arm, _)| arm);
    assert_eq!(arm, "self.scroll_active_pty(false,usize::MAX,cx),");
}
