use arvine::logo::{blink, is_moving, look_around, next_move, Eye, APP_MARK, BODY, REST};
use std::time::Duration;

#[test]
fn app_mark_is_literal_ar() {
    assert_eq!(APP_MARK, "Ar");
    assert_eq!(APP_MARK.len(), 2);
    assert!(APP_MARK.is_ascii());
}

const fn eye(x: f32, y: f32, w: f32, h: f32) -> Eye {
    Eye { x, y, w, h }
}

const SHUT: Eye = eye(98.0, 108.0, 60.0, 22.0);

/// (shape, ms to get there, ms to stay)
const STEPS: [(Eye, u64, u64); 12] = [
    (REST, 0, 600),
    (SHUT, 80, 70),
    (REST, 120, 700),
    (eye(119.0, 74.0, 18.0, 60.0), 200, 650),
    (REST, 160, 250),
    (eye(84.0, 78.0, 40.0, 52.0), 170, 650),
    (eye(132.0, 78.0, 40.0, 52.0), 220, 650),
    (REST, 170, 300),
    (eye(88.0, 76.0, 80.0, 56.0), 130, 850),
    (SHUT, 80, 60),
    (eye(113.0, 84.0, 30.0, 42.0), 180, 900),
    (REST, 180, 0),
];
const LOOP_MS: u64 = 7370;
const BLINK_MS: u64 = 270;
const NS: Duration = Duration::from_nanos(1);

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn fields(e: Eye) -> [f32; 4] {
    [e.x, e.y, e.w, e.h]
}

fn assert_near(got: Eye, want: Eye, limit: f32, at: Duration) {
    for (g, w) in fields(got).into_iter().zip(fields(want)) {
        assert!((g - w).abs() <= limit, "{got:?} != {want:?} at {at:?}");
    }
}

/// Halfway through a travel, eased time is 1 - 0.5^3.
fn eased_half(a: Eye, b: Eye) -> Eye {
    let f = |a: f32, b: f32| a + (b - a) * 0.875;
    eye(f(a.x, b.x), f(a.y, b.y), f(a.w, b.w), f(a.h, b.h))
}

#[test]
fn body_and_rest_are_the_drawn_shapes() {
    let body = [
        (66, 40),
        (190, 40),
        (216, 66),
        (216, 216),
        (158, 216),
        (158, 166),
        (98, 166),
        (98, 216),
        (40, 216),
        (40, 66),
    ];
    assert_eq!(BODY, body.map(|(x, y)| (x as f32, y as f32)));
    assert_eq!(REST, eye(108.0, 78.0, 40.0, 52.0));
}

#[test]
fn every_step_arrives_eases_and_stays() {
    let (mut from, mut start) = (REST, 0);
    for (to, travel, stay) in STEPS {
        let arrive = start + travel;
        if travel > 0 {
            assert_eq!(look_around(ms(start)), Some(from));
            assert!(is_moving(ms(start)));
            assert_eq!(next_move(ms(start)), Some(Duration::ZERO));
            let half = ms(start) + ms(travel) / 2;
            assert_near(
                look_around(half).unwrap_or(REST),
                eased_half(from, to),
                0.01,
                half,
            );
            let almost = ms(arrive) - NS;
            assert_near(look_around(almost).unwrap_or(REST), to, 0.01, almost);
            assert!(is_moving(almost));
        }
        assert_eq!(look_around(ms(arrive)).unwrap_or(REST), to, "at {arrive}");
        assert!(!is_moving(ms(arrive)));
        if stay > 0 {
            assert_eq!(next_move(ms(arrive)), Some(ms(stay)));
            let last = ms(arrive + stay) - NS;
            assert_eq!(look_around(last), Some(to));
            assert_eq!(next_move(last), Some(NS));
        }
        (from, start) = (to, arrive + stay);
    }
    assert_eq!(start, LOOP_MS);
}

#[test]
fn blink_shuts_stays_and_opens() {
    assert_eq!(blink(ms(0)), Some(REST));
    for at in [ms(80), ms(115), ms(150) - NS, ms(150)] {
        assert_eq!(blink(at), Some(SHUT), "at {at:?}");
    }
    for (at, want) in [
        (ms(40), eased_half(REST, SHUT)),
        (ms(80) - NS, SHUT),
        (ms(210), eased_half(SHUT, REST)),
        (ms(BLINK_MS) - NS, REST),
    ] {
        assert_near(blink(at).unwrap_or(SHUT), want, 0.01, at);
    }
    assert_eq!(blink(ms(BLINK_MS)), None);
}

#[test]
fn eye_stays_inside_the_letter_and_never_jumps() {
    type Animation = fn(Duration) -> Option<Eye>;
    let animations: [(Animation, u64); 2] = [(look_around, LOOP_MS), (blink, BLINK_MS)];
    for (animation, len) in animations {
        let mut before = REST;
        for t in 0..=len {
            let e = animation(ms(t)).unwrap_or(REST);
            assert!(fields(e).iter().all(|f| f.is_finite()), "{e:?} at {t}");
            assert!(e.w > 0.0 && e.h > 0.0, "{e:?} at {t}");
            assert!(e.x >= 52.0 && e.x + e.w <= 204.0, "{e:?} at {t}");
            assert!(e.y >= 52.0 && e.y + e.h <= 154.0, "{e:?} at {t}");
            assert_near(e, before, 3.0, ms(t));
            before = e;
        }
    }
}

#[test]
fn over_is_over_for_any_later_time() {
    for at in [ms(LOOP_MS), ms(LOOP_MS) + NS, ms(86_400_000), Duration::MAX] {
        assert_eq!(look_around(at), None);
        assert_eq!(next_move(at), None);
        assert!(!is_moving(at));
        assert_eq!(blink(at), None);
    }
    for at in [ms(BLINK_MS), ms(BLINK_MS) + NS] {
        assert_eq!(blink(at), None);
    }
}

#[test]
fn next_move_and_is_moving_agree_with_look_around() {
    for t in 0..LOOP_MS {
        let now = ms(t);
        let next = next_move(now);
        assert_eq!(is_moving(now), next == Some(Duration::ZERO), "at {t}");
        let Some(left) = next.filter(|d| !d.is_zero()) else {
            continue;
        };
        let shape = look_around(now);
        assert_eq!(look_around(now + left / 2), shape, "at {t}");
        assert_eq!(look_around(now + left - NS), shape, "at {t}");
        let then = now + left;
        assert!(is_moving(then), "at {t}");
    }
}
