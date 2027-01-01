//! The Overview must not open by itself while a mouse button is held.

use super::{hover_after_move, opening_distance};

const PANEL_W: f32 = 336.0;
const DISTANCES: [Option<f32>; 6] = [
    None,
    Some(0.0),
    Some(18.0),
    Some(18.5),
    Some(100.0),
    Some(900.0),
];
const BOOLS: [bool; 2] = [false, true];

/// One mouse move as the window hands it on: the result and the pin it leaves.
fn moved(hovered: bool, mut pinned: bool, held: bool, d: Option<f32>) -> (bool, bool) {
    let d = opening_distance(hovered, held, d);
    let shown = hover_after_move(hovered, &mut pinned, d, PANEL_W);
    (shown, pinned)
}

/// The same move without looking at the buttons.
fn unheld(hovered: bool, mut pinned: bool, d: Option<f32>) -> (bool, bool) {
    let shown = hover_after_move(hovered, &mut pinned, d, PANEL_W);
    (shown, pinned)
}

#[test]
fn only_a_closed_panel_ignores_a_held_button() {
    for hovered in BOOLS {
        for pinned in BOOLS {
            for held in BOOLS {
                for d in DISTANCES {
                    let got = moved(hovered, pinned, held, d);
                    let want = if held && !hovered {
                        (false, false)
                    } else {
                        unheld(hovered, pinned, d)
                    };
                    assert_eq!(
                        got, want,
                        "hovered {hovered} pinned {pinned} held {held} at {d:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_edge_opens_on_the_first_move_after_the_release() {
    let mut shown = false;
    let mut pinned = false;
    for (held, d, want) in [
        (true, Some(100.0), false),
        (true, Some(0.0), false),
        (true, Some(0.0), false),
        (false, Some(0.0), true),
        (true, Some(100.0), true),
        (true, Some(900.0), false),
        (true, Some(0.0), false),
        (false, Some(18.0), true),
    ] {
        let d = opening_distance(shown, held, d);
        shown = hover_after_move(shown, &mut pinned, d, PANEL_W);
        assert_eq!(shown, want, "held {held} at {d:?}");
    }
}

#[test]
fn every_distance_and_width_keeps_a_closed_held_panel_shut() {
    let mut distances = vec![
        f32::NEG_INFINITY,
        f32::MIN,
        -1.0,
        -0.0,
        f32::EPSILON,
        17.999,
        18.000_002,
        f32::MAX,
        f32::INFINITY,
        f32::NAN,
    ];
    distances.extend((-40_i16..=4000).map(|half| f32::from(half) * 0.5));
    let widths = [0.0_f32, 17.0, 18.0, PANEL_W, 1e6];
    let mut cases = 0;
    for d in distances.iter().copied().map(Some).chain([None]) {
        for width in widths {
            for (hovered, pinned, held) in states() {
                let handed = opening_distance(hovered, held, d);
                let mut got_pin = pinned;
                let got = hover_after_move(hovered, &mut got_pin, handed, width);
                let mut old_pin = pinned;
                let old = hover_after_move(hovered, &mut old_pin, d, width);
                let want = if held && !hovered {
                    (false, false)
                } else {
                    assert_eq!(handed.map(f32::to_bits), d.map(f32::to_bits));
                    (old, old_pin)
                };
                assert_eq!(
                    (got, got_pin),
                    want,
                    "hovered {hovered} pinned {pinned} held {held} at {d:?} width {width}"
                );
                cases += 1;
            }
        }
    }
    assert_eq!(cases, (10 + 4041 + 1) * 5 * 8);
}

fn states() -> impl Iterator<Item = (bool, bool, bool)> {
    BOOLS.into_iter().flat_map(|a| {
        BOOLS
            .into_iter()
            .flat_map(move |b| BOOLS.into_iter().map(move |c| (a, b, c)))
    })
}

#[test]
fn every_run_of_five_moves_opens_only_without_a_button() {
    let moves: Vec<(bool, Option<f32>)> = BOOLS
        .into_iter()
        .flat_map(|held| DISTANCES.into_iter().map(move |d| (held, d)))
        .collect();
    let runs = moves.len().pow(5);
    assert_eq!(runs, 248_832);
    // Closed, and opened by a click or a shortcut (shown and pinned).
    for start in [(false, false), (true, true)] {
        for run in 0..runs {
            let (mut shown, mut pinned) = start;
            let mut rest = run;
            for step in 0..5 {
                let (held, d) = moves[rest % moves.len()];
                rest /= moves.len();
                let before = (shown, pinned);
                (shown, pinned) = moved(before.0, before.1, held, d);
                let want = if held && !before.0 {
                    (false, false)
                } else {
                    unheld(before.0, before.1, d)
                };
                assert_eq!(
                    (shown, pinned),
                    want,
                    "run {run} step {step} from {start:?}"
                );
            }
        }
    }
}
