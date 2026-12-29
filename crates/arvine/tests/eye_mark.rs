use arvine::gui::eye_mark::{
    after_click, blinks, drawn, look, mood, offset, point, shifted, step, Playing, Pose,
};
use arvine::logo::{blink, look_around, next_move, Eye, REST};
use gpui::{MouseButton, NavigationDirection};
use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_millis(33);

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

#[test]
fn a_step_gives_the_eye_and_the_wait_until_the_next() {
    use Playing::{Blink, LookAround, Rest};
    let look = |at: u64| look_around(ms(at)).unwrap_or(REST);
    let blinking = |at: u64| blink(ms(at)).unwrap_or(REST);
    let cases: [(Playing, u64, Eye, Option<Duration>); 13] = [
        (Rest, 0, REST, None),
        (Rest, 9_999, REST, None),
        (Rest, 10_000, REST, None),
        (Rest, 60_000, REST, None),
        // staying: until the next move
        (LookAround, 0, REST, Some(ms(600))),
        (LookAround, 599, REST, Some(ms(1))),
        // moving: one frame
        (LookAround, 600, look(600), Some(FRAME)),
        (LookAround, 640, look(640), Some(FRAME)),
        (LookAround, 6_259, look(6_259), Some(FRAME)),
        (LookAround, 6_260, REST, None),
        (Blink, 0, blinking(0), Some(FRAME)),
        (Blink, 100, blinking(100), Some(FRAME)),
        (Blink, 270, REST, None),
    ];
    for (playing, at, eye, wait) in cases {
        assert_eq!(step(playing, ms(at)), (eye, wait), "{playing:?} at {at}");
    }
}

#[test]
fn a_step_agrees_with_the_logo_at_every_millisecond() {
    for at in (0..8_000).map(ms) {
        let want = look_around(at).map(|eye| {
            let stays = next_move(at).unwrap_or_default();
            (eye, if stays.is_zero() { FRAME } else { stays })
        });
        let (eye, wait) = step(Playing::LookAround, at);
        assert_eq!(wait.map(|wait| (eye, wait)), want, "look around at {at:?}");

        let (eye, wait) = step(Playing::Blink, at);
        assert_eq!(eye, blink(at).unwrap_or(REST), "blink at {at:?}");
        assert_eq!(wait, blink(at).map(|_| FRAME), "blink at {at:?}");
    }
}

#[test]
fn only_the_left_and_right_buttons_blink() {
    let cases = [
        (MouseButton::Left, true),
        (MouseButton::Right, true),
        (MouseButton::Middle, false),
        (MouseButton::Navigate(NavigationDirection::Back), false),
        (MouseButton::Navigate(NavigationDirection::Forward), false),
    ];
    for (button, want) in cases {
        assert_eq!(blinks(button), want, "{button:?}");
    }
}

#[test]
fn from_every_start_the_eye_ends_at_rest_and_asks_for_no_more() {
    for playing in ALL {
        for start in (0..10_100).map(ms).chain([Duration::MAX]) {
            let (mut at, mut waits) = (start, 0);
            let eye = loop {
                let (eye, wait) = step(playing, at);
                let Some(wait) = wait else { break eye };
                assert!(!wait.is_zero(), "{playing:?} at {at:?}");
                at += wait;
                waits += 1;
                assert!(waits < 200, "{playing:?} from {start:?} never rests");
            };
            assert_eq!(eye, REST, "{playing:?} from {start:?}");
            assert_eq!(
                step(playing, at),
                (REST, None),
                "{playing:?} from {start:?}"
            );
        }
    }
}

#[test]
fn the_letter_box_fills_the_16_px_canvas() {
    assert_eq!(point((40.0, 40.0)), (0.0, 0.0));
    assert_eq!(point((216.0, 216.0)), (16.0, 16.0));
    assert_eq!(point((128.0, 62.0)), (8.0, 2.0));
}

const ALL: [Playing; 3] = [Playing::Rest, Playing::LookAround, Playing::Blink];
const GLIDE: u64 = 180;

