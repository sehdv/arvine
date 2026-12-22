//! Inspector regression tests for glass theme prefs, View Settings popover,
//! opacity slider mouse capture, hover-expand sidebar, and sidebar scroll layout.

use arvine::theme::{
    load_ui_prefs, save_ui_prefs, GlassStyle, Theme, UiPrefs, DEFAULT_OPACITY_PCT,
};
use arvine_mux::review::ReviewMode;
use gpui::WindowBackgroundAppearance;
use tempfile::tempdir;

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
fn ui_prefs_backwards_compatible_with_legacy_json_and_clamps_opacity() {
    let dir = tempdir().unwrap();

    // Legacy ui.json containing only `frosted` must load cleanly with defaults for new fields.
    std::fs::write(dir.path().join("ui.json"), r#"{"frosted": true}"#).unwrap();
    let loaded = load_ui_prefs(dir.path());
    assert_eq!(
        loaded,
        UiPrefs {
            frosted: true,
            opacity_pct: DEFAULT_OPACITY_PCT,
            glass_style: GlassStyle::FrostedLiquid,
            review_mode: ReviewMode::No,
            ..UiPrefs::default()
        }
    );

    // Out-of-range opacity_pct in ui.json must be clamped by Theme::from_prefs and to_prefs,
    // and alpha calculations must never overflow for any u8 opacity_pct (0..=255).
    for raw_pct in [0u8, 1, 36, 50, 100, 150, 255] {
        let prefs = UiPrefs {
            frosted: true,
            opacity_pct: raw_pct,
            glass_style: GlassStyle::Liquid,
            review_mode: ReviewMode::Heavy,
            ..UiPrefs::default()
        };
        let theme = Theme::from_prefs(prefs);
        assert!(theme.opacity_pct <= 100);
        assert_eq!(
            theme.to_prefs(),
            UiPrefs {
                opacity_pct: raw_pct.min(100),
                ..prefs
            }
        );
        assert_eq!(
            theme.window_background(),
            WindowBackgroundAppearance::LiquidGlass
        );
        // Also exercise direct struct construction with unclamped u8 values.
        let direct = Theme {
            frosted: true,
            opacity_pct: raw_pct,
            glass_style: GlassStyle::FrostedLiquid,
            ..Theme::from_frosted(true)
        };
        assert_eq!(
            direct.window_background(),
            WindowBackgroundAppearance::FrostedLiquidGlass
        );
        let _ = direct.bg_base_alpha();
        let _ = direct.bg_sidebar_alpha();
        let _ = direct.bg_pane_alpha();
        let _ = direct.bg_menubar();
        let _ = direct.bg_panel();
        let _ = direct.bg_header();
        let _ = direct.bg_card();
        let _ = direct.bg_card_active();
    }

    // Round-trip save and load for Solid + Liquid style preservation.
    let solid_liquid = UiPrefs {
        frosted: false,
        opacity_pct: 80,
        glass_style: GlassStyle::Liquid,
        ..UiPrefs::default()
    };
    save_ui_prefs(dir.path(), &solid_liquid).unwrap();
    assert_eq!(load_ui_prefs(dir.path()), solid_liquid);
    assert_eq!(
        Theme::from_prefs(solid_liquid).window_background(),
        WindowBackgroundAppearance::Opaque
    );
}

#[test]
fn opacity_slider_drag_handles_mouse_up_out_pressed_button_and_escape() {
    let src = read("src/gui/mod.rs");
    let vs_src = read("src/gui/settings_overlay.rs");

    // 1. Slider step on_mouse_move must check ev.pressed_button so releasing Left outside
    //    the window cannot leave hover mutating opacity_pct without a button held.
    let slider_section = between(
        &vs_src,
        "let slider_steps =",
        "fn render_view_settings_popover",
    );
    let move_pos = slider_section
        .find(".on_mouse_move(")
        .expect("opacity slider should handle on_mouse_move");
    let move_handler = &slider_section[move_pos..];
    assert!(
        move_handler.contains("pressed_button"),
        "opacity slider on_mouse_move must check `pressed_button` (e.g. `Some(MouseButton::Left)`) \
         so dragging_opacity cannot mutate opacity on hover after releasing the mouse outside the window"
    );

    // 2. Root must handle on_mouse_up_out(MouseButton::Left, ...) to end dragging_opacity
    //    and persist prefs when the mouse button is released outside the window.
    let root_section = between(&src, "let mut root = div()", "if self.show_view_settings");
    assert!(
        root_section.contains("on_mouse_up_out"),
        "root must attach `on_mouse_up_out` for MouseButton::Left so `dragging_opacity` \
         is cleared and prefs are saved when the user releases outside the window"
    );

    // 3. Pressing Escape while show_view_settings is open must also clear dragging_opacity.
    let esc_section = between(
        &src,
        "if self.show_view_settings {",
        "if overview::overview_visible(",
    );
    assert!(
        esc_section.contains("dragging_opacity"),
        "closing View Settings via Escape must clear `dragging_opacity` so reopening it \
         does not resume a stale drag"
    );
}

#[test]
fn sidebar_hover_is_suppressed_by_overlays_active_drags_and_negative_x() {
    let src = read("src/gui/mod.rs");
    let hover_section = between(&src, "let mut root = div()", "this.drag_divider(ev, cx);");

    // 1. Hover-expand must be suppressed while View Settings popover is open (and during
    //    opacity dragging), because the popover sits at left: 8px..288px directly over the
    //    48px compact rail and 236px expanded sidebar, causing sidebar expansion and PTY
    //    resizes while adjusting View Settings.
    assert!(
        hover_section.contains("show_view_settings"),
        "root on_mouse_move must suppress `sidebar_hover` while `show_view_settings` is open \
         so hovering/dragging inside the View Settings popover does not expand the sidebar and resize PTYs"
    );

    // 2. Negative x coordinates (cursor outside the left window edge during a drag) must not
    //    satisfy the sidebar hover region.
    assert!(
        hover_section.contains("x >= 0.0")
            || hover_section.contains("0.0 <= x")
            || hover_section.contains("(0.0..="),
        "sidebar hover hit-test must bound `x >= 0.0` so negative pointer coordinates outside \
         the left edge of the window do not keep `sidebar_hover` latched"
    );
}

#[test]
fn view_settings_popover_dismisses_on_outside_click_and_respects_escape_z_order() {
    let src = read("src/gui/mod.rs");
    let vs_src = read("src/gui/settings_overlay.rs");

    // 1. render_view_settings_popover should wrap the popover in a full-size outside-click
    //    dismiss backdrop (just like render_menu_dropdown and render_context_menu).
    assert!(
        vs_src.contains("fn render_view_settings_popover") && vs_src.contains(".size_full()"),
        "render_view_settings_popover has stop_propagation() on the panel but no full-size \
         outside-click backdrop (`.size_full()`), so clicking outside the popover cannot dismiss it"
    );

    // 2. Because show_menu is rendered after (above) show_view_settings in render(), Escape
    //    must close show_menu before show_view_settings (or show_view_settings must not run
    //    before show_menu in handle_key_down).
    let key_section = between(
        &src,
        "if event.keystroke.key.eq_ignore_ascii_case(\"escape\")",
        "let ks = &event.keystroke;",
    );
    let vs_pos = key_section
        .find("show_view_settings")
        .expect("Escape handler should close show_view_settings");
    let menu_pos = key_section
        .find("show_menu")
        .expect("Escape handler should close show_menu");
    assert!(
        menu_pos < vs_pos,
        "show_menu is rendered on top of show_view_settings, so Escape must dismiss \
         show_menu before show_view_settings"
    );
}

#[test]
fn expanded_sidebar_scroll_container_has_min_h_zero() {
    let src = read("src/gui/panels.rs");
    let scroll_section = between(
        &src,
        ".id(\"sidebar-scroll\")",
        ".children(workspaces.iter()",
    );
    assert!(
        scroll_section.contains(".min_h(px(0.))"),
        "expanded sidebar's `sidebar-scroll` flex child must set `.min_h(px(0.))` \
         (matching `compact-sidebar-scroll`) so it can shrink and scroll when many workspaces exist"
    );
}

#[test]
fn revamped_drawers_and_settings_menus_wire_all_controls() {
    let vs = read("src/gui/settings_overlay.rs");
    for id in [
        "vs-frosted-liquid",
        "vs-liquid",
        "vs-solid",
        "vs-opacity-preset",
        "view-settings-popover",
    ] {
        assert!(
            vs.contains(id),
            "settings_overlay.rs missing control id `{id}`"
        );
    }
    assert!(
        !vs.contains("vs-sidebar-pin") && !vs.contains("vs-drawer-"),
        "settings_overlay.rs should be compact vertical without sidebar or drawer toggles"
    );

    let menu = read("src/gui/menu.rs");
    for token in [
        "app-menu-dropdown",
        "MenuItem::Overview",
        "MenuItem::ViewSettings",
        "tb-overview",
        "Toggle Zen",
        "Toggle Overview Panel",
    ] {
        assert!(menu.contains(token), "menu.rs missing `{token}`");
    }

    let ov = read("src/gui/overview.rs");
    for token in [
        "OverviewMode",
        "toggle_overview_mode",
        "floating-overview",
        "overview-back",
        "overview-close",
        "ov-open-diff",
        "ov-open-barn",
        "render_diff_drawer",
        "render_barn_drawer",
        ".occlude()",
    ] {
        assert!(ov.contains(token), "overview.rs missing `{token}`");
    }
    assert!(
        !ov.contains("ov-nav-view"),
        "View Settings should not live inside the Overview panel"
    );
    assert!(
        !ov.contains("OverviewMode::Shown"),
        "Overview panel must stay hover-hidden or off without an always-on Shown mode"
    );

    let mod_src = read("src/gui/mod.rs");
    assert!(
        mod_src.contains("render_floating_overview") && mod_src.contains("toggle_zen_mode"),
        "mod.rs must render floating Overview and wire toggle_zen_mode"
    );
}

#[test]
fn palette_and_overlays_stop_scroll_propagation_and_zen_hides_overview_reopenably() {
    let panels = read("src/gui/panels.rs");
    let pal = between(
        &panels,
        "fn render_palette_overlay(",
        "fn render_barn_drawer(",
    );
    assert!(
        pal.contains(".occlude()") && pal.contains("on_scroll"),
        "Command palette must occlude and stop scroll propagation so panes underneath do not scroll"
    );

    let mouse = read("src/gui/mouse.rs");
    assert!(
        mouse.contains("self.show_palette") && mouse.contains("self.show_view_settings"),
        "wheel_pane must ignore wheel events when modal overlays are open"
    );

    let mod_src = read("src/gui/mod.rs");
    let esc_section = between(
        &mod_src,
        "if self.show_view_settings {",
        "let ks = &event.keystroke;",
    );
    assert!(
        esc_section.contains("overview_visible(self.overview_mode, self.overview_hover)"),
        "Overview must dismiss on Escape even while Zen mode is active"
    );
}

#[test]
fn review_flyout_offers_every_mode_and_pushes_it_to_the_manager() {
    let menu = read("src/gui/menu.rs");
    for token in [
        "MenuItem::Review",
        "menu-review-no",
        "menu-review-light",
        "menu-review-heavy",
        "No review",
        "Light review",
        "Heavy review",
        "snap_to_window",
        "bg_dropdown",
    ] {
        assert!(menu.contains(token), "menu.rs missing `{token}`");
    }
    let vs = read("src/gui/settings_overlay.rs");
    let setter = between(&vs, "fn set_review_mode(", "fn set_glass_mode(");
    assert!(setter.contains(".set_review_mode(mode)") && setter.contains("save_ui_prefs"));

    let mod_src = read("src/gui/mod.rs");
    assert!(
        mod_src.contains("mgr.set_review_mode(prefs.review_mode)"),
        "the persisted review mode must reach the manager at startup"
    );
}

#[test]
fn view_button_opens_the_popover_and_the_overlay_is_gone() {
    let vs = read("src/gui/settings_overlay.rs");
    let bar = between(&vs, "status-view-btn", "fn view_section(");
    assert!(bar.contains(".child(\"View\")") && bar.contains("show_view_settings"));
    let popover = &vs[vs.find("fn render_view_settings_popover").expect("popover")..];
    assert!(popover.contains("bg_floating") && popover.contains("overflow_y_scroll"));
    assert!(!vs.contains("settings-rail") && !vs.contains("settings-editor"));
}
