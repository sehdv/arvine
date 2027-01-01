//! With animations switched off, every change shows at once and ends where it would have.

use std::cell::Cell;
use std::thread;
use std::time::{Duration, Instant};

use arvine::gui::eye_mark::{after_click, mood, shifted, step, Playing, Pose};
use arvine::logo::{look_around, Eye, REST};
use arvine::motion::{reduced, starts};

/// Longer than any glide or blink.
const LATER: Duration = Duration::from_secs(60);
const GLIDE: Duration = Duration::from_millis(180);
/// (zoomed, zen)
const MOODS: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];
const SHIFTS: [f32; 3] = [-24.0, 0.0, 24.0];

/// A pose at rest on screen in the mood of `from`.
fn at_rest((zoomed, zen): (bool, bool), now: Instant) -> Pose {
    let mut pose = Pose::default();
    pose.draw(REST, mood(zoomed, zen), true, now);
    pose
}

/// What an animated pose shows once its glide to `eye` in `to` is over.
fn end_of_glide(mut pose: Pose, eye: Eye, to: Eye, now: Instant) -> Eye {
    pose.turn(eye, to, now);
    // The first draw of a new mood begins its glide.
    pose.draw(eye, to, false, now);
    pose.draw(eye, to, false, now + GLIDE);
    pose.eye()
}

#[test]
fn the_system_can_be_asked_many_times_and_from_several_threads() {
    let ask = || {
        (0..1000).fold(0, |asked, _| {
            reduced();
            asked + 1
        })
    };
    let asked: Vec<_> = (0..8).map(|_| thread::spawn(ask)).collect();
    for thread in asked {
        assert_eq!(thread.join().ok(), Some(1000));
    }
    assert_eq!(ask(), 1000);
}

#[test]
fn a_movement_starts_only_with_animations_on() {
    for playing in [Playing::Rest, Playing::LookAround, Playing::Blink] {
        assert_eq!(starts(playing, false), Some(playing));
        assert_eq!(starts(playing, true), None);
    }
    assert_eq!(starts(7, false), Some(7));
    assert_eq!(starts("glide", true), None);
}

#[test]
fn with_animations_off_no_look_around_or_blink_plays() {
    let wanted = [Some(Playing::LookAround), after_click(Playing::Rest)];
    for next in wanted.into_iter().flatten() {
        let playing = starts(next, true).unwrap_or_default();
        assert_eq!(playing, Playing::Rest);
        assert_eq!(step(playing, Duration::ZERO), step(next, LATER));
    }
}

#[test]
fn a_new_mood_shows_at_once_where_the_glide_would_end() {
    let now = Instant::now();
    for from in MOODS {
        for (zoomed, zen) in MOODS {
            for shift in SHIFTS {
                let (to, eye) = (mood(zoomed, zen), shifted(REST, shift));
                let mut pose = at_rest(from, now);
                let end = end_of_glide(pose, eye, to, now);

                assert!(!pose.settle(eye, to, false, now, || true));
                assert_eq!(pose.eye(), end, "{from:?} to {to:?}, shift {shift}");
                assert_eq!(pose.wait(now), None);
            }
        }
    }
}

#[test]
fn a_followed_mouse_moves_the_eye_at_once() {
    let now = Instant::now();
    for (zoomed, zen) in MOODS {
        for shift in SHIFTS {
            let (to, eye) = (mood(zoomed, zen), shifted(REST, shift));
            let mut pose = at_rest((zoomed, zen), now);
            let end = end_of_glide(pose, eye, to, now);

            pose.turn_unless(eye, to, now, true);
            assert!(!pose.settle(eye, to, false, now, || true));
            assert_eq!(pose.eye(), end, "{to:?}, shift {shift}");
            assert_eq!(pose.wait(now), None);
        }
    }
}

