//! The focused pane stays in view and a click brings it there: the wiring the table tests in
//! `gui/canvas.rs` cannot reach.

use std::path::PathBuf;

/// The production code of the canvas without any whitespace.
fn canvas() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/gui/canvas.rs");
    let src = std::fs::read_to_string(path).unwrap();
    let code = &src[..src.find("#[cfg(test)]").unwrap_or(src.len())];
    code.split_whitespace().collect()
}

#[test]
fn a_press_never_scrolls_and_a_click_asks_for_the_focused_pane_only() {
    let code = canvas();
    assert!(code.contains("lethovered=hovered.or(pressed.map(|(id,_)|id));"));
    assert!(code.contains("clicked.take()==Some(ws.active_pane){self.reveal_again();}"));
    assert!(code.contains("pub(super)fnreveal_again(&mutself)"));
}

#[test]
fn a_frame_is_asked_for_only_when_a_render_can_read_it() {
    let code = canvas();
    // The probe and the render agree on what a change of sizes is.
    assert!(code.contains("letchanged=!dragging&&last.get().is_some_and(|f|now.resized(f));"));
    assert!(code.contains("if!now.resized(last){"));
    assert!(code.contains("ifchanged&&now.view>0.0{window.request_animation_frame();}"));
    assert!(code.contains("id==ws.active_pane&&f.view>0.0"));
}

#[test]
fn a_divider_drag_holds_the_scroll_until_its_release() {
    let code = canvas();
    assert!(code.contains("ifletSome(now)=painted.filter(|_|!self.is_dragging()){"));
    assert!(code.contains("ifdragging{window.refresh();}"));
}

#[test]
fn nothing_is_compared_across_a_focus_move_or_code_peek() {
    let code = canvas();
    assert_eq!(
        code.matches("self.canvas_scroll.last.set(None);").count(),
        2
    );
}
