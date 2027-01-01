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
