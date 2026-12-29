//! Attack tests for the blink on a click: the eye glides from where the click found it
//! into the blink. `Pose` is compared with a model in f64 while the window changes under
//! it, as a press on the zoom or the minimise button makes it.

use arvine::gui::eye_mark::{after_click, drawn, mood, offset, step, Playing, Pose};
use arvine::logo::{blink, Eye, REST};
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

/// The blink's frame with the mood's difference added.
fn base(at: u64, kind: usize) -> Shape {
    let eye = shape(blink(ms(at)).unwrap_or(REST));
    std::array::from_fn(|i| eye[i] + RESTS[kind][i] - RESTS[0][i])
}

fn held([x, y, w, h]: Shape) -> Shape {
    let (w, h) = (w.clamp(8.0, 152.0), h.clamp(8.0, 102.0));
    [x.clamp(52.0, 204.0 - w), y.clamp(52.0, 154.0 - h), w, h]
}

fn assert_near(got: Eye, want: Shape, within: f64, what: &str) {
    for (got_at, want_at) in shape(got).into_iter().zip(want) {
        assert!(
            (got_at - want_at).abs() <= within,
            "{what}: {got:?} != {want:?}"
        );
    }
}

fn dice(mut seed: u64) -> impl FnMut(u64) -> u64 {
    move |below| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    }
}

/// A pose showing the look-around `look` ms in, clicked at `now` as the app does it.
fn clicked(look: u64, (zoomed, zen): (bool, bool), now: Instant) -> (Pose, Eye) {
    let mood = mood(zoomed, zen);
    let mut pose = Pose::default();
    pose.draw(step(Playing::LookAround, ms(look)).0, mood, true, now);
    let found = pose.eye();
    let rests = drawn(REST, mood, offset(REST, REST), ms(180));
    pose.glide_from(found, rests, now);
    (pose, found)
}

#[test]
fn a_second_click_changes_nothing() {
    for playing in ALL {
        let next = after_click(playing).unwrap_or(playing);
        assert_eq!(next, Playing::Blink, "{playing:?}");
        assert_eq!(after_click(next), None, "{playing:?}");
    }
}

#[test]
fn random_clicks_agree_with_the_model() {
    let mut pick = dice(0xc11c);
    let pauses = [0, 1, 16, 33, 34, 49, 90];
    let (mut untouched, mut changed_runs, mut hidden) = (0, 0, 0);
    for run in 0..20_000 {
        let cut = Instant::now();
        let look = pick(7_370);
        let mut mood_now = MOODS[pick(4) as usize];
        let (mut pose, found) = clicked(look, mood_now, cut);
        let mut shown = shape(found);
        let mut glide: Option<(Shape, Instant)> = Some((
            std::array::from_fn(|i| shown[i] - RESTS[kind(mood_now)][i]),
            cut,
        ));
        let (mut at, mut inactive, mut touched) = (0, false, false);
        loop {
            let was = kind(mood_now);
            match pick(16) {
                0 => inactive = true,
                1 | 2 => mood_now = MOODS[pick(4) as usize],
                _ => {}
            }
            let changed = kind(mood_now) != was;
            touched |= changed || inactive;
            let now = cut + ms(at);
            // An inactive window stops the blink, so its frame is the eye at rest.
            let playing = if inactive {
                Playing::Rest
            } else {
                Playing::Blink
            };
            let base = base(if inactive { 270 } else { at }, kind(mood_now));
            if inactive {
                glide = None;
            } else if changed {
                glide = Some((std::array::from_fn(|i| shown[i] - base[i]), now));
            }
            shown = held(match glide {
                Some((from, start)) => {
                    let left = (1.0 - (now - start).as_secs_f64() / 0.180).max(0.0);
                    std::array::from_fn(|i| base[i] + from[i] * left.powi(3))
                }
                None => base,
            });
            let what = format!("run {run}: look {look}, at {at}, {mood_now:?}, {inactive}");
            let began = pose.draw(
                step(playing, ms(at)).0,
                mood(mood_now.0, mood_now.1),
                inactive,
                now,
            );
            assert_eq!(began, changed && !inactive, "{what}");
            assert_near(pose.eye(), shown, 0.01, &what);
            let over = glide.is_none_or(|(_, start)| now - start >= ms(180));
            assert_eq!(pose.wait(now).is_none(), over, "{what}");
            if inactive || at >= 270 {
                if over {
                    assert_near(pose.eye(), RESTS[kind(mood_now)], 0.01, &what);
                }
                break;
            }
            at += pauses[pick(pauses.len() as u64) as usize];
        }
        hidden += usize::from(inactive);
        changed_runs += usize::from(touched && !inactive);
        untouched += usize::from(!touched);
    }
    assert!(
        untouched > 1_000 && changed_runs > 2_000 && hidden > 2_000,
        "{untouched} {changed_runs} {hidden}"
    );
}

/// The press cuts a look-around off, and the release, `up` ms later, changes the mood.
#[test]
fn a_press_on_a_mood_button_never_jumps() {
    let mut frames = 0;
    for look in (0..7_370).step_by(53) {
        for from in MOODS {
            for to in MOODS {
                for up in [1, 17, 60, 80, 100, 150, 200, 269] {
                    let cut = Instant::now();
                    let (mut pose, found) = clicked(look, from, cut);
                    let mut last = shape(found);
                    let what = format!("look {look}, {from:?} to {to:?} at {up}");
                    for at in 0..=450 {
                        let now = if at < up { from } else { to };
                        let eye = step(Playing::Blink, ms(at)).0;
                        pose.draw(eye, mood(now.0, now.1), false, cut + ms(at));
                        assert_near(pose.eye(), last, 3.0, &what);
                        let Eye { x, y, w, h } = pose.eye();
                        let inside = x >= 52.0 && x + w <= 204.0 && y >= 52.0 && y + h <= 154.0;
                        assert!(inside && w >= 8.0 && h >= 8.0, "{what}");
                        last = shape(pose.eye());
                        frames += 1;
                    }
                    assert_near(pose.eye(), RESTS[kind(to)], 1e-3, "after the blink");
                    assert_eq!(pose.wait(cut + ms(450)), None);
                }
            }
        }
    }
    assert_eq!(frames, 140 * 16 * 8 * 451);
}

/// The glide of a click gets no redraws of its own, so the blink's must see it to its end.
#[test]
fn late_timers_still_end_the_glide_within_11_redraws() {
    let mut pick = dice(0x1a7e);
    for run in 0..5_000 {
        let cut = Instant::now();
        let mood_now = MOODS[pick(4) as usize];
        let (mut pose, _) = clicked(pick(7_370), mood_now, cut);
        let late = [1, 2, 16, 40, 500][pick(5) as usize];
        // The redraw of the click itself, then one after each wait of the blink.
        let (mut redraws, mut at) = (1, Duration::ZERO);
        while let Some(wait) = step(Playing::Blink, at).1 {
            at += wait + ms(pick(late));
            redraws += 1;
            assert!(redraws <= 11, "run {run}");
        }
        let eye = step(Playing::Blink, at).0;
        pose.draw(eye, mood(mood_now.0, mood_now.1), false, cut + at);
        assert_eq!(pose.wait(cut + at), None, "run {run}");
        assert_near(pose.eye(), RESTS[kind(mood_now)], 1e-3, "rest");
    }
}
