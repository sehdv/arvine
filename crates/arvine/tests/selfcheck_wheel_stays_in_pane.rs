//! A vertical wheel step over a terminal stays in that terminal; a sideways one moves the row.

use arvine::wheel::vertical_step;

#[test]
fn only_a_mostly_vertical_step_belongs_to_the_pane() {
    let nan = f32::NAN;
    let inf = f32::INFINITY;
    // x, y, belongs to the pane
    let cases = [
        (0.0, 3.0, true),
        (0.0, -3.0, true),
        (0.0, 0.1, true),
        (0.0, -0.01, true),
        (1.0, 3.0, true),
        (-1.0, -3.0, true),
        (2.9, -3.0, true),
        (3.0, 3.0, true),
        (-3.0, 3.0, true),
        (3.0, -3.0, true),
        (-0.01, -0.01, true),
        (3.0, 0.0, false),
        (-3.0, 0.0, false),
        (0.01, 0.0, false),
        (3.0, 2.9, false),
        (-3.0, -1.0, false),
        (48.0, -2.0, false),
        (0.0, 0.0, false),
        (0.0, -0.0, false),
        (3.0, -0.0, false),
        (nan, 3.0, false),
        (0.0, nan, false),
        (nan, nan, false),
        (0.0, inf, true),
        (0.0, -inf, true),
        (inf, inf, true),
        (inf, 3.0, false),
    ];
    for (x, y, pane) in cases {
        assert_eq!(vertical_step(x, y), pane, "x {x}, y {y}");
    }
}

/// The rule itself, over every pair of awkward values: it pins the answer for each pair.
#[test]
fn the_axis_with_the_larger_step_wins_whatever_the_signs_and_size() {
    let magnitudes = [
        0.0,
        f32::from_bits(1),
        f32::MIN_POSITIVE,
        0.01,
        0.5,
        1.0,
        2.999_999_8,
        3.0,
        48.0,
        1.0e9,
        f32::MAX,
        f32::INFINITY,
    ];
    let mut values = vec![f32::NAN];
    values.extend(magnitudes.iter().flat_map(|&m| [m, -m]));
    let mut ran = 0;
    for &x in &values {
        for &y in &values {
            ran += 1;
            let pane = vertical_step(x, y);
            assert_eq!(pane, vertical_step(x.abs(), y.abs()), "signs: x {x}, y {y}");
            if x.is_nan() || y.is_nan() || y == 0.0 {
                assert!(!pane, "no vertical step: x {x}, y {y}");
            } else if x == 0.0 {
                assert!(pane, "purely vertical: x {x}, y {y}");
            } else {
                // Turned a quarter, the step changes owner; only a tie is vertical both ways.
                let turned = vertical_step(y, x);
                assert!(pane || turned, "nobody's: x {x}, y {y}");
                assert_eq!(pane && turned, x.abs() == y.abs(), "tie: x {x}, y {y}");
                assert!(!pane || y.abs() >= x.abs(), "sideways: x {x}, y {y}");
            }
        }
    }
    assert_eq!(ran, 625);
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect()
}

#[test]
fn the_pane_keeps_a_vertical_step_before_it_can_give_up() {
    let source = squash(include_str!("../src/gui/mouse.rs"));
    let body = source
        .split_once("fnwheel_pane(")
        .and_then(|(_, rest)| rest.split_once("fnpos_at("))
        .map_or("", |(body, _)| body);
    // Both units hand both axes to the decision.
    // The terminal still scrolls by the vertical axis, in the unit the event came in.
    assert!(body.contains("ScrollDelta::Lines(p)=>(p.x,p.y,WheelDelta::Lines(p.y)),"));
    assert!(body.contains(
        "ScrollDelta::Pixels(p)=>(f32::from(p.x),f32::from(p.y),WheelDelta::Pixels(f32::from(p.y)),),"
    ));
    // Nothing guards the stop but the axis test, and the overlay check comes right after.
    assert!(body.contains(
        "if!vertical_step(x,y){return;}cx.stop_propagation();\
         ifself.show_palette||self.show_menu||self.show_view_settings{return;}"
    ));
    let sideways = body.find("if!vertical_step(x,y){return;}");
    let stop = body.find("cx.stop_propagation();");
    assert!(sideways.is_some(), "a sideways step must leave untouched");
    assert!(sideways < stop, "a sideways step must still reach the row");
    assert_eq!(body.matches("cx.stop_propagation();").count(), 1);
    // Every other way out comes after the stop: overlays, no session, nothing to scroll.
    let kept = stop.map_or("", |at| &body[at..]);
    for later in [
        "self.show_palette||self.show_menu||self.show_view_settings",
        "ptys.get(&pid)",
        "wheel_to_lines(",
        "session.scroll_up(",
        "session.scroll_down(",
    ] {
        assert!(kept.contains(later), "{later} comes before the stop");
    }
    assert_eq!(
        body.matches("return;").count(),
        kept.matches("return;").count() + 1
    );
}
