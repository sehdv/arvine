//! The main menu keeps the spacing, corners and heading case of the prototype.

/// menu.rs without its unit tests and without any whitespace.
fn menu() -> String {
    let src = include_str!("../src/gui/menu.rs");
    let code = src.split("#[cfg(test)]").next().unwrap_or(src);
    code.split_whitespace().collect()
}

#[test]
fn rows_have_the_prototype_padding_and_corners() {
    let menu = menu();
    let row = menu
        .split_once("fnrender_menu_dropdown(")
        .and_then(|(_, rest)| rest.split_once(".id(label)"))
        .and_then(|(_, rest)| rest.split_once(".flex()"))
        .map(|(row, _)| row)
        .expect("the menu row");
    assert_eq!(
        row,
        ".relative().px(Space::sm()).py(px(6.)).rounded(Radius::md())"
    );
}

#[test]
fn panel_starts_at_44_px_and_scrolls_inside_the_window() {
    let menu = menu();
    for part in [
        "constMENU_TOP:f32=44.;",
        ".top(px(MENU_TOP))",
        "(viewport_h-MENU_TOP-8.).max(0.)",
        ".max_h(px(menu_max_height(",
        ".overflow_y_scroll()",
    ] {
        assert!(menu.contains(part), "menu.rs misses {part}");
    }
}

#[test]
fn section_headings_are_in_sentence_case() {
    let menu = menu();
    for heading in ["Workspace", "Panes", "View", "App"] {
        assert!(menu.contains(&format!("(\"{heading}\",&[")), "{heading}");
        let capitals = heading.to_uppercase();
        assert!(!menu.contains(&format!("\"{capitals}\"")), "{capitals}");
    }
}
