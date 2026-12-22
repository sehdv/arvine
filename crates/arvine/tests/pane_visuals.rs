//! Source-reading checks for the pane visuals cleanup (edge to edge, no scrollbars, hover focus).

fn read(rel: &str) -> String {
    let path = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

fn between<'a>(src: &'a str, start: &str, end: &str) -> &'a str {
    let s = src
        .find(start)
        .unwrap_or_else(|| panic!("start marker not found: {start}"));
    let rest = &src[s..];
    let e = rest
        .find(end)
        .unwrap_or_else(|| panic!("end marker not found after start: {end}"));
    &rest[..e]
}

#[test]
fn canvas_has_no_padding_and_no_scrollbar() {
    let src = read("src/gui/mod.rs");
    let body = between(&src, ".id(\"canvas-scroll\")", ".child(canvas)");
    assert!(
        !body.contains(".p(Space::sm())"),
        "canvas must have no padding"
    );
    assert!(
        body.contains(".scrollbar_width(px(0.))"),
        "canvas must hide scrollbar"
    );
}

#[test]
fn pane_card_is_not_rounded() {
    let src = read("src/gui/mod.rs");
    let body = between(&src, ".border_color(border_color)", ".overflow_hidden()");
    assert!(!body.contains(".rounded("), "pane card must be square");
}

#[test]
fn pane_body_has_no_scrollbar() {
    let src = read("src/gui/mod.rs");
    let body = between(
        &src,
        "div().id((\"pane-scroll\", pid))",
        ".children(rendered_rows)",
    );
    assert!(
        body.contains(".scrollbar_width(px(0.))"),
        "pane body must hide scrollbar"
    );
}

#[test]
fn pty_sizes_use_named_chrome_constants() {
    let src = read("src/gui/mod.rs");
    let body = between(&src, "fn sync_pty_sizes", "fn render_split");
    assert!(
        !body.contains("38.0") && !body.contains("16.0"),
        "no magic chrome numbers"
    );
    assert!(body.contains("MENUBAR_PX") && body.contains("STATUS_BAR_PX"));
}

#[test]
fn mouse_move_uses_the_hover_rule() {
    assert!(read("src/gui/mouse.rs").contains("should_hover_focus("));
}

#[test]
fn divider_exposes_drag_state() {
    assert!(read("src/gui/resize.rs").contains("fn is_dragging"));
}

#[test]
fn canvas_scrolls_horizontally_only() {
    let src = read("src/gui/mod.rs");
    let body = between(&src, ".id(\"canvas-scroll\")", ".child(canvas)");
    assert!(
        body.contains(".overflow_x_scroll()"),
        "canvas must scroll horizontally"
    );
    assert!(
        !body.contains(".overflow_scroll()"),
        "canvas must not scroll vertically"
    );
}

#[test]
fn pane_card_has_no_tall_minimum() {
    assert!(
        !read("src/gui/mod.rs").contains("min_h(px(220.))"),
        "pane card must not force a tall minimum"
    );
}
