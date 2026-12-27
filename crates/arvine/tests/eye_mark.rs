use arvine::gui::eye_mark::{point, step, Playing};
use arvine::logo::{blink, look_around, next_move, Eye, REST};
use std::time::Duration;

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
        (Rest, 0, REST, Some(ms(10_000))),
        (Rest, 9_999, REST, Some(ms(1))),
        (Rest, 10_000, REST, None),
        (Rest, 60_000, REST, None),
        // staying: until the next move
        (LookAround, 0, REST, Some(ms(600))),
        (LookAround, 599, REST, Some(ms(1))),
        // moving: one frame
        (LookAround, 600, look(600), Some(FRAME)),
        (LookAround, 640, look(640), Some(FRAME)),
        (LookAround, 7_369, look(7_369), Some(FRAME)),
        (LookAround, 7_370, REST, None),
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
fn the_letter_box_fills_the_16_px_canvas() {
    assert_eq!(point((40.0, 40.0)), (0.0, 0.0));
    assert_eq!(point((216.0, 216.0)), (16.0, 16.0));
    assert_eq!(point((128.0, 62.0)), (8.0, 2.0));
}