fn shape(x: f32, y: f32, w: f32, h: f32) -> Eye {
    Eye { x, y, w, h }
}

/// (zoomed, zen) and the eye each mood rests with.
fn moods() -> [(bool, bool, Eye); 4] {
    let zoomed = shape(113.0, 84.0, 30.0, 42.0);
    [
        (false, false, REST),
        (true, false, zoomed),
        (false, true, shape(88.0, 76.0, 80.0, 56.0)),
        (true, true, zoomed),
    ]
}

/// The eye with no glide left.
fn settled(eye: Eye, mood: Eye) -> Eye {
    drawn(eye, mood, offset(REST, REST), ms(GLIDE))
}

fn fields(eye: Eye) -> [f32; 4] {
    [eye.x, eye.y, eye.w, eye.h]
}

fn assert_near(got: Eye, want: Eye, within: f32, what: &str) {
    for (got_at, want_at) in fields(got).into_iter().zip(fields(want)) {
        assert!(
            (got_at - want_at).abs() <= within,
            "{what}: {got:?} != {want:?}"
        );
    }
}

fn assert_inside(eye: Eye, what: &str) {
    let Eye { x, y, w, h } = eye;
    let inside = x >= 52.0 && x + w <= 204.0 && y >= 52.0 && y + h <= 154.0;
    assert!(inside && w >= 8.0 && h >= 8.0, "{what}: {eye:?}");
}

#[test]
fn every_mood_keeps_the_animations_inside_and_ends_at_its_shape() {
    for (zoomed, zen, rests) in moods() {
        let mood = mood(zoomed, zen);
        for playing in ALL {
            for at in 0..10_100 {
                let (eye, wait) = step(playing, ms(at));
                let got = settled(eye, mood);
                let what = format!("{playing:?} at {at}, zoomed {zoomed}, zen {zen}");
                assert_inside(got, &what);
                // Unclamped: the mood is the same difference on every shape.
                assert_near(offset(got, eye), offset(rests, REST), 1e-3, &what);
                if wait.is_none() {
                    assert_eq!(got, rests, "{what}");
                }
                if !zoomed && !zen {
                    assert_eq!(got, eye, "{what}");
                }
            }
        }
    }
}

#[test]
fn any_input_is_drawn_inside_the_letter() {
    let values = [-1e9, -300.0, 0.0, 1.0, 8.0, 60.0, 154.0, 300.0, 1e9];
    for a in values {
        for b in values {
            for eye in [shape(a, b, a, b), shape(a, b, b, a)] {
                for at in [0, 90, GLIDE] {
                    let got = drawn(eye, offset(REST, REST), eye, ms(at));
                    assert_inside(got, &format!("{eye:?} at {at}"));
                }
            }
        }
    }
}

/// A pose resting in `mood` with no glide left, and the time it is then.
fn resting(mood: Eye) -> (Pose, Instant) {
    let start = Instant::now();
    let mut pose = Pose::default();
    assert!(!pose.draw(REST, mood, true, start));
    (pose, start + ms(1_000))
}

#[test]
fn a_mood_change_glides_from_the_eye_on_screen() {
    for (a_zoomed, a_zen, from) in moods() {
        for (b_zoomed, b_zen, to) in moods() {
            let what = format!("{from:?} to {to:?}");
            let (a, b) = (mood(a_zoomed, a_zen), mood(b_zoomed, b_zen));
            let (mut pose, start) = resting(a);
            assert_eq!(pose.draw(REST, b, false, start), a != b, "{what}");
            assert_near(pose.eye(), from, 1e-3, &what);
            let mut last = pose.eye();
            for at in 1..=GLIDE {
                assert!(!pose.draw(REST, b, false, start + ms(at)), "{what}");
                assert_near(pose.eye(), last, 3.0, &what);
                last = pose.eye();
            }
            assert_eq!(last, to, "{what}");
        }
    }
}

