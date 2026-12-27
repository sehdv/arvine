//! The A mark in the app: when its eye moves, and its drawing.

use std::time::{Duration, Instant};

use gpui::{canvas, prelude::*, px, AnyElement, Context, PathBuilder, Rgba, Task};

use crate::gui::ArvineView;
use crate::logo::{blink, look_around, next_move, Eye, BODY, REST};

/// Time between two redraws while the eye moves.
const FRAME: Duration = Duration::from_millis(33);
/// Time at rest before a blink.
const REST_TIME: Duration = Duration::from_secs(10);

/// What the eye does now.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Playing {
    #[default]
    Rest,
    LookAround,
    Blink,
}

/// The eye `since` the start of `playing`, and how long until it may change;
/// `None` when `playing` is over.
pub fn step(playing: Playing, since: Duration) -> (Eye, Option<Duration>) {
    let now = match playing {
        Playing::Rest => REST_TIME
            .checked_sub(since)
            .filter(|left| !left.is_zero())
            .map(|left| (REST, left)),
        Playing::LookAround => look_around(since)
            .zip(next_move(since))
            .map(|(eye, stays)| (eye, if stays.is_zero() { FRAME } else { stays })),
        Playing::Blink => blink(since).map(|eye| (eye, FRAME)),
    };
    match now {
        Some((eye, wait)) => (eye, Some(wait)),
        None => (REST, None),
    }
}

/// A point of the 256 grid on the 16 px canvas, which the letter fills.
pub fn point((x, y): (f32, f32)) -> (f32, f32) {
    ((x - 40.0) / 11.0, (y - 40.0) / 11.0)
}

/// The mark's animation; dropping `task` stops it.
#[derive(Default)]
pub(super) struct EyeMark {
    playing: Playing,
    since: Option<Instant>,
    inactive: bool,
    task: Option<Task<()>>,
}

impl EyeMark {
    fn elapsed(&self) -> Duration {
        self.since.map_or(Duration::ZERO, |since| since.elapsed())
    }

    /// The eye to draw now.
    pub(super) fn eye(&self) -> Eye {
        step(self.playing, self.elapsed()).0
    }

    /// Goes on to what follows if `playing` is over; returns the next wait.
    fn advance(&mut self) -> Duration {
        loop {
            if let Some(wait) = step(self.playing, self.elapsed()).1 {
                return wait;
            }
            self.playing = match self.playing {
                Playing::Rest => Playing::Blink,
                Playing::LookAround | Playing::Blink => Playing::Rest,
            };
            self.since = Some(Instant::now());
        }
    }
}

impl ArvineView {
    pub(super) fn eye_look_around(&mut self, cx: &mut Context<Self>) {
        if self.eye.inactive || self.eye.playing == Playing::LookAround {
            return;
        }
        self.play_eye(Playing::LookAround, cx);
        // Shows the start at once, also when a blink was cut off.
        cx.notify();
    }

    /// Stops the eye in an inactive window; rests it anew in an active one.
    pub(super) fn eye_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if active != self.eye.inactive {
            return;
        }
        self.eye.inactive = !active;
        if active {
            self.play_eye(Playing::Rest, cx);
        } else {
            self.eye.playing = Playing::Rest;
            self.eye.task = None;
            cx.notify();
        }
    }

    fn play_eye(&mut self, playing: Playing, cx: &mut Context<Self>) {
        self.eye.playing = playing;
        self.eye.since = Some(Instant::now());
        // Assigning drops, and so cancels, the task that ran before.
        self.eye.task = Some(cx.spawn(async move |view, cx| {
            while let Ok(wait) = view.update(cx, |this, _| this.eye.advance()) {
                cx.background_executor().timer(wait).await;
                // The end of a rest changes nothing on screen.
                let woke = view.update(cx, |this, cx| {
                    if this.eye.playing != Playing::Rest {
                        cx.notify();
                    }
                });
                if woke.is_err() {
                    break;
                }
            }
        }));
    }
}

/// The letter A with `eye` left open, 16 x 16 px.
pub(super) fn a_mark(eye: Eye, color: Rgba) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let Eye { x, y, w, h } = eye;
            let open = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
            // Fills are even-odd, so the second contour is a hole.
            let mut path = PathBuilder::fill();
            for contour in [&BODY[..], &open[..]] {
                let corners: Vec<_> = contour
                    .iter()
                    .map(|&corner| {
                        let (x, y) = point(corner);
                        bounds.origin + gpui::point(px(x), px(y))
                    })
                    .collect();
                path.add_polygon(&corners, true);
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(16.))
    .into_any_element()
}
