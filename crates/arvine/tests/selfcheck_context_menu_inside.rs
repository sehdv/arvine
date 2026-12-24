//! A pane's right-click menu stays inside the window. Source checks; the drawn place needs the app.

/// `render_context_menu` without whitespace.
fn menu() -> String {
    let path = format!("{}/src/gui/mouse.rs", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    let src: String = src.split_whitespace().collect();
    let (_, body) = src
        .split_once("fnrender_context_menu(")
        .expect("context menu");
    body.to_string()
}

#[test]
fn panel_is_anchored_at_the_pointer_and_snapped_with_a_margin() {
    let src = menu();
    assert!(src
        .contains("anchored().position(at).snap_to_window_with_margin(Space::xs()).child(panel)"));
    assert!(
        src.contains(".child(anchored()"),
        "the backdrop holds the anchored panel"
    );
}

#[test]
fn panel_places_itself_nowhere_else_and_writes_down_no_size() {
    let src = menu();
    for old in [".left(", ".top(", ".h(px(2", ".max_h(", ".w(px(1"] {
        assert!(!src.contains(old), "menu must not set {old}");
    }
}

#[test]
fn clicks_on_the_panel_stay_on_it_and_clicks_outside_close_the_menu() {
    let src = menu();
    for button in ["Left", "Right"] {
        let stop = format!(".on_mouse_down(MouseButton::{button},|_,_,cx|cx.stop_propagation())");
        assert!(src.contains(&stop), "panel needs the {button} stop");
        let close = format!(
            ".on_mouse_down(MouseButton::{button},cx.listener(move|this,_,_,cx|close(this,cx)),)"
        );
        assert!(src.contains(&close), "backdrop needs the {button} close");
    }
}