#[test]
fn a_glide_stays_smooth_while_the_eye_moves_under_it() {
    for playing in [Playing::LookAround, Playing::Blink] {
        for begin in (0..7_400).step_by(37) {
            for (zoomed, zen, _) in moods() {
                let mood = mood(zoomed, zen);
                let (mut pose, start) = resting(offset(REST, REST));
                let eye = |at: u64| step(playing, ms(begin + at)).0;
                pose.draw(eye(0), offset(REST, REST), false, start);
                pose.draw(eye(0), mood, false, start);
                assert_near(pose.eye(), eye(0), 1e-3, "start");
                for at in 1..=GLIDE {
                    pose.draw(eye(at), mood, false, start + ms(at));
                    assert_inside(pose.eye(), &format!("{playing:?} {begin} + {at}"));
                }
                assert_eq!(pose.eye(), settled(eye(GLIDE), mood));
            }
        }
    }
}

#[test]
fn a_second_change_during_a_glide_does_not_jump() {
    for first in [1, 90, 179] {
        for (a_zoomed, a_zen, _) in moods() {
            for (b_zoomed, b_zen, to) in moods() {
                let (a, b) = (mood(a_zoomed, a_zen), mood(b_zoomed, b_zen));
                let (mut pose, start) = resting(mood(false, false));
                pose.draw(REST, a, false, start);
                let change = start + ms(first);
                pose.draw(REST, a, false, change);
                let shown = pose.eye();
                pose.draw(REST, b, false, change);
                assert_near(pose.eye(), shown, 1e-3, "second change");
                pose.draw(REST, b, false, change + ms(GLIDE));
                assert_eq!(pose.eye(), to);
            }
        }
    }
}

#[test]
fn a_glide_asks_for_few_redraws_and_then_none() {
    for late in [0, 1, 16, 40, 500] {
        let (mut pose, start) = resting(mood(false, false));
        assert_eq!(pose.wait(start), None);
        pose.draw(REST, mood(true, false), false, start);
        // The redraw of the change itself.
        let (mut redraws, mut now) = (1, start);
        while let Some(wait) = pose.wait(now) {
            assert!(!wait.is_zero() && wait <= FRAME);
            now += wait + ms(late);
            pose.draw(REST, mood(true, false), false, now);
            redraws += 1;
            assert!(redraws <= 7, "{late} ms late");
        }
        if late == 0 {
            assert_eq!(redraws, 7);
        }
        assert_eq!(pose.eye(), moods()[1].2);
    }
}

#[test]
fn an_inactive_window_shows_the_new_shape_at_once() {
    for (zoomed, zen, to) in moods() {
        let (mut pose, start) = resting(mood(false, false));
        assert!(!pose.draw(REST, mood(zoomed, zen), true, start));
        assert_eq!((pose.eye(), pose.wait(start)), (to, None));

        // Going inactive ends a glide half way.
        let (mut pose, start) = resting(mood(false, false));
        pose.draw(REST, mood(zoomed, zen), false, start);
        pose.draw(REST, mood(zoomed, zen), true, start + ms(90));
        assert_eq!((pose.eye(), pose.wait(start + ms(90))), (to, None));
    }
}

#[test]
fn a_click_blinks_unless_the_eye_blinks_already() {
    let cases = [
        (Playing::Rest, Some(Playing::Blink)),
        (Playing::LookAround, Some(Playing::Blink)),
        (Playing::Blink, None),
    ];
    for (playing, next) in cases {
        assert_eq!(after_click(playing), next, "{playing:?}");
    }
}

/// Cuts the eye `pose` shows off into a blink at `cut`, as a click does, and follows it.
fn assert_cut_off_is_smooth(mut pose: Pose, mood: Eye, cut: Instant, what: &str) {
    let rests = settled(REST, mood);
    let mut last = pose.eye();
    pose.glide_from(last, rests, cut);
    for at in 0..=270 {
        pose.draw(step(Playing::Blink, ms(at)).0, mood, false, cut + ms(at));
        // The first frame of the blink is the eye the click found.
        let within = if at == 0 { 1e-3 } else { 3.0 };
        assert_near(pose.eye(), last, within, what);
        assert_inside(pose.eye(), what);
        last = pose.eye();
    }
    assert_eq!(last, rests, "{what}");
}

