//! The top bar holds the tab row beside the drag area. A source check; the layout needs the app.

#[test]
fn the_tab_row_is_drawn_once_before_the_drag_area_and_not_in_it() {
    let src: String = include_str!("../src/gui/menu.rs")
        .split_whitespace()
        .collect();
    let (_, bar) = src.split_once("fnrender_menubar(").expect("render_menubar");
    let (bar, _) = bar
        .split_once("fnrender_menu_dropdown(")
        .expect("the function after it");

    let rows: Vec<_> = bar.match_indices("render_tabs(").collect();
    assert_eq!(rows.len(), 1, "one tab row");
    let (before, _) = bar
        .split_once(".window_control_area(WindowControlArea::Drag)")
        .expect("drag area");
    // The drag area's element is the last child opened before it takes that role.
    let area = before.rfind(".child(div()").expect("its element");
    assert!(rows[0].0 < area, "the tab row is in or after the drag area");
}