#[test]
fn a_change_after_the_switch_ends_a_running_glide_on_its_target() {
    let now = Instant::now();
    let mid = now + Duration::from_millis(60);
    let (zoomed, zen) = (mood(true, false), mood(false, true));
    let mut gliding = at_rest((false, false), now);
    assert!(gliding.settle(REST, zoomed, false, now, || false));
    gliding.draw(REST, zoomed, false, mid);

    let mut new_mood = gliding;
    assert!(!new_mood.settle(REST, zen, false, mid, || true));
    assert_eq!(new_mood.eye(), end_of_glide(gliding, REST, zen, mid));
    assert_eq!(new_mood.wait(mid), None);

    let eye = shifted(REST, 24.0);
    let mut followed = gliding;
    followed.turn_unless(eye, zoomed, mid, true);
    followed.draw(eye, zoomed, false, mid);
    assert_eq!(followed.eye(), end_of_glide(gliding, eye, zoomed, mid));
    assert_eq!(followed.wait(mid), None);
}

#[test]
fn a_glide_without_a_new_change_finishes_by_itself() {
    let now = Instant::now();
    let zoomed = mood(true, false);
    let mut pose = at_rest((false, false), now);
    pose.settle(REST, zoomed, false, now, || false);
    let asked = Cell::new(0);
    let ask = || {
        asked.set(asked.get() + 1);
        true
    };

    pose.settle(REST, zoomed, false, now + Duration::from_millis(60), ask);
    assert!(pose.wait(now + Duration::from_millis(60)).is_some());
    pose.settle(REST, zoomed, false, now + GLIDE, ask);
    assert_eq!(pose.wait(now + GLIDE), None);
    assert_eq!(pose.eye(), end_of_glide(pose, REST, zoomed, now));
    assert_eq!(asked.get(), 0);
}

#[test]
fn the_setting_is_asked_only_when_a_glide_would_begin() {
    let now = Instant::now();
    let asked = Cell::new(0);
    let ask = || {
        asked.set(asked.get() + 1);
        false
    };
    let mut pose = Pose::default();
    let steps = [
        // (mood, inactive, times asked so far)
        (mood(false, false), false, 0),
        (mood(true, false), false, 1),
        (mood(true, false), false, 1),
        (mood(false, true), true, 1),
        (mood(false, false), false, 2),
    ];
    for (mood, inactive, times) in steps {
        pose.settle(REST, mood, inactive, now, ask);
        assert_eq!(asked.get(), times);
    }
}

#[test]
fn with_animations_on_the_frames_are_the_same_as_before() {
    let now = Instant::now();
    for from in MOODS {
        for (zoomed, zen) in MOODS {
            let (to, eye) = (mood(zoomed, zen), shifted(REST, -24.0));
            let mut before = at_rest(from, now);
            let mut after = before;
            for ms in [0, 33, 66, 179, 180, 400] {
                let at = now + Duration::from_millis(ms);
                assert_eq!(
                    after.settle(REST, to, false, at, || false),
                    before.draw(REST, to, false, at)
                );
                assert_eq!(after.eye(), before.eye(), "{from:?} to {to:?} at {ms}");
                assert_eq!(after.wait(at), before.wait(at));
            }
            before.turn(eye, to, now);
            after.turn_unless(eye, to, now, false);
            for ms in [0, 90, 180] {
                let at = now + Duration::from_millis(ms);
                before.draw(eye, to, false, at);
                after.draw(eye, to, false, at);
                assert_eq!(after.eye(), before.eye());
                assert_eq!(after.wait(at), before.wait(at));
            }
        }
    }
}

/// Where the eye ends for `eye` in `mood`: a new pose that never glided.
fn target(eye: Eye, mood: Eye) -> Eye {
    let mut pose = Pose::default();
    pose.draw(eye, mood, true, Instant::now());
    pose.eye()
}

fn close(a: Eye, b: Eye) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h]
        .iter()
        .all(|d| d.abs() < 0.001)
}