#[test]
fn a_look_around_cut_off_at_any_time_glides_into_the_blink() {
    for (zoomed, zen, _) in moods() {
        let mood = mood(zoomed, zen);
        for at in 0..6_260 {
            let (mut pose, start) = resting(mood);
            pose.draw(step(Playing::LookAround, ms(at)).0, mood, false, start);
            let what = format!("cut at {at}, zoomed {zoomed}, zen {zen}");
            assert_cut_off_is_smooth(pose, mood, start, &what);
        }
    }
}

#[test]
fn a_cut_off_during_a_mood_glide_does_not_jump() {
    for (a_zoomed, a_zen, _) in moods() {
        for (b_zoomed, b_zen, _) in moods() {
            let (a, b) = (mood(a_zoomed, a_zen), mood(b_zoomed, b_zen));
            for at in (0..6_260).step_by(97) {
                let eye = step(Playing::LookAround, ms(at)).0;
                let (mut pose, start) = resting(a);
                pose.draw(eye, b, false, start);
                pose.draw(eye, b, false, start + ms(at % GLIDE));
                let what = format!("cut at {at} in a mood glide");
                assert_cut_off_is_smooth(pose, b, start + ms(at % GLIDE), &what);
            }
        }
    }
}

#[test]
fn a_click_asks_for_at_most_11_redraws() {
    for late in [0, 1, 16, 40, 500] {
        // The redraw of the click itself, then one after each wait of the blink.
        let (mut redraws, mut at) = (1, Duration::ZERO);
        while let Some(wait) = step(Playing::Blink, at).1 {
            at += wait + ms(late);
            redraws += 1;
            assert!(redraws <= 11, "{late} ms late");
        }
    }
}

/// Every shift the mouse can give.
const SHIFTS: [f32; 3] = [-24.0, 0.0, 24.0];

/// The f32 just below and just above the positive `x`.
fn around(x: f32) -> [f32; 2] {
    [
        f32::from_bits(x.to_bits() - 1),
        f32::from_bits(x.to_bits() + 1),
    ]
}

#[test]
fn the_mouse_gives_the_shift_of_its_third() {
    let mut cases = vec![
        (0.0, 1600.0, -24.0),
        (800.0, 1600.0, 0.0),
        (1600.0, 1600.0, 24.0),
        (-500.0, 1600.0, -24.0),
        (9_000.0, 1600.0, 24.0),
        (f32::NEG_INFINITY, 1600.0, -24.0),
        (f32::INFINITY, 1600.0, 24.0),
        (f32::NAN, 1600.0, 0.0),
        // An exact third is the middle.
        (100.0, 300.0, 0.0),
        (200.0, 300.0, 0.0),
    ];
    for width in [0.0, -0.0, -1600.0, f32::NAN, f32::INFINITY] {
        cases.extend([0.0, 800.0, -5.0].map(|x| (x, width, 0.0)));
    }
    let [below, above] = around(100.0);
    cases.extend([(below, 300.0, -24.0), (above, 300.0, 0.0)]);
    let [below, above] = around(200.0);
    cases.extend([(below, 300.0, 0.0), (above, 300.0, 24.0)]);
    for width in [1.0, 16.0, 320.0, 1281.0, 1600.0, 3840.0, 1e30] {
        let third = width / 3.0;
        cases.extend([
            (third * 0.999, width, -24.0),
            (third * 1.001, width, 0.0),
            (third * 1.999, width, 0.0),
            (third * 2.001, width, 24.0),
        ]);
    }
    for (x, width, want) in cases {
        for before in SHIFTS {
            let mut shift = before;
            let changed = look(&mut shift, x, width);
            assert_eq!((shift, changed), (want, before != want), "{x} of {width}");
        }
    }
}

