//! Attacks on the eye's thirds: whole numbers give the right third, and the eye runs
//! through the app's events without a jump and lands in place.

use arvine::gui::eye_mark::{after_click, drawn, look, mood, offset, shifted, step, Playing, Pose};
use arvine::logo::{Eye, REST};
use std::time::{Duration, Instant};

const SHIFTS: [f32; 3] = [-24.0, 0.0, 24.0];
const MOODS: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// The shift for one move, from a shift it can never give.
fn turned(x: f32, width: f32) -> f32 {
    let mut shift = 1.0;
    assert!(look(&mut shift, x, width), "{x} of {width}");
    shift
}

#[test]
fn whole_places_give_the_third_that_whole_numbers_give() {
    let mut cases = 0;
    for width in 1..=3_000_i32 {
        let (one, two) = (width / 3, 2 * width / 3);
        let places = [-1, 0, 1, one - 1, one, one + 1, two - 1, two, two + 1];
        for x in places.into_iter().chain([width - 1, width, width + 1]) {
            let want = if 3 * x < width {
                -24.0
            } else if 3 * x > 2 * width {
                24.0
            } else {
                0.0
            };
            // Doubling both, or halving both, is exact and moves no third.
            for power in [-120_i32, -20, 0, 20, 100] {
                let scale = f32::from_bits(((127 + power) as u32) << 23);
                let got = turned(x as f32 * scale, width as f32 * scale);
                assert_eq!(got, want, "{x} of {width} times 2^{power}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 3_000 * 12 * 5);
}

#[test]
fn every_size_of_width_goes_left_to_right_once() {
    let mut widths = 0;
    let odd = [1, 2, 3, f32::MIN_POSITIVE.to_bits(), f32::MAX.to_bits()];
    let spread = (1..f32::MAX.to_bits()).step_by(1_000_003);
    for bits in odd.into_iter().chain(spread) {
        let width = f32::from_bits(bits);
        let mut places = vec![f32::NEG_INFINITY, f32::MIN, -width, -0.0, 0.0];
        for part in [width / 3.0, width / 2.0, width / 3.0 * 2.0] {
            let at = part.to_bits();
            places.extend((at.saturating_sub(3)..=at + 3).map(f32::from_bits));
        }
        places.extend([width, f32::MAX, f32::INFINITY]);
        places.sort_by(f32::total_cmp);
        let shifts: Vec<f32> = places.iter().map(|&x| turned(x, width)).collect();
        assert!(
            shifts.windows(2).all(|p| p[0] <= p[1]),
            "{width}: {shifts:?}"
        );
        assert_eq!(shifts.first(), Some(&-24.0), "{width}");
        assert_eq!(shifts.last(), Some(&24.0), "{width}");
        if width >= f32::MIN_POSITIVE {
            assert_eq!(turned(width / 2.0, width), 0.0, "{width}");
            assert_eq!(turned(width * 0.33, width), -24.0, "{width}");
            assert_eq!(turned(width * 0.34, width), 0.0, "{width}");
            assert_eq!(turned(width * 0.66, width), 0.0, "{width}");
            assert_eq!(turned(width * 0.67, width), 24.0, "{width}");
        }
        widths += 1;
    }
    assert!(widths > 2_000, "{widths}");
}

/// The eye with no glide left.
fn settled(eye: Eye, mood: Eye) -> Eye {
    drawn(eye, mood, offset(REST, REST), ms(180))
}

fn assert_near(got: Eye, want: Eye, within: f32, what: &str) {
    let off = offset(got, want);
    let near = [off.x, off.y, off.w, off.h]
        .iter()
        .all(|v| v.abs() <= within);
    assert!(near, "{what}: {got:?} != {want:?}");
}

fn assert_inside(eye: Eye, what: &str) {
    let Eye { x, y, w, h } = eye;
    let inside = x >= 52.0 && x + w <= 204.0 && y >= 52.0 && y + h <= 154.0;
    assert!(inside && w >= 8.0 && h >= 8.0, "{what}: {eye:?}");
}

/// The mouse crosses while the look-around goes on under the glide, a frame a millisecond.
#[test]
fn a_crossing_during_the_look_around_never_jumps() {
    let mut clamped = 0;
    for (zoomed, zen) in MOODS {
        let mood = mood(zoomed, zen);
        for begin in (0..6_300).step_by(13) {
            let eye =
                |t: u64, shift: f32| shifted(step(Playing::LookAround, ms(begin + t)).0, shift);
            for old in SHIFTS {
                for new in SHIFTS {
                    let what = format!("{old} to {new} at {begin}, {zoomed} {zen}");
                    let start = Instant::now();
                    let mut pose = Pose::default();
                    pose.draw(eye(0, old), mood, true, start);
                    let mut last = pose.eye();
                    pose.turn(eye(0, new), mood, start);
                    for t in 0..=180 {
                        pose.draw(eye(t, new), mood, false, start + ms(t));
                        let within = if t == 0 { 1e-3 } else { 3.0 };
                        assert_near(pose.eye(), last, within, &what);
                        assert_inside(pose.eye(), &what);
                        last = pose.eye();
                    }
                    assert_eq!(last, settled(eye(180, new), mood), "{what}");
                    let free = eye(0, new).x + mood.x;
                    clamped += usize::from((settled(eye(0, new), mood).x - free).abs() > 1.0);
                }
            }
        }
    }
    assert!(clamped > 100, "{clamped}");
}

/// Without a shift nothing clamps, and a mood change draws what it always drew.
#[test]
fn a_mood_change_without_a_shift_is_drawn_as_before() {
    for (a_zoomed, a_zen) in MOODS {
        for (b_zoomed, b_zen) in MOODS {
            let (a, b) = (mood(a_zoomed, a_zen), mood(b_zoomed, b_zen));
            if a == b {
                continue;
            }
            for playing in [Playing::Rest, Playing::LookAround, Playing::Blink] {
                for at in 0..6_300 {
                    let eye = step(playing, ms(at)).0;
                    let start = Instant::now();
                    let mut pose = Pose::default();
                    pose.draw(eye, a, true, start);
                    let glide = offset(pose.eye(), settled(eye, b));
                    pose.draw(eye, b, false, start);
                    for t in [0, 45, 179] {
                        pose.draw(eye, b, false, start + ms(t));
                        assert_eq!(pose.eye(), drawn(eye, b, glide, ms(t)), "{at} + {t}");
                    }
                }
            }
        }
    }
}

/// Mouse moves, clicks, look-arounds, moods and the window, in any order and at any
/// pace, through the calls the view makes for them.
#[test]
fn any_run_of_events_never_jumps_and_lands_in_place() {
    let mut seed = 0x7415_u64;
    let mut pick = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let pauses = [0, 1, 16, 33, 90, 179, 180, 181, 700, 1_500];
    let mut pose = Pose::default();
    let mut now = Instant::now();
    let (mut playing, mut since) = (Playing::Rest, now);
    let (mut shift, mut moods, mut inactive) = (0.0, (false, false), false);
    pose.draw(REST, mood(false, false), false, now);
    let (mut crossings, mut clicks, mut changes, mut landed) = (0, 0, 0, 0);
    for run in 0..100_000 {
        now += ms(pauses[pick(pauses.len() as u64) as usize]);
        if step(playing, now - since).1.is_none() {
            (playing, since) = (Playing::Rest, now);
        }
        let shown = pose.eye();
        // Whether the eye was turned, so that this frame is the one on screen.
        let mut turned = false;
        match pick(8) {
            0 | 1 => {
                let x = pick(2_000) as f32 - 200.0;
                if !inactive && look(&mut shift, x, 1_600.0) {
                    let eye = shifted(step(playing, now - since).0, shift);
                    pose.turn(eye, mood(moods.0, moods.1), now);
                    turned = true;
                    crossings += 1;
                }
            }
            2 => {
                if let Some(next) = after_click(playing).filter(|_| !inactive) {
                    if playing == Playing::LookAround {
                        let rests = shifted(REST, shift);
                        pose.turn(rests, mood(moods.0, moods.1), now);
                        turned = true;
                        clicks += 1;
                    }
                    (playing, since) = (next, now);
                }
            }
            3 => {
                if !inactive && playing == Playing::Rest {
                    (playing, since) = (Playing::LookAround, now);
                }
            }
            4 => {
                let next = MOODS[pick(4) as usize];
                if !inactive && mood(next.0, next.1) != mood(moods.0, moods.1) {
                    turned = true;
                    changes += 1;
                }
                moods = next;
            }
            5 if pick(4) == 0 => {
                inactive = !inactive;
                (playing, since) = (Playing::Rest, now);
            }
            _ => {}
        }
        let eye = shifted(step(playing, now - since).0, shift);
        let mood = mood(moods.0, moods.1);
        pose.draw(eye, mood, inactive, now);
        let what = format!("run {run}: {playing:?}, shift {shift}, {moods:?}, {inactive}");
        assert_inside(pose.eye(), &what);
        if turned {
            assert_near(pose.eye(), shown, 1e-3, &what);
        }
        if pose.wait(now).is_none() {
            assert_eq!(pose.eye(), settled(eye, mood), "{what}");
            landed += 1;
        }
    }
    assert!(
        crossings > 5_000 && clicks > 200 && changes > 3_000 && landed > 10_000,
        "{crossings} {clicks} {changes} {landed}"
    );
}
