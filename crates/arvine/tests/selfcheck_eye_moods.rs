//! Attack tests for the eye's moods: `Pose` is compared with a model written from the
//! spec in f64, over random runs of mood changes, window changes and animation frames.

use arvine::gui::eye_mark::{mood, step, Playing, Pose};
use arvine::logo::{blink, look_around, Eye, BODY, REST};
use std::time::{Duration, Instant};

type Shape = [f64; 4];

const ALL: [Playing; 3] = [Playing::Rest, Playing::LookAround, Playing::Blink];
/// No mood, zoomed, zen.
const RESTS: [Shape; 3] = [
    [108.0, 78.0, 40.0, 52.0],
    [113.0, 84.0, 30.0, 42.0],
    [88.0, 76.0, 80.0, 56.0],
];
const MOODS: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn shape(eye: Eye) -> Shape {
    [eye.x, eye.y, eye.w, eye.h].map(f64::from)
}

fn kind((zoomed, zen): (bool, bool)) -> usize {
    match (zoomed, zen) {
        (true, _) => 1,
        (false, true) => 2,
        _ => 0,
    }
}

fn logo_eye(playing: Playing, at: Duration) -> Eye {
    match playing {
        Playing::Rest => REST,
        Playing::LookAround => look_around(at).unwrap_or(REST),
        Playing::Blink => blink(at).unwrap_or(REST),
    }
}

/// The animation's frame with the mood's difference added.
fn base(playing: Playing, at: Duration, kind: usize) -> Shape {
    let eye = shape(logo_eye(playing, at));
    std::array::from_fn(|i| eye[i] + RESTS[kind][i] - RESTS[0][i])
}

fn held([x, y, w, h]: Shape) -> Shape {
    let (w, h) = (w.clamp(8.0, 152.0), h.clamp(8.0, 102.0));
    [x.clamp(52.0, 204.0 - w), y.clamp(52.0, 154.0 - h), w, h]
}

fn assert_near(got: Eye, want: Shape, what: &str) {
    for (got_at, want_at) in shape(got).into_iter().zip(want) {
        assert!(
            (got_at - want_at).abs() < 0.01,
            "{what}: {got:?} != {want:?}"
        );
    }
}

/// Even-odd: a ray to the right crosses the letter's outline an odd number of times.
fn in_letter((x, y): (f32, f32)) -> bool {
    let next = BODY.iter().cycle().skip(1);
    let crossings = BODY
        .iter()
        .zip(next)
        .filter(|(a, b)| (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0));
    crossings.count() % 2 == 1
}

#[test]
fn random_runs_agree_with_the_model() {
    let mut seed = 0x5eed_u64;
    let mut pick = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let pauses = [0, 1, 16, 33, 45, 90, 135, 179, 180, 181, 1_000];
    let mut pose = Pose::default();
    let mut now = Instant::now();
    let (mut was, mut shown) = (0, RESTS[0]);
    let mut glide: Option<(Shape, Instant)> = None;
    let (mut glides, mut cut, mut hidden) = (0, 0, 0);
    for run in 0..40_000 {
        now += ms(pauses[pick(pauses.len() as u64) as usize]);
        let mood_now = MOODS[pick(4) as usize];
        let inactive = pick(5) == 0;
        let playing = ALL[pick(3) as usize];
        let at = ms(pick(8_000));
        let changed = kind(mood_now) != was;
        was = kind(mood_now);
        let base = base(playing, at, was);
        if inactive {
            glide = None;
            hidden += usize::from(changed);
        } else if changed {
            cut += usize::from(glide.is_some_and(|(_, start)| now - start < ms(180)));
            glides += 1;
            glide = Some((std::array::from_fn(|i| shown[i] - base[i]), now));
        }
        shown = held(match glide {
            Some((from, start)) => {
                let t = ((now - start).as_secs_f64() / 0.180).min(1.0);
                std::array::from_fn(|i| base[i] + from[i] * (1.0 - t).powi(3))
            }
            None => base,
        });
        let wait = glide
            .and_then(|(_, start)| ms(180).checked_sub(now - start))
            .filter(|left| !left.is_zero())
            .map(|left| left.min(ms(33)));
        let what = format!("run {run}: {playing:?} at {at:?}, {mood_now:?}, {inactive}");

        let eye = step(playing, at).0;
        let mood = mood(mood_now.0, mood_now.1);
        let began = pose.draw(eye, mood, inactive, now);
        assert_eq!(began, changed && !inactive, "{what}");
        assert_near(pose.eye(), shown, &what);
        assert_eq!(pose.wait(now), wait, "{what}");
        // A second render at the same time changes nothing.
        let first = pose.eye();
        assert!(!pose.draw(eye, mood, inactive, now), "{what}");
        assert_eq!(pose.eye(), first, "{what}");
    }
    assert!(
        glides > 5_000 && cut > 500 && hidden > 1_000,
        "{glides} {cut} {hidden}"
    );
}

