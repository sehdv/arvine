use arvine::menu_state::{
    crumb_parts, escape_layer, escape_swallowed, menu_after, wrap_index, Layer, MenuEvent,
};
use arvine::theme::{warm_orange, warm_yellow, Theme, WARM_ORANGE_HEX, WARM_YELLOW_HEX};

#[test]
fn wrap_index_wraps_both_ways_and_noops_when_small() {
    assert_eq!(wrap_index(3, 2, 1), Some(0));
    assert_eq!(wrap_index(3, 0, -1), Some(2));
    assert_eq!(wrap_index(3, 1, 1), Some(2));
    assert_eq!(wrap_index(3, 1, -1), Some(0));
    assert_eq!(wrap_index(1, 0, 1), None);
    assert_eq!(wrap_index(0, 0, -1), None);
}

#[test]
fn menu_dismissal_transitions() {
    assert!(menu_after(false, MenuEvent::TriggerClick));
    assert!(!menu_after(true, MenuEvent::TriggerClick));
    for e in [
        MenuEvent::Escape,
        MenuEvent::OutsideClick,
        MenuEvent::ItemActivated,
    ] {
        assert!(!menu_after(true, e));
        assert!(!menu_after(false, e));
    }
    assert!(escape_swallowed(true));
    assert!(!escape_swallowed(false));
}

#[test]
fn warm_accents_are_warm_and_outside_neutral_set() {
    for hex in [WARM_ORANGE_HEX, WARM_YELLOW_HEX] {
        let (r, g, b) = ((hex >> 16) & 0xff, (hex >> 8) & 0xff, hex & 0xff);
        assert!(r > g && g > b, "#{hex:06x} is not warm");
    }
    assert_eq!(warm_orange(0xff), gpui::rgba(0xfaf9f5ff));
    assert_eq!(warm_yellow(0xff), gpui::rgba(0xfacc15ff));
    let t = Theme::from_frosted(false);
    for (name, hex) in t.neutral_surface_rgb_hexes() {
        assert!(!name.contains("warm"));
        assert!(hex != WARM_ORANGE_HEX && hex != WARM_YELLOW_HEX);
        assert!((hex >> 16) & 0xff == (hex >> 8) & 0xff && (hex >> 8) & 0xff == hex & 0xff);
    }
}

#[test]
fn dropdown_is_opaque_and_neutral_in_both_modes() {
    for frosted in [true, false] {
        let c = Theme::from_frosted(frosted).bg_dropdown();
        assert_eq!(c.a, 1.0);
        assert!(c.r == c.g && c.g == c.b);
    }
}

#[test]
fn escape_closes_menu_then_diff_then_barn_then_reaches_the_terminal() {
    assert_eq!(escape_layer(true, true, true), Some(Layer::Menu));
    assert_eq!(escape_layer(false, true, true), Some(Layer::Diff));
    assert_eq!(escape_layer(false, false, true), Some(Layer::Barn));
    assert_eq!(escape_layer(false, false, false), None);
    assert_eq!(escape_layer(true, false, false), Some(Layer::Menu));
}

#[test]
fn repeated_escape_peels_every_layer_exactly_once() {
    let (mut menu, mut diff, mut barn) = (true, true, true);
    let mut seen = Vec::new();
    while let Some(l) = escape_layer(menu, diff, barn) {
        seen.push(l);
        match l {
            Layer::Menu => menu = false,
            Layer::Diff => diff = false,
            Layer::Barn => barn = false,
        }
    }
    assert_eq!(seen, [Layer::Menu, Layer::Diff, Layer::Barn]);
}

#[test]
fn crumb_keeps_the_name_apart_from_the_branch_tail() {
    let (name, tail) = crumb_parts("my-project", "feat/x");
    assert_eq!(name, "my-project");
    assert_eq!(tail, " / feat/x");
    assert_eq!(format!("{name}{tail}"), "my-project / feat/x");
}

/// One left press through the listeners of the frame on screen: the trigger's capture step
/// records the state, the open menu's layer closes it, the trigger toggles from the record.
/// Without `record` the trigger toggles what the layer left, which is the old fault.
fn press(open: bool, on_trigger: bool, record: bool) -> bool {
    let at_press = open;
    let mut next = open;
    if open {
        next = menu_after(next, MenuEvent::OutsideClick);
    }
    if on_trigger {
        let from = if record { at_press } else { next };
        next = menu_after(from, MenuEvent::TriggerClick);
    }
    next
}

#[test]
fn a_press_on_the_trigger_toggles_the_menu() {
    for (open, on_trigger, after) in [
        (true, true, false),
        (false, true, true),
        (true, false, false),
        (false, false, false),
    ] {
        assert_eq!(press(open, on_trigger, true), after, "{open} {on_trigger}");
    }
    let mut open = false;
    for n in 1..=10 {
        open = press(open, true, true);
        assert_eq!(open, n % 2 == 1, "press {n}");
    }
    // The fault: the layer closes and the trigger opens again.
    assert!(press(true, true, false));
}
