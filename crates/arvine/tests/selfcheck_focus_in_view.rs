//! The canvas brings the focused pane into view: the wiring the unit tests in
//! `gui/canvas.rs` cannot reach.

use std::path::PathBuf;

fn read(rel: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

#[test]
fn every_render_checks_the_focus_after_the_peek_has_settled() {
    let src = read("src/gui/mod.rs");
    let at = |needle: &str| src.find(needle).unwrap_or_else(|| panic!("{needle}"));
    let call = at("self.reveal_focus(active_ws.as_ref(), window);");
    // Zoom is reconciled and Code Peek has followed the workspace before the focus is read.
    assert!(at("zpid != ws.active_pane") < call);
    assert!(at("self.sync_pages();") < call);
    assert!(call < at(".id(\"canvas-scroll\")"));
}

#[test]
fn the_canvas_and_its_dots_share_one_scroll_handle() {
    let body = read("src/gui/mod.rs");
    assert!(body.contains(".track_scroll(&self.canvas_scroll.handle)"));
    let canvas = read("src/gui/canvas.rs");
    assert!(canvas.contains("let scroll: ScrollHandle = self.canvas_scroll.handle.clone();"));
}
