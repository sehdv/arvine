use arvine::gui::eye_mark::{point, step, Playing};
use arvine::logo::{blink, look_around, Eye, BODY, REST};
use std::time::Duration;

const NS: Duration = Duration::from_nanos(1);
const ALL: [Playing; 3] = [Playing::Rest, Playing::LookAround, Playing::Blink];

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// What the logo says the eye is, `at` into `playing`.
fn logo_eye(playing: Playing, at: Duration) -> Eye {
    match playing {
        Playing::Rest => REST,
        Playing::LookAround => look_around(at).unwrap_or(REST),
        Playing::Blink => blink(at).unwrap_or(REST),
    }
}

/// Follows the waits from `from`, waking `late` each time, until over; returns how many.
fn walk(playing: Playing, from: Duration, late: Duration) -> usize {
    let mut at = from;
    for waits in 0..200 {
        let (eye, wait) = step(playing, at);
        assert_eq!(
            eye,
            logo_eye(playing, at),
            "{playing:?} at {at:?} from {from:?}"
        );
        let Some(wait) = wait else {
            assert_eq!(eye, REST, "{playing:?} ends at {at:?} from {from:?}");
            return waits;
        };
        assert!(!wait.is_zero(), "{playing:?} at {at:?} from {from:?}");
        at += wait + late;
    }
    panic!("{playing:?} from {from:?} never rests");
}

#[test]
fn every_start_reaches_rest_without_a_zero_wait() {
    // Every whole millisecond, so every step edge, and 1 ns either side.
    let mut starts: Vec<Duration> = (0..=10_001)
        .flat_map(|at| [ms(at).saturating_sub(NS), ms(at), ms(at) + NS])
        .collect();
    starts.extend([ms(1_000_000), Duration::MAX]);
    assert_eq!(starts.len(), 3 * 10_002 + 2);
    for playing in ALL {
        for &from in &starts {
            walk(playing, from, Duration::ZERO);
        }
    }
}

#[test]
fn an_animation_asks_for_few_redraws_also_when_timers_are_late() {
    // One redraw per wait, and one when it starts.
    for late in [0, 1, 15, 16, 40, 500, 60_000] {
        let look = walk(Playing::LookAround, Duration::ZERO, ms(late)) + 1;
        let blink = walk(Playing::Blink, Duration::ZERO, ms(late)) + 1;
        assert!(look <= 75, "{look} redraws, {late} ms late");
        assert!(blink <= 11, "{blink} redraws, {late} ms late");
    }
    // On time, every move is drawn more than once.
    assert!(walk(Playing::LookAround, Duration::ZERO, Duration::ZERO) > 30);
    assert!(walk(Playing::Blink, Duration::ZERO, Duration::ZERO) > 3);
}

#[test]
fn a_rest_is_one_wait_of_ten_seconds() {
    let ten = Duration::from_secs(10);
    assert_eq!(step(Playing::Rest, Duration::ZERO), (REST, Some(ten)));
    assert_eq!(step(Playing::Rest, ten - NS), (REST, Some(NS)));
    assert_eq!(step(Playing::Rest, ten), (REST, None));
    assert_eq!(step(Playing::Rest, Duration::MAX), (REST, None));
    assert_eq!(walk(Playing::Rest, Duration::ZERO, Duration::ZERO), 1);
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
fn every_frame_leaves_a_hole_inside_the_letter() {
    let mut frames = 0;
    for playing in ALL {
        for at in 0..8_000 {
            let (Eye { x, y, w, h }, _) = step(playing, ms(at));
            // A corner outside the letter would be filled, not open.
            for corner in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
                assert!(in_letter(corner), "{playing:?} at {at}: {corner:?}");
                let (px, py) = point(corner);
                assert!(px > 0.0 && px < 16.0 && py > 0.0 && py < 16.0, "{corner:?}");
            }
            // The notch under the eye would cross its lower edge.
            assert!(y + h < 166.0, "{playing:?} at {at}");
            frames += 1;
        }
    }
    assert_eq!(frames, 24_000);
}

#[test]
fn the_whole_letter_maps_onto_the_canvas() {
    let drawn: Vec<(f32, f32)> = BODY.iter().map(|&corner| point(corner)).collect();
    for (low, high) in [
        drawn
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.0), h.max(p.0))),
        drawn
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.1), h.max(p.1))),
    ] {
        assert_eq!((low, high), (0.0, 16.0));
    }
}