/// A new mood, or the mouse in another third.
#[derive(Debug, Clone, Copy)]
enum Change {
    Mood(bool, bool),
    Shift(f32),
}

/// (change, animations off, ms since the last one)
type Event = (Change, bool, u64);

#[test]
fn any_mix_of_changes_and_switches_ends_on_the_target() {
    let changes = MOODS
        .map(|(zoomed, zen)| Change::Mood(zoomed, zen))
        .into_iter()
        .chain(SHIFTS.map(Change::Shift));
    let events: Vec<Event> = changes
        .flat_map(|change| [false, true].map(|off| (change, off)))
        .flat_map(|(change, off)| [0, 60, 400].map(|ms| (change, off, ms)))
        .collect();
    let mut ran = 0;
    for &a in &events {
        for &b in &events {
            for &c in &events {
                run(&[a, b, c]);
                ran += 1;
            }
        }
    }
    assert_eq!(ran, 42 * 42 * 42);
}

/// Plays `events` on one pose the way the app does, and checks each frame.
fn run(events: &[Event]) {
    let mut now = Instant::now();
    let mut pose = at_rest((false, false), now);
    let (mut in_mood, mut shift) = (mood(false, false), 0.0);
    for &(change, off, ms) in events {
        now += Duration::from_millis(ms);
        // The frame the user sees before the change.
        pose.settle(shifted(REST, shift), in_mood, false, now, || false);
        let before = pose.eye();
        let gliding = pose.wait(now).is_some();
        let (old_mood, old_shift) = (in_mood, shift);
        match change {
            Change::Mood(zoomed, zen) => in_mood = mood(zoomed, zen),
            Change::Shift(to) => shift = to,
        }
        let (eye, moved) = (shifted(REST, shift), shift != old_shift);
        if moved {
            pose.turn_unless(eye, in_mood, now, off);
        }
        let began = pose.settle(eye, in_mood, false, now, || off);
        let changed = moved || in_mood != old_mood;

        if changed && off {
            assert!(!began, "{events:?}");
            assert_eq!(pose.eye(), target(eye, in_mood), "{events:?}");
            assert_eq!(pose.wait(now), None, "{events:?}");
        } else if changed {
            // No jump: the glide starts where the eye was.
            assert!(close(pose.eye(), before), "{events:?}");
            assert_eq!(began, in_mood != old_mood, "{events:?}");
            assert!(pose.wait(now).is_some(), "{events:?}");
        } else {
            assert!(!began, "{events:?}");
            assert_eq!(pose.eye(), before, "{events:?}");
            assert_eq!(pose.wait(now).is_some(), gliding, "{events:?}");
        }
    }
    now += GLIDE;
    let eye = shifted(REST, shift);
    pose.settle(eye, in_mood, false, now, || false);
    assert_eq!(pose.eye(), target(eye, in_mood), "{events:?}");
    assert_eq!(pose.wait(now), None, "{events:?}");
}

#[test]
fn a_click_after_the_switch_ends_a_look_around_at_rest_from_any_moment() {
    let now = Instant::now();
    let mut ran = 0;
    for ms in (0..).step_by(25) {
        let Some(shape) = look_around(Duration::from_millis(ms)) else {
            break;
        };
        for (zoomed, zen) in MOODS {
            for shift in SHIFTS {
                let (in_mood, rests) = (mood(zoomed, zen), shifted(REST, shift));
                let mut pose = at_rest((false, false), now);
                pose.draw(shifted(shape, shift), in_mood, false, now);

                pose.turn_unless(rests, in_mood, now, true);
                pose.settle(rests, in_mood, false, now, || true);
                assert_eq!(pose.eye(), target(rests, in_mood), "{ms} ms, {shift}");
                assert_eq!(pose.wait(now), None, "{ms} ms, {shift}");
                ran += 1;
            }
        }
    }
    assert!(ran > 2000, "only {ran} cases");
}