#[test]
fn crossing_the_window_asks_for_2_turns_and_jitter_for_none() {
    for width in [320.0, 1281.0, 1600.0] {
        let across: Vec<f32> = (0..2_000).map(|i| i as f32 * width / 1_999.0).collect();
        let back: Vec<f32> = across.iter().rev().copied().collect();
        for moves in [across, back] {
            let mut shift = 0.0;
            look(&mut shift, moves[0], width);
            let turns = moves
                .iter()
                .filter(|&&x| look(&mut shift, x, width))
                .count();
            assert_eq!(turns, 2, "{width}");
        }
        for third in 0..3 {
            let middle = width * (2 * third + 1) as f32 / 6.0;
            let mut shift = 0.0;
            look(&mut shift, middle, width);
            for by in (-99..100).chain((-99..100).rev()) {
                let x = middle + by as f32 * width / 700.0;
                assert!(!look(&mut shift, x, width), "{x} of {width}");
            }
        }
    }
}

/// Times into each animation at which to turn the eye.
fn moments() -> impl Iterator<Item = (Playing, u64)> {
    ALL.into_iter()
        .flat_map(|playing| (0..6_300).step_by(97).map(move |at| (playing, at)))
}

#[test]
fn a_turn_starts_on_screen_and_ends_in_place() {
    for (zoomed, zen, _) in moods() {
        let mood = mood(zoomed, zen);
        for (playing, at) in moments() {
            let eye = step(playing, ms(at)).0;
            for old in SHIFTS {
                for new in SHIFTS {
                    let what = format!("{playing:?} {at}, {old} to {new}, {zoomed} {zen}");
                    let (mut pose, start) = resting(mood);
                    pose.draw(shifted(eye, old), mood, true, start);
                    let (shown, eye) = (pose.eye(), shifted(eye, new));
                    pose.turn(eye, mood, start);
                    assert!(!pose.draw(eye, mood, false, start), "{what}");
                    assert_near(pose.eye(), shown, 1e-3, &what);
                    pose.draw(eye, mood, false, start + ms(GLIDE));
                    assert_eq!(pose.eye(), settled(eye, mood), "{what}");
                }
            }
        }
    }
}

#[test]
fn a_turn_during_a_glide_does_not_jump() {
    for (a_zoomed, a_zen, _) in moods() {
        for (b_zoomed, b_zen, _) in moods() {
            let (a, b) = (mood(a_zoomed, a_zen), mood(b_zoomed, b_zen));
            for first in [1, 45, 90, 179] {
                for new in SHIFTS {
                    let (mut pose, start) = resting(a);
                    // A turn during a mood glide, then a second turn during that one.
                    pose.draw(REST, b, false, start);
                    let mut now = start;
                    for shift in [new, -new, 24.0, -24.0] {
                        now += ms(first);
                        let eye = shifted(REST, shift);
                        pose.draw(REST, b, false, now);
                        let shown = pose.eye();
                        pose.turn(eye, b, now);
                        pose.draw(eye, b, false, now);
                        assert_near(pose.eye(), shown, 1e-3, &format!("{a:?} {b:?} {shift}"));
                    }
                    pose.draw(shifted(REST, -24.0), b, false, now + ms(GLIDE));
                    assert_eq!(pose.eye(), settled(shifted(REST, -24.0), b));
                }
            }
        }
    }
}

#[test]
fn a_turn_moves_the_eye_in_small_steps_and_few_redraws() {
    for (zoomed, zen, _) in moods() {
        let mood = mood(zoomed, zen);
        for old in SHIFTS {
            for new in SHIFTS {
                let what = format!("{old} to {new}, {zoomed} {zen}");
                let (mut pose, start) = resting(mood);
                let eye = shifted(REST, new);
                pose.draw(shifted(REST, old), mood, true, start);
                pose.turn(eye, mood, start);
                let mut last = pose.eye();
                for at in 0..=GLIDE {
                    pose.draw(eye, mood, false, start + ms(at));
                    assert_near(pose.eye(), last, 1.0, &what);
                    assert_inside(pose.eye(), &what);
                    last = pose.eye();
                }
                // The redraw of the turn itself, then one after each wait.
                let (mut redraws, mut now) = (1, start);
                while let Some(wait) = pose.wait(now) {
                    now += wait;
                    redraws += 1;
                }
                assert_eq!(redraws, 7, "{what}");
            }
        }
    }
}