/// The way the app runs it: the animation moves on with the clock, one redraw a frame.
#[test]
fn every_change_along_the_animations_stays_inside_the_letter() {
    let mut frames = 0;
    for playing in [Playing::LookAround, Playing::Blink] {
        for change in (0..7_400).step_by(11) {
            for from in MOODS {
                for to in MOODS {
                    let start = Instant::now();
                    let mut pose = Pose::default();
                    let before = change.max(33) - 33;
                    let eye = step(playing, ms(before)).0;
                    pose.draw(eye, mood(from.0, from.1), true, start);
                    let mut at = change;
                    while at <= change + 198 {
                        let eye = step(playing, ms(at)).0;
                        pose.draw(eye, mood(to.0, to.1), false, start + ms(at - before));
                        let Eye { x, y, w, h } = pose.eye();
                        for corner in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
                            assert!(
                                in_letter(corner),
                                "{playing:?} {from:?} {to:?} at {at}: {corner:?}"
                            );
                        }
                        assert!(y + h < 166.0, "{playing:?} {from:?} {to:?} at {at}");
                        frames += 1;
                        at += 33;
                    }
                    assert_near(
                        pose.eye(),
                        base(playing, ms(at - 33), kind(to)),
                        "after the glide",
                    );
                }
            }
        }
    }
    assert_eq!(frames, 2 * 673 * 16 * 7);
}

#[test]
fn without_a_mood_the_pose_draws_the_step_eye_exactly() {
    let start = Instant::now();
    let mut pose = Pose::default();
    assert_eq!((pose.eye(), pose.wait(start)), (REST, None));
    let mut frames = 0;
    for playing in ALL {
        for at in 0..10_100 {
            let eye = step(playing, ms(at)).0;
            let now = start + ms(at);
            assert!(!pose.draw(eye, mood(false, false), at % 7 == 0, now));
            assert_eq!(
                (pose.eye(), pose.wait(now)),
                (logo_eye(playing, ms(at)), None),
                "{playing:?} at {at}"
            );
            frames += 1;
        }
    }
    assert_eq!(frames, 30_300);
}

#[test]
fn a_glide_from_a_given_eye_needs_no_mood_change() {
    let old = Eye {
        x: 84.0,
        y: 108.0,
        w: 60.0,
        h: 22.0,
    };
    let still = mood(false, false);
    for (inactive, first) in [(false, old), (true, REST)] {
        let start = Instant::now();
        let mut pose = Pose::default();
        pose.glide_from(old, REST, start);
        assert_eq!(pose.wait(start), Some(ms(33)));
        assert!(!pose.draw(REST, still, inactive, start));
        assert_near(pose.eye(), shape(first), "first frame");
        assert!(!pose.draw(REST, still, inactive, start + ms(180)));
        assert_eq!((pose.eye(), pose.wait(start + ms(180))), (REST, None));
    }
}
