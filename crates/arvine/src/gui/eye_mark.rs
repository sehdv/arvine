//! The A mark in the app: when its eye moves, and its drawing.

use std::time::{Duration, Instant};

use gpui::{
    canvas, prelude::*, px, AnyElement, App, Bounds, Context, DispatchPhase, MouseButton,
    MouseDownEvent, MouseMoveEvent, PathBuilder, Pixels, Rgba, Task, Window,
};

use crate::gui::ArvineView;
use crate::logo::{blink, look_around, next_move, Eye, BODY, REST};
use crate::motion::{reduced, starts};

/// Time between two redraws while the eye moves.
const FRAME: Duration = Duration::from_millis(33);
/// Time the eye takes to reach the shape of a new mood or a new place.
const GLIDE: Duration = Duration::from_millis(180);
/// No difference between two shapes.
const STILL: Eye = Eye {
    x: 0.0,
    y: 0.0,
    w: 0.0,
    h: 0.0,
};
/// The shape at rest while a pane is zoomed.
const ZOOMED: Eye = Eye {
    x: 113.0,
    y: 84.0,
    w: 30.0,
    h: 42.0,
};
/// The shape at rest in zen mode.
const ZEN: Eye = Eye {
    x: 88.0,
    y: 76.0,
    w: 80.0,
    h: 56.0,
};

/// What the eye does now.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Playing {
    #[default]
    Rest,
    LookAround,
    Blink,
}

