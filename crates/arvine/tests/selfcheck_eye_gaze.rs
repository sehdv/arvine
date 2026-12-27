//! Attacks on the eye's gaze: the expected values are rules of the unit, not the
//! code's own arithmetic.

use arvine::gui::eye_mark::{drawn, look, mood, offset, shifted, step, Playing, Pose};
use arvine::logo::{Eye, REST};
use std::time::{Duration, Instant};

const SHIFTS: [f32; 9] = [-24.0, -18.0, -12.0, -6.0, 0.0, 6.0, 12.0, 18.0, 24.0];
const WIDTHS: [f32; 14] = [
    1e-45,
    f32::MIN_POSITIVE,
    1.0,
    2.0,
    16.0,
    319.0,
    320.0,
    641.0,
    800.5,
    1280.0,
    1536.0,
    3840.0,
    1e30,
    f32::MAX,
];

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// The shift for one move, whatever the shift was before.
fn turned(x: f32, width: f32) -> f32 {
    let mut shift = 0.0;
    look(&mut shift, x, width);
    shift
}

#[test]
fn every_width_and_place_gives_the_nearest_of_the_9_steps() {
    let mut cases = 0;
    for width in WIDTHS {
        for i in -200..=300 {
            let x = width * (i as f32 / 100.0);
            let part = (f64::from(x) / f64::from(width)).clamp(0.0, 1.0);
            let ideal = part * 48.0 - 24.0;
            let want = turned(x, width);
            let what = format!("{x} of {width}");
            assert!(SHIFTS.contains(&want), "{what}: {want}");
            assert!(
                (f64::from(want) - ideal).abs() <= 3.0 + 1e-4,
                "{what}: {want}"
            );
            for before in SHIFTS {
                let mut shift = before;
                assert_eq!(look(&mut shift, x, width), before != want, "{what}");
                assert_eq!(shift, want, "{what}");
                assert!(!look(&mut shift, x, width), "twice, {what}");
                cases += 1;
            }
        }
        assert_eq!(turned(0.0, width), -24.0, "left edge of {width}");
        assert_eq!(turned(width, width), 24.0, "right edge of {width}");
    }
    assert_eq!(cases, 14 * 501 * 9);
}

#[test]
fn a_width_or_place_that_means_nothing_gives_no_shift() {
    let odd = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MIN,
        -1.0,
        -1e-45,
        -0.0,
        0.0,
    ];
    let places = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MIN,
        -1.0,
        0.0,
        1.0,
        f32::MAX,
    ];
    for x in places {
        for width in odd {
            for before in SHIFTS {
                let mut shift = before;
                assert_eq!(look(&mut shift, x, width), before != 0.0, "{x} of {width}");
                assert_eq!(shift, 0.0, "{x} of {width}");
            }
        }
    }
    for width in WIDTHS {
        assert_eq!(turned(f32::NAN, width), 0.0, "NaN of {width}");
    }
}

#[test]
fn a_crossing_from_far_outside_redraws_at_most_8_times_and_skips_no_step() {
    for width in [1.0, 320.0, 1281.0, 3840.0] {
        for moves in [2, 3, 9, 17, 2_000, 12_345] {
            let forth: Vec<f32> = (0..moves)
                .map(|i| width * (3.0 * i as f32 / (moves - 1) as f32 - 1.0))
                .collect();
            let back: Vec<f32> = forth.iter().rev().copied().collect();
            for path in [forth, back] {
                let mut shift = turned(path[0], width);
                let mut redraws = 0;
                for &x in &path {
                    let before = shift;
                    if look(&mut shift, x, width) {
                        redraws += 1;
                        if moves >= 2_000 {
                            assert_eq!((shift - before).abs(), 6.0, "{x} of {width}");
                        }
                    }
                }
                assert!(redraws <= 8, "{redraws} for {moves} moves of {width}");
                if moves >= 2_000 {
                    assert_eq!(redraws, 8, "{moves} moves of {width}");
                }
            }
        }
    }
}

#[test]
fn a_scaled_screen_looks_the_same_way() {
    // No whole pixel of a 1000 wide window lies where two steps meet.
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
        for px in -20..=1_020 {
            let want = turned(px as f32, 1_000.0);
            let got = turned(px as f32 / scale, 1_000.0 / scale);
            assert_eq!(got, want, "{px} at {scale}");
            let mirrored = turned((1_000 - px) as f32 / scale, 1_000.0 / scale);
            assert_eq!(mirrored, -want, "{px} mirrored at {scale}");
        }
    }
}

/// The eye with no glide left.
fn settled(eye: Eye, mood: Eye) -> Eye {
    drawn(eye, mood, offset(REST, REST), ms(180))
}

fn assert_near(got: Eye, want: Eye, what: &str) {
    let off = offset(got, want);
    let near = [off.x, off.y, off.w, off.h].iter().all(|v| v.abs() <= 1e-3);
    assert!(near, "{what}: {got:?} != {want:?}");
}

const MOODS: [(bool, bool); 3] = [(false, false), (true, false), (false, true)];

/// The click of a look-around, when the mouse moved since the last render.
#[test]
fn a_click_after_an_undrawn_move_does_not_jump_and_ends_at_the_new_shift() {
    for (zoomed, zen) in MOODS {
        let mood = mood(zoomed, zen);
        for old in SHIFTS {
            for new in SHIFTS {
                for begin in (0..7_400).step_by(97) {
                    let what = format!("{old} to {new} at {begin}, {zoomed} {zen}");
                    let start = Instant::now();
                    let mut pose = Pose::default();
                    let looking = step(Playing::LookAround, ms(begin)).0;
                    pose.draw(shifted(looking, old), mood, true, start);
                    let shown = pose.eye();
                    let rests = settled(shifted(REST, new), mood);
                    pose.glide_from(shown, rests, start);
                    let blink = |at| step(Playing::Blink, ms(at)).0;
                    pose.draw(shifted(blink(0), new), mood, false, start);
                    assert_near(pose.eye(), shown, &what);
                    pose.draw(shifted(blink(270), new), mood, false, start + ms(270));
                    assert_near(pose.eye(), rests, &what);
                }
            }
        }
    }
}

#[test]
fn a_mood_change_with_a_new_shift_starts_on_screen_and_ends_in_place() {
    for (a_zoomed, a_zen) in MOODS {
        for (b_zoomed, b_zen) in MOODS {
            let (a, b) = (mood(a_zoomed, a_zen), mood(b_zoomed, b_zen));
            for old in SHIFTS {
                for new in SHIFTS {
                    let what = format!("{old} to {new}, {a:?} to {b:?}");
                    let start = Instant::now();
                    let mut pose = Pose::default();
                    pose.draw(shifted(REST, old), a, true, start);
                    let shown = pose.eye();
                    let began = pose.draw(shifted(REST, new), b, false, start);
                    assert_eq!(began, a != b, "{what}");
                    let rests = settled(shifted(REST, new), b);
                    assert_near(pose.eye(), if a == b { rests } else { shown }, &what);
                    pose.draw(shifted(REST, new), b, false, start + ms(180));
                    assert_near(pose.eye(), rests, &what);
                }
            }
        }
    }
}

#[test]
fn no_shift_leaves_every_animation_as_it_was() {
    for playing in [Playing::Rest, Playing::LookAround, Playing::Blink] {
        for at in 0..10_100 {
            let eye = step(playing, ms(at)).0;
            assert_eq!(shifted(eye, 0.0), eye, "{playing:?} at {at}");
        }
    }
}
