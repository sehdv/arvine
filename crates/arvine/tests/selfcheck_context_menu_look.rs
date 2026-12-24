//! Spacing and corners of a pane's right-click menu. Source checks; the drawn look needs the app.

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

fn between<'a>(src: &'a str, start: &str, end: &str) -> &'a str {
    let (_, rest) = src.split_once(start).expect("start marker");
    rest.split_once(end).expect("end marker").0
}

#[test]
fn panel_is_at_least_180_wide_with_even_padding_and_the_middle_radius() {
    let src = menu();
    let panel = between(&src, "letmutpanel=div()", "foreinmenu_entries(");
    for want in [
        ".min_w(px(180.))",
        ".p(Space::xs())",
        ".rounded(Radius::md())",
    ] {
        assert!(panel.contains(want), "panel needs {want}");
    }
    for old in [".w(px(", ".py(", ".px("] {
        assert!(!panel.contains(old), "panel must not set {old}");
    }
}

#[test]
fn rows_are_inset_rounded_boxes() {
    let src = menu();
    let row = between(&src, "letmutrow=div()", ".child(e.label)");
    for want in [".px(px(10.))", ".py(px(6.))", ".rounded(Radius::sm())"] {
        assert!(row.contains(want), "row needs {want}");
    }
    for old in [".mx(", ".w("] {
        assert!(!row.contains(old), "row must not set {old}");
    }
}

#[test]
fn dividers_stay_full_width_and_hover_keeps_its_colour() {
    let src = menu();
    assert!(src.contains("div().my(Space::xs()).h(px(1.)).bg(t.border())"));
    assert!(src.contains(".hover(|s|s.bg(t.bg_card_active()))"));
}