#[test]
fn a_mood_change_of_a_shifted_eye_does_not_jump() {
    for (a_zoomed, a_zen, _) in moods() {
        for (b_zoomed, b_zen, _) in moods() {
            let (a, b) = (mood(a_zoomed, a_zen), mood(b_zoomed, b_zen));
            for (playing, at) in moments() {
                for shift in SHIFTS {
                    let eye = shifted(step(playing, ms(at)).0, shift);
                    let (mut pose, start) = resting(a);
                    pose.draw(eye, a, true, start);
                    let shown = pose.eye();
                    pose.draw(eye, b, false, start);
                    let what = format!("{playing:?} {at}, {shift}, {a:?} to {b:?}");
                    assert_near(pose.eye(), shown, 1e-3, &what);
                }
            }
        }
    }
}

#[test]
fn every_shift_keeps_the_eye_inside_the_letter() {
    for (zoomed, zen, _) in moods() {
        let mood = mood(zoomed, zen);
        for playing in ALL {
            for at in 0..10_100 {
                let eye = step(playing, ms(at)).0;
                let unshifted = settled(eye, mood);
                for shift in SHIFTS {
                    let got = settled(shifted(eye, shift), mood);
                    let what = format!("{playing:?} at {at}, shift {shift}");
                    assert_inside(got, &what);
                    assert_eq!(
                        (got.y, got.w, got.h),
                        (unshifted.y, unshifted.w, unshifted.h)
                    );
                    let free = eye.x + mood.x + shift;
                    if (52.0..=204.0 - got.w).contains(&free) {
                        assert!((got.x - free).abs() <= 1e-3, "{what}: {got:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_shift_given_to_draw_alone_starts_no_glide() {
    for shift in SHIFTS {
        for (zoomed, zen, to) in moods() {
            let what = format!("shift {shift} to {to:?}");
            let (still, new) = (mood(false, false), mood(zoomed, zen));
            let (mut pose, start) = resting(still);
            assert!(!pose.draw(shifted(REST, shift), still, false, start));
            assert_near(pose.eye(), shifted(REST, shift), 1e-3, &what);
            assert_eq!(pose.wait(start), None, "{what}");

            // In the middle of a mood glide, against one that has no shift.
            let (mut plain, _) = resting(still);
            let (mut pose, _) = resting(still);
            plain.draw(REST, new, false, start);
            pose.draw(REST, new, false, start);
            for at in [45, 90, 180] {
                let now = start + ms(at);
                plain.draw(REST, new, false, now);
                assert!(!pose.draw(shifted(REST, shift), new, false, now));
                assert_near(pose.eye(), shifted(plain.eye(), shift), 1e-3, &what);
                assert_eq!(pose.wait(now), plain.wait(now), "{what}");
            }
        }
    }
}

#[test]
fn a_click_glide_of_a_shifted_eye_does_not_jump() {
    for shift in SHIFTS {
        for (zoomed, zen, _) in moods() {
            let mood = mood(zoomed, zen);
            for begin in (0..7_400).step_by(37) {
                let (mut pose, start) = resting(mood);
                let look_around = step(Playing::LookAround, ms(begin)).0;
                pose.draw(shifted(look_around, shift), mood, false, start);
                let shown = pose.eye();
                let rests = settled(shifted(REST, shift), mood);
                pose.glide_from(shown, rests, start);
                let blink = step(Playing::Blink, ms(0)).0;
                pose.draw(shifted(blink, shift), mood, false, start);
                assert_near(pose.eye(), shown, 1e-3, &format!("{shift} at {begin}"));
            }
        }
    }
}
