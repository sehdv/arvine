//! Arvine brand mark. The inner app mark is the literal text `Ar`.
//! The taskbar and README icon slot lives at `assets/arvine.ico` and `assets/arvine-icon-256.png`.
//! The A mark is a letter with an eye, in a 256 grid; its shape and motion are here, not its drawing.

use std::time::Duration;

/// Literal text rendered in the top-left titlebar/menu button.
pub const APP_MARK: &str = "Ar";

/// The eye's box in the 256 grid; `x` and `y` are its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eye {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Outline of the letter.
pub const BODY: [(f32, f32); 10] = [
    (66.0, 40.0),
    (190.0, 40.0),
    (216.0, 66.0),
    (216.0, 216.0),
    (158.0, 216.0),
    (158.0, 166.0),
    (98.0, 166.0),
    (98.0, 216.0),
    (40.0, 216.0),
    (40.0, 66.0),
];

const fn eye(x: f32, y: f32, w: f32, h: f32) -> Eye {
    Eye { x, y, w, h }
}

pub const REST: Eye = eye(108.0, 78.0, 40.0, 52.0);
const SHUT: Eye = eye(98.0, 108.0, 60.0, 22.0);
const NARROW: Eye = eye(119.0, 74.0, 18.0, 60.0);
const LEFT: Eye = eye(84.0, 78.0, 40.0, 52.0);
const RIGHT: Eye = eye(132.0, 78.0, 40.0, 52.0);
const WIDE: Eye = eye(88.0, 76.0, 80.0, 56.0);
const SMALL: Eye = eye(113.0, 84.0, 30.0, 42.0);

/// (shape, ms to get there, ms to stay)
type Step = (Eye, u64, u64);

const LOOK_AROUND: [Step; 12] = [
    (REST, 0, 600),
    (SHUT, 80, 70),
    (REST, 120, 700),
    (NARROW, 200, 650),
    (REST, 160, 250),
    (LEFT, 170, 650),
    (RIGHT, 220, 650),
    (REST, 170, 300),
    (WIDE, 130, 850),
    (SHUT, 80, 60),
    (SMALL, 180, 900),
    (REST, 180, 0),
];

const BLINK: [Step; 2] = [(SHUT, 80, 70), (REST, 120, 0)];

/// The eye at one moment of an animation.
struct Frame {
    eye: Eye,
    /// Time left on the present shape; zero while moving.
    stays: Duration,
}

/// Walks `steps`, starting from `REST`; `None` once they are over.
fn step(steps: &[Step], since: Duration) -> Option<Frame> {
    let mut from = REST;
    let mut left = since;
    for &(to, travel, stay) in steps {
        let travel = Duration::from_millis(travel);
        if left < travel {
            let t = left.as_secs_f32() / travel.as_secs_f32();
            let k = 1.0 - (1.0 - t).powi(3);
            let lerp = |a: f32, b: f32| a + (b - a) * k;
            return Some(Frame {
                eye: eye(
                    lerp(from.x, to.x),
                    lerp(from.y, to.y),
                    lerp(from.w, to.w),
                    lerp(from.h, to.h),
                ),
                stays: Duration::ZERO,
            });
        }
        left -= travel;
        let stay = Duration::from_millis(stay);
        if left < stay {
            return Some(Frame {
                eye: to,
                stays: stay - left,
            });
        }
        left -= stay;
        from = to;
    }
    None
}

/// The full look-around loop, once; `None` when it is over and the eye rests.
pub fn look_around(since: Duration) -> Option<Eye> {
    step(&LOOK_AROUND, since).map(|frame| frame.eye)
}

/// One blink from `REST` and back; `None` when it is over.
pub fn blink(since: Duration) -> Option<Eye> {
    step(&BLINK, since).map(|frame| frame.eye)
}

/// Whether `look_around` is between two shapes.
pub fn is_moving(since: Duration) -> bool {
    step(&LOOK_AROUND, since).is_some_and(|frame| frame.stays.is_zero())
}

/// How long `look_around` stays on the present shape; zero while moving, `None` when over.
pub fn next_move(since: Duration) -> Option<Duration> {
    step(&LOOK_AROUND, since).map(|frame| frame.stays)
}
