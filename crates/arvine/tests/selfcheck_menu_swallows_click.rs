//! An open menu takes the mouse for itself. Source checks; the pointer needs the app.

/// The code of `function` in `file` up to the end of its layer, without whitespace.
fn body(file: &str, function: &str) -> String {
    let path = format!("{}/src/gui/{file}", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    let src: String = src.split_whitespace().collect();
    let (_, rest) = src.split_once(&format!("fn{function}(")).expect(function);
    let (body, _) = rest.split_once(".into_any_element()").expect(function);
    body.to_string()
}

/// The full-window layer behind each menu, from its start to the menu it holds.
fn layers() -> [(&'static str, String); 2] {
    let app = body("menu.rs", "render_menu_dropdown");
    let right = body("mouse.rs", "render_context_menu");
    let layer = |src: &str, child: &str| {
        let (_, rest) = src.rsplit_once("div().absolute()").expect("layer");
        rest.split_once(child).expect("layer child").0.to_string()
    };
    [
        ("app menu", layer(&app, ".child(panel)")),
        ("right-click menu", layer(&right, ".child(anchored()")),
    ]
}

#[test]
fn both_layers_cover_the_window_and_block_what_is_below() {
    for (name, layer) in layers() {
        for part in [".size_full()", ".occlude()"] {
            assert!(layer.contains(part), "{name} layer misses {part}");
        }
    }
}

#[test]
fn a_left_or_right_press_outside_closes_either_menu() {
    for (name, layer) in layers() {
        for button in ["Left", "Right"] {
            let press = format!(".on_mouse_down(MouseButton::{button},cx.listener(");
            assert!(layer.contains(&press), "{name} ignores a {button} press");
        }
    }
}

#[test]
fn rows_of_both_menus_have_an_id_so_they_light_up() {
    let app = body("menu.rs", "render_menu_dropdown");
    assert!(app.contains("div().id(label)"), "app menu row has no id");
    let right = body("mouse.rs", "render_context_menu");
    assert!(
        right.contains("letmutrow=div().id(e.label)"),
        "right-click row has no id"
    );
}

#[test]
fn only_an_enabled_right_click_row_lights_up() {
    let right = body("mouse.rs", "render_context_menu");
    assert_eq!(right.matches(".hover(").count(), 1);
    let (_, enabled) = right.split_once("ife.enabled{row=row").expect("enabled");
    assert!(enabled.contains(".hover(|s|s.bg(t.bg_card_active()))"));
}

#[test]
fn right_click_menu_has_13_px_text_and_the_prototype_border() {
    let right = body("mouse.rs", "render_context_menu");
    assert!(right.contains(".text_size(px(13.))"));
    assert!(!right.contains(".text_xs()"));
    assert!(right.contains(".border_1().border_color(t.border())"));
    assert!(!right.contains("border_focus"));
}

#[test]
fn an_outside_press_on_the_app_menu_layer_runs_the_close() {
    let app = body("menu.rs", "render_menu_dropdown");
    let (_, close) = app.rsplit_once("letclose=").expect("close");
    let (close, layer) = close.split_once("div().absolute()").expect("layer");
    assert!(close.contains("menu_after(this.show_menu,MenuEvent::OutsideClick);cx.notify();"));
    for button in ["Left", "Right"] {
        let press = format!(".on_mouse_down(MouseButton::{button},cx.listener(close))");
        assert!(layer.contains(&press), "{button} does not close");
    }
}

#[test]
fn the_review_flyout_stays_in_front_of_the_app_menu_layer() {
    let src = include_str!("../src/gui/menu.rs");
    let src: String = src.split_whitespace().collect();
    let (_, flyout) = src
        .split_once(r#".id("menu-review-flyout")"#)
        .expect("flyout");
    let (flyout, _) = flyout.split_once("beside_row(flyout)").expect("placed");
    assert!(flyout.starts_with(".occlude()"));
    assert!(
        src.contains(".child(gpui::deferred("),
        "drawn last, so in front"
    );
}
