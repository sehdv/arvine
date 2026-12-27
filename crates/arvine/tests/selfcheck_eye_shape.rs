//! Attack tests for the eye's motion: an absolute timeline in f64 is compared with the
//! module at whole, sub-millisecond and boundary times.

use arvine::logo::{blink, is_moving, look_around, next_move, Eye};
use std::time::Duration;

type Shape = [f64; 4];

const REST: Shape = [108.0, 78.0, 40.0, 52.0];
const SHUT: Shape = [98.0, 108.0, 60.0, 22.0];

/// (shape, ms to get there, ms to stay)
const LOOK: [(Shape, u64, u64); 12] = [
    (REST, 0, 600),
    (SHUT, 80, 70),
    (REST, 120, 700),
    ([119.0, 74.0, 18.0, 60.0], 200, 650),
    (REST, 160, 250),
    ([84.0, 78.0, 40.0, 52.0], 170, 650),
    ([132.0, 78.0, 40.0, 52.0], 220, 650),
    (REST, 170, 300),
    ([88.0, 76.0, 80.0, 56.0], 130, 850),
    (SHUT, 80, 60),
    ([113.0, 84.0, 30.0, 42.0], 180, 900),
    (REST, 180, 0),
];
const BLINK: [(Shape, u64, u64); 2] = [(SHUT, 80, 70), (REST, 120, 0)];
const MS: u64 = 1_000_000;

/// The shape and the nanoseconds left on it (zero while moving) at `t` nanoseconds.
fn expected(steps: &[(Shape, u64, u64)], t: u64) -> Option<(Shape, u64)> {
    let (mut from, mut start) = (REST, 0);
    for &(to, travel, stay) in steps {
        let arrive = start + travel * MS;
        let leave = arrive + stay * MS;
        if (start..arrive).contains(&t) {
            let rest = 1.0 - (t - start) as f64 / (arrive - start) as f64;
            let k = 1.0 - rest * rest * rest;
            return Some((std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k), 0));
        }
        if (arrive..leave).contains(&t) {
            return Some((to, leave - t));
        }
        (from, start) = (to, leave);
    }
    None
}

/// Every 0.25 ms or so (never on a round number), and each boundary with its neighbours.
fn times(steps: &[(Shape, u64, u64)]) -> Vec<u64> {
    let mut at = 0;
    let mut times = vec![0];
    for &(_, travel, stay) in steps {
        for part in [travel, stay] {
            at += part * MS;
            times.extend([at.saturating_sub(1), at, at + 1]);
        }
    }
    times.extend((0..at + 20 * MS).step_by(249_989));
    times.sort_unstable();
    times.dedup();
    times
}

fn assert_shape(got: Option<Eye>, want: Option<(Shape, u64)>, t: u64) {
    assert_eq!(got.is_some(), want.is_some(), "{got:?} at {t} ns");
    if let (Some(e), Some((shape, _))) = (got, want) {
        for (g, w) in [e.x, e.y, e.w, e.h].into_iter().zip(shape) {
            assert!(
                (f64::from(g) - w).abs() < 0.001,
                "{e:?} != {shape:?} at {t} ns"
            );
        }
    }
}

#[test]
fn look_around_matches_the_timeline_at_any_time() {
    let times = times(&LOOK);
    assert!(times.len() > 29_000, "{}", times.len());
    for &t in &times {
        let now = Duration::from_nanos(t);
        let want = expected(&LOOK, t);
        assert_shape(look_around(now), want, t);
        let left = want.map(|(_, left)| Duration::from_nanos(left));
        assert_eq!(next_move(now), left, "at {t} ns");
        assert_eq!(is_moving(now), left == Some(Duration::ZERO), "at {t} ns");
    }
}

#[test]
fn blink_matches_the_timeline_at_any_time() {
    let times = times(&BLINK);
    assert!(times.len() > 1_100, "{}", times.len());
    for &t in &times {
        assert_shape(blink(Duration::from_nanos(t)), expected(&BLINK, t), t);
    }
}

#[test]
fn answers_do_not_depend_on_the_order_of_the_questions() {
    let ask = |t: &u64| {
        let now = Duration::from_nanos(*t);
        (look_around(now), blink(now), next_move(now), is_moving(now))
    };
    let mut times = times(&LOOK);
    let forward: Vec<_> = times.iter().map(ask).collect();
    times.reverse();
    let mut backward: Vec<_> = times.iter().map(ask).collect();
    backward.reverse();
    assert_eq!(forward, backward);
}

#[test]
fn the_loop_never_starts_again() {
    let loop_ms = 7370;
    let mut later: Vec<Duration> = (1..2000)
        .map(|n| Duration::from_millis(n * loop_ms))
        .collect();
    later.extend((0..64).map(|bit| Duration::from_millis(loop_ms.saturating_add(1 << bit))));
    later.extend((13..64).map(|bit| Duration::from_secs(1 << bit)));
    later.extend([Duration::from_secs(u64::MAX), Duration::MAX]);
    assert_eq!(later.len(), 1999 + 64 + 51 + 2);
    for now in later {
        assert_eq!(look_around(now), None, "at {now:?}");
        assert_eq!(blink(now), None, "at {now:?}");
        assert_eq!(next_move(now), None, "at {now:?}");
        assert!(!is_moving(now), "at {now:?}");
    }
}
