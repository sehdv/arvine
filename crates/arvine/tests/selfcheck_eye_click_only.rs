//! The eye blinks on a left or right press and at no other time.

use arvine::gui::eye_mark::{after_click, blinks, mood, step, Playing, Pose};
use arvine::logo::REST;
use gpui::{MouseButton, NavigationDirection};
use std::time::{Duration, Instant};

const BUTTONS: [MouseButton; 5] = [
    MouseButton::Left,
    MouseButton::Right,
    MouseButton::Middle,
    MouseButton::Navigate(NavigationDirection::Back),
    MouseButton::Navigate(NavigationDirection::Forward),
];

#[test]
fn random_presses_and_pauses_blink_only_on_left_or_right() {
    let mut seed = 0x9e37_79b9_u64;
    let mut pick = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let pauses = [0, 1, 33, 90, 270, 600, 7_000, 10_000, 60_000, 3_600_000];
    let mut now = Instant::now();
    let (mut playing, mut since) = (Playing::Rest, now);
    let mut pose = Pose::default();
    let (mut blinked, mut ignored) = (0, 0);
    for run in 0..100_000 {
        now += Duration::from_millis(pauses[pick(pauses.len() as u64) as usize]);
        // What ran is over; nothing else starts by itself.
        if step(playing, now - since).1.is_none() {
            (playing, since) = (Playing::Rest, now);
            assert_eq!(step(playing, Duration::ZERO), (REST, None), "{run}");
        }
        match pick(8) {
            0..=4 => {
                let button = BUTTONS[pick(5) as usize];
                let left_or_right = matches!(button, MouseButton::Left | MouseButton::Right);
                assert_eq!(blinks(button), left_or_right, "{button:?}");
                match after_click(playing).filter(|_| blinks(button)) {
                    Some(next) => {
                        assert!(left_or_right && playing != Playing::Blink, "{run}");
                        assert_eq!(next, Playing::Blink, "{run}");
                        (playing, since) = (next, now);
                        blinked += 1;
                    }
                    None => ignored += 1,
                }
            }
            5 if playing == Playing::Rest => (playing, since) = (Playing::LookAround, now),
            _ => {}
        }
        let (eye, wait) = step(playing, now - since);
        let zoomed = pick(2) == 0;
        pose.draw(eye, mood(zoomed, pick(2) == 0), pick(8) == 0, now);
        if playing == Playing::Rest {
            assert_eq!((eye, wait), (REST, None), "{run}");
        }
    }
    assert!(blinked > 1_000 && ignored > 1_000, "{blinked} {ignored}");
}