/// The eye `since` the start of `playing`, and how long until it may change;
/// `None` when `playing` is over. A rest is over at once.
pub fn step(playing: Playing, since: Duration) -> (Eye, Option<Duration>) {
    let now = match playing {
        Playing::Rest => None,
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

/// Whether a press of `button` blinks.
pub fn blinks(button: MouseButton) -> bool {
    matches!(button, MouseButton::Left | MouseButton::Right)
}

/// What a click starts while `playing`; `None` leaves it be.
pub fn after_click(playing: Playing) -> Option<Playing> {
    (playing != Playing::Blink).then_some(Playing::Blink)
}

/// `old` minus `new`, field by field.
pub fn offset(old: Eye, new: Eye) -> Eye {
    Eye {
        x: old.x - new.x,
        y: old.y - new.y,
        w: old.w - new.w,
        h: old.h - new.h,
    }
}

/// What a mood adds to every shape; zoomed wins over zen.
pub fn mood(zoomed: bool, zen: bool) -> Eye {
    if zoomed {
        offset(ZOOMED, REST)
    } else if zen {
        offset(ZEN, REST)
    } else {
        STILL
    }
}

/// How far the eye looks to the side for the mouse at `x` in a window `width`
/// wide: 24 units left or right in the outer thirds, ahead in the middle one.
fn gaze(x: f32, width: f32) -> f32 {
    if x.is_nan() || !width.is_finite() || width <= 0.0 {
        return 0.0;
    }
    // f64 holds three times an f32 exactly, so the thirds meet where they should.
    let (x, width) = (f64::from(x), f64::from(width));
    if 3.0 * x < width {
        -24.0
    } else if 3.0 * x > 2.0 * width {
        24.0
    } else {
        0.0
    }
}

/// Turns `shift` to the mouse; true when it changed.
pub fn look(shift: &mut f32, x: f32, width: f32) -> bool {
    let next = gaze(x, width);
    std::mem::replace(shift, next) != next
}

/// `eye` moved `shift` to the right.
pub fn shifted(eye: Eye, shift: f32) -> Eye {
    Eye {
        x: eye.x + shift,
        ..eye
    }
}

/// The eye to draw: `eye` in `mood`, plus what is left of `glide` after `since`,
/// kept inside the letter.
pub fn drawn(eye: Eye, mood: Eye, glide: Eye, since: Duration) -> Eye {
    let left = (1.0 - since.as_secs_f32() / GLIDE.as_secs_f32())
        .max(0.0)
        .powi(3);
    let add = |eye: f32, mood: f32, glide: f32| eye + mood + glide * left;
    let w = add(eye.w, mood.w, glide.w).clamp(8.0, 152.0);
    let h = add(eye.h, mood.h, glide.h).clamp(8.0, 102.0);
    Eye {
        x: add(eye.x, mood.x, glide.x).clamp(52.0, 204.0 - w),
        y: add(eye.y, mood.y, glide.y).clamp(52.0, 154.0 - h),
        w,
        h,
    }
}

/// The eye on screen and how it gets from one mood or place to the next.
#[derive(Debug, Default, Clone, Copy)]
pub struct Pose {
    mood: Option<Eye>,
    shown: Option<Eye>,
    /// The difference that fades out, and when it began to.
    glide: Option<(Eye, Instant)>,
}

impl Pose {
    /// The eye last drawn.
    pub fn eye(&self) -> Eye {
        self.shown.unwrap_or(REST)
    }

    /// Draws `eye` in `mood` at `now`; true when a glide begins. An `inactive`
    /// window gets the new shape at once.
    pub fn draw(&mut self, eye: Eye, mood: Eye, inactive: bool, now: Instant) -> bool {
        let changed = self.mood.replace(mood).unwrap_or(STILL) != mood;
        if inactive {
            self.glide = None;
        } else if changed {
            self.turn(eye, mood, now);
        }
        let (glide, since) = self.glide.map_or((STILL, GLIDE), |(glide, start)| {
            (glide, now.saturating_duration_since(start))
        });
        self.shown = Some(drawn(eye, mood, glide, since));
        changed && !inactive
    }

    /// `draw`, but a new mood shows at once when `reduced`, which is asked only
    /// when the mood would glide.
    pub fn settle(
        &mut self,
        eye: Eye,
        mood: Eye,
        inactive: bool,
        now: Instant,
        reduced: impl FnOnce() -> bool,
    ) -> bool {
        let still = inactive || (self.mood.unwrap_or(STILL) != mood && reduced());
        self.draw(eye, mood, still, now)
    }

    /// `turn`, or when `reduced` no glide: the next `draw` shows the end at once.
    pub fn turn_unless(&mut self, eye: Eye, mood: Eye, now: Instant, reduced: bool) {
        if reduced {
            self.glide = None;
        } else {
            self.turn(eye, mood, now);
        }
    }

    /// Makes the eye glide from where it is on screen to `eye` in `mood`.
    pub fn turn(&mut self, eye: Eye, mood: Eye, now: Instant) {
        // `eye` plus `mood`, not clamped: `drawn` clamps them with the glide, so a
        // clamped end would make the first frame jump.
        self.glide_from(self.eye(), offset(eye, offset(STILL, mood)), now);
    }

    /// Makes the eye glide from `old` to `new` instead of jumping.
    pub fn glide_from(&mut self, old: Eye, new: Eye, now: Instant) {
        self.glide = Some((offset(old, new), now));
    }

    /// Time until the glide needs another redraw; `None` when it is over.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let (_, start) = self.glide?;
        GLIDE
            .checked_sub(now.saturating_duration_since(start))
            .filter(|left| !left.is_zero())
            .map(|left| left.min(FRAME))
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
    /// Where the mouse has the eye look; see `look`.
    shift: f32,
    task: Option<Task<()>>,
    pose: Pose,
    glide_task: Option<Task<()>>,
}

impl EyeMark {
    fn elapsed(&self) -> Duration {
        self.since.map_or(Duration::ZERO, |since| since.elapsed())
    }

    /// The eye to draw now, as `eye_settle` left it.
    pub(super) fn eye(&self) -> Eye {
        self.pose.eye()
    }

    /// The next wait; `None` once `playing` is over, and then the eye rests.
    fn advance(&mut self) -> Option<Duration> {
        let wait = step(self.playing, self.elapsed()).1;
        if wait.is_none() {
            self.playing = Playing::Rest;
        }
        wait
    }
}

impl ArvineView {
    pub(super) fn eye_look_around(&mut self, cx: &mut Context<Self>) {
        if self.eye.inactive || self.eye.playing != Playing::Rest {
            return;
        }
        let Some(next) = starts(Playing::LookAround, reduced()) else {
            return;
        };
        self.play_eye(next, cx);
        // Shows the start at once.
        cx.notify();
    }

    /// Blinks on a left or right press; a look-around glides into the blink.
    pub(super) fn eye_click(
        &mut self,
        down: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.eye.inactive || !blinks(down.button) {
            return;
        }
        let Some(next) = after_click(self.eye.playing) else {
            return;
        };
        let reduced = reduced();
        if self.eye.playing == Playing::LookAround {
            let mood = mood(self.zoomed_pane.is_some(), self.zen_mode);
            let rests = shifted(REST, self.eye.shift);
            // The blink's redraws outlast the glide, so it needs none of its own.
            self.eye
                .pose
                .turn_unless(rests, mood, Instant::now(), reduced);
        }
        match starts(next, reduced) {
            Some(next) => self.play_eye(next, cx),
            // Ends what began before animations were switched off.
            None => {
                self.eye.playing = Playing::Rest;
                // The glide task stays: a glide still running needs its redraws.
                self.eye.task = None;
            }
        }
        cx.notify();
    }

    /// Lets the eye glide to the third of the window the mouse is in.
    pub(super) fn eye_follow(
        &mut self,
        to: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = f32::from(window.viewport_size().width);
        if self.eye.inactive || !look(&mut self.eye.shift, f32::from(to.position.x), width) {
            return;
        }
        let mood = mood(self.zoomed_pane.is_some(), self.zen_mode);
        let eye = step(self.eye.playing, self.eye.elapsed()).0;
        let eye = shifted(eye, self.eye.shift);
        let reduced = reduced();
        self.eye
            .pose
            .turn_unless(eye, mood, Instant::now(), reduced);
        if !reduced {
            self.eye_glide(cx);
        }
        cx.notify();
    }

    /// Stops the eye in an inactive window; an active one finds it at rest.
    pub(super) fn eye_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if active != self.eye.inactive {
            return;
        }
        self.eye.inactive = !active;
        if !active {
            self.eye.playing = Playing::Rest;
            self.eye.task = None;
            self.eye.glide_task = None;
            cx.notify();
        }
    }

    /// Brings the eye up to date before a render: its animation and the mood.
    pub(super) fn eye_settle(&mut self, cx: &mut Context<Self>) {
        let mood = mood(self.zoomed_pane.is_some(), self.zen_mode);
        let eye = step(self.eye.playing, self.eye.elapsed()).0;
        let eye = shifted(eye, self.eye.shift);
        if self
            .eye
            .pose
            .settle(eye, mood, self.eye.inactive, Instant::now(), reduced)
        {
            self.eye_glide(cx);
        }
    }

    /// Redraws until the glide is over.
    fn eye_glide(&mut self, cx: &mut Context<Self>) {
        // Assigning drops, and so cancels, the glide task that ran before.
        self.eye.glide_task = Some(cx.spawn(async move |view, cx| {
            while let Ok(Some(wait)) = view.update(cx, |this, _| this.eye.pose.wait(Instant::now()))
            {
                cx.background_executor().timer(wait).await;
                if view.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    fn play_eye(&mut self, playing: Playing, cx: &mut Context<Self>) {
        self.eye.playing = playing;
        self.eye.since = Some(Instant::now());
        // Assigning drops, and so cancels, the task that ran before.
        self.eye.task = Some(cx.spawn(async move |view, cx| {
            // One update for both, so the redraw after the last wait finds the eye at rest.
            while let Ok(Some(wait)) = view.update(cx, |this, cx| {
                cx.notify();
                this.eye.advance()
            }) {
                cx.background_executor().timer(wait).await;
            }
        }));
    }
}

/// The letter A with `eye` left open, 16 x 16 px.
pub(super) fn a_mark(eye: Eye, color: Rgba) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| paint_mark(eye, color, bounds, window),
    )
    .size(px(16.))
    .into_any_element()
}

/// `a_mark` that also tells of every mouse press and move in the window.
pub(super) fn watching_mark(
    eye: Eye,
    color: Rgba,
    on_press: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_move: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            paint_mark(eye, color, bounds, window);
            // Capture sees presses that an element keeps to itself, and lets them pass.
            window.on_mouse_event(move |down: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    on_press(down, window, cx);
                }
            });
            window.on_mouse_event(move |to: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    on_move(to, window, cx);
                }
            });
        },
    )
    .size(px(16.))
    .into_any_element()
}

fn paint_mark(eye: Eye, color: Rgba, bounds: Bounds<Pixels>, window: &mut Window) {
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
}
