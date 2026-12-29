//! A click on the collapsed strip must reach its icon: hovering opens the
//! sidebar only after a rest. The timing table is in `gui/panels.rs`.

fn read(path: &str) -> String {
    let full = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{full}: {e}"));
    text.split_whitespace().collect()
}

fn production(path: &str) -> String {
    let text = read(path);
    text.split("modtests{")
        .next()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn the_mouse_handler_never_opens_the_sidebar_itself() {
    let root = read("src/gui/mod.rs");
    let from = root.find("letmutroot=div()").expect("root element");
    let to = root
        .find("this.drag_divider(ev,cx);")
        .expect("end of hover");
    let hover = &root[from..to];
    assert!(hover.contains("this.hover_sidebar(over,ev.pressed_button.is_some(),window,cx);"));
    assert!(
        !hover.contains("sidebar_hover="),
        "only hover_sidebar changes it"
    );
    assert!(!root.contains("sidebar_hover=true"));
}

#[test]
fn one_timer_of_300_ms_is_the_only_way_to_open() {
    let panels = production("src/gui/panels.rs");
    assert_eq!(panels.matches("sidebar_hover=true").count(), 1);
    assert_eq!(panels.matches("spawn_in(").count(), 1);
    assert_eq!(panels.matches("Duration::from_millis(300)").count(), 1);
    let at = |s: &str| panels.find(s).unwrap_or_else(|| panic!("missing {s}"));
    let fired = at("timer(HOVER_REST).await");
    let opened = at("sidebar_hover=true");
    assert!(fired < opened, "opens only after the rest");
    for check in ["window.is_window_hovered()", "this.may_hover_open()"] {
        assert!(panels[fired..opened].contains(check), "missing {check}");
    }
}

/// What the pure table cannot see: how the steps and the pointer are wired.
#[test]
fn drags_cancels_and_the_open_width_are_wired() {
    let panels = production("src/gui/panels.rs");
    for need in [
        "self.may_hover_open()&&(self.sidebar_hover||!held)",
        "letwaiting=self.sidebar_rest.is_some();",
        "HoverStep::Cancel=>self.sidebar_rest=None,",
        "this.sidebar_rest=None;",
    ] {
        assert!(panels.contains(need), "missing {need}");
    }
    let root = read("src/gui/mod.rs");
    for need in [
        "letedge=ifthis.sidebar_hover{SIDEBAR_W_PX}else{SIDEBAR_COMPACT_W_PX};",
        "letover=in_band&&(0.0..=edge).contains(&x);",
    ] {
        assert!(root.contains(need), "missing {need}");
    }
}

#[test]
fn nothing_opens_in_zen_pinned_or_under_an_overlay() {
    let panels = production("src/gui/panels.rs");
    let from = panels.find("fnmay_hover_open(").expect("may_hover_open");
    let body = &panels[from..from + panels[from..].find('}').expect("end")];
    for state in [
        "zen_mode",
        "show_sidebar",
        "show_view_settings",
        "show_menu",
        "show_palette",
        "dragging_opacity",
    ] {
        assert!(body.contains(&format!("!self.{state}")), "missing {state}");
    }
}

#[test]
fn a_press_on_the_strip_waits_again_from_its_release() {
    let panels = production("src/gui/panels.rs");
    let strip = &panels[panels.find("fnrender_compact_sidebar(").expect("strip")..];
    let outer = &strip[..strip.find("compact-sidebar-scroll").expect("list")];
    assert!(outer.contains(".capture_any_mouse_down("));
    assert!(outer.contains("this.sidebar_rest=None"));
    assert!(outer.contains(".capture_any_mouse_up("));
    assert!(outer.contains("this.hover_sidebar(true,false,window,cx)"));
}

#[test]
fn the_window_is_named_and_keeps_its_drawn_title_bar() {
    let root = read("src/gui/mod.rs");
    assert!(
        root.contains("TitlebarOptions{title:Some(\"Arvine\".into()),appears_transparent:true,")
    );
}
