//! The focus scroll reads the focused pane where a frame painted it: the wiring the table
//! tests in `gui/canvas.rs` cannot reach.

use std::path::PathBuf;

fn read(rel: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

#[test]
fn every_pane_card_goes_through_the_probe() {
    let src = read("src/gui/mod.rs");
    let at = |needle: &str| src.find(needle).unwrap_or_else(|| panic!("{needle}"));
    let probe = at(".map(|pane| self.measured(pid, is_focused, pane))");
    // The whole card: after its border, header and body.
    assert!(at(".border_color(border_color)") < probe);
    assert!(at("self.render_pane_header(") < probe);
    assert!(at(".child(terminal)") < probe);
}

#[test]
fn positions_are_painted_ones_and_at_most_one_frame_old() {
    let src = read("src/gui/canvas.rs");
    let code = &src[..src.find("#[cfg(test)]").unwrap_or(src.len())];
    for gone in ["fn column(", "min_extent", "GAP_PX"] {
        assert!(
            !code.contains(gone),
            "{gone}: positions must not be calculated"
        );
    }
    // The offset of the frame that painted the pane converts it to the canvas.
    assert!(code.contains("b.origin.x - handle.bounds().origin.x - handle.offset().x"));
    // Read once per render, before any early return can keep an old one.
    let take = code.find("painted.take()");
    assert!(take.is_some() && take < code.find("let Some(ws) = ws.filter"));
}
