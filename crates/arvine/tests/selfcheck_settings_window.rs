//! The wiring of the settings window that a unit test cannot reach.

use std::fs;
use std::path::Path;

fn read(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/gui")
        .join(name);
    fs::read_to_string(path).expect("source is readable")
}

#[test]
fn every_way_of_opening_resets_the_page_and_search() {
    for name in [
        "mod.rs",
        "menu.rs",
        "settings_overlay.rs",
        "mouse.rs",
        "edits.rs",
    ] {
        let flips = read(name).matches("show_view_settings = !").count();
        // Only `toggle_view_settings` flips the flag.
        assert_eq!(flips, usize::from(name == "settings_overlay.rs"), "{name}");
    }
    for name in ["menu.rs", "settings_overlay.rs"] {
        assert!(read(name).contains(".toggle_view_settings(cx)"), "{name}");
    }
}

#[test]
fn every_control_is_drawn_and_calls_its_setter() {
    let src = read("settings_overlay.rs");
    let start = src.find("fn control(").expect("control");
    let end = src.find("fn opacity_control(").expect("opacity");
    let arms = &src[start..end];
    assert!(!arms.contains("_ =>"), "the match must stay exhaustive");
    let table = [
        ("Control::Theme", "set_appearance("),
        ("Control::Surface", "set_glass_mode("),
        ("Control::Opacity", "self.opacity_control("),
        ("Control::ReviewMode", "set_review_mode("),
        ("Control::AutoAdvance", "set_edit_prefs(!next, keep"),
        ("Control::KeepHistory", "set_edit_prefs(next, !keep"),
        ("Control::Keys", ".child(keys.clone())"),
    ];
    for (variant, call) in table {
        let arm = &arms[arms.find(variant).expect(variant)..];
        let next = arm[1..].find("Control::").map_or(arm.len(), |i| i + 1);
        assert!(arm[..next].contains(call), "{variant} must call {call}");
    }
    let slider = &src[end..src.find("fn render_view_settings_popover").expect("window")];
    for call in [
        "set_opacity_pct(pct, true",
        "set_opacity_pct(pct, false",
        "set_opacity_pct(preset, true",
    ] {
        assert!(slider.contains(call), "{call}");
    }
}

#[test]
fn the_window_takes_the_keys_before_the_terminal() {
    let src = read("mod.rs");
    let take = src
        .find("self.settings_key(ks, armed, cx)")
        .expect("routing");
    for later in [
        "self.write_active_pty(&[0x00])",
        "self.write_active_pty(&bytes)",
    ] {
        assert!(take < src.find(later).expect(later), "{later}");
    }
}

#[test]
fn a_click_inside_the_window_does_not_close_it() {
    let src = read("settings_overlay.rs");
    let window = &src[src.find("fn render_view_settings_popover").expect("window")..];
    let card = &window[window.find("let card = div()").expect("card")..];
    let card = &card[..card.find("view-settings-backdrop").expect("backdrop")];
    assert!(card.contains(".on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())"));
    for size in [
        ".w(px(760.))",
        ".h(px(520.))",
        ".max_w_full()",
        ".max_h_full()",
    ] {
        assert!(card.contains(size), "{size}");
    }
}

/// A half-typed rename or deny reason behind the window must not take the search's keys.
#[test]
fn nothing_behind_the_window_takes_its_keys() {
    let src = read("mod.rs");
    for handler in ["peek_key", "rename_key"] {
        let call = format!("!self.show_view_settings && self.{handler}(event, window, cx)");
        assert!(src.contains(&call), "{handler}");
    }
    // A pending approval and the palette sit above the window and keep their keys.
    for above in [
        "if self.approval_key(event, window, cx)",
        "self.handle_palette_key(event",
    ] {
        let at = src.find(above).expect(above);
        assert!(
            at < src.find("self.settings_key(").expect("routing"),
            "{above}"
        );
    }
}
