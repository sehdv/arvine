use super::opacity_at;

/// The same rule said the other way round: one step for every 51st of the track at or
/// before the pointer.
fn steps_passed(x: f64, left: f64, width: f64) -> u8 {
    let passed = (1..=50u8).filter(|k| x - left >= f64::from(*k) * width / 51.);
    passed.count() as u8 * 2
}

#[test]
fn every_x_on_and_off_many_tracks_gives_the_step_it_is_over() {
    let mut cases = 0;
    for width in [
        1.5f32, 51., 76., 106., 106.67, 160., 173.3, 255., 999.9, 1e5,
    ] {
        for left in [-300f32, 0., 0.5, 417.25, 1e4] {
            let mut last = 0;
            // From a whole track before to a whole track after, a quarter step at a time,
            // staying off the boundaries, where f32 may fall either way.
            for quarter in -204..408 {
                let x = left + (quarter as f32 + 0.5) / 4. * width / 51.;
                let got = opacity_at(x, left, width);
                let want = steps_passed(x.into(), left.into(), width.into());
                // A narrow track far from 0 has less f32 than a quarter step.
                if width >= 51. {
                    assert_eq!(got, Some(want), "x {x} left {left} width {width}");
                }
                let got = got.expect("a track with width");
                assert!(
                    got <= 100 && got % 2 == 0 && got >= last,
                    "{x} {left} {width}"
                );
                last = got;
                cases += 1;
            }
            assert_eq!(last, 100, "{left} {width}");
        }
    }
    assert_eq!(cases, 10 * 5 * 612);
}

#[test]
fn broken_numbers_never_panic_or_leave_the_range() {
    let odd = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
        f32::MIN_POSITIVE,
        -0.,
        0.,
        100.,
    ];
    for x in odd {
        for left in odd {
            for width in odd {
                let got = opacity_at(x, left, width);
                assert_eq!(got.is_some(), width > 0., "{x} {left} {width}");
                assert!(
                    got.is_none_or(|p| p <= 100 && p % 2 == 0),
                    "{x} {left} {width}"
                );
            }
        }
    }
}

/// The layout snaps the steps to device pixels, so a painted centre is not the exact one.
/// The track is never under 102px: the control is at least 160px wide.
#[test]
fn a_press_and_a_drag_at_a_painted_step_centre_agree() {
    let mut cases = 0;
    for scale in [1f32, 1.25, 1.5, 1.75, 2.] {
        for tenth in (1020..10_000).step_by(7) {
            let (left, width) = (233.4f32, tenth as f32 / 10.);
            let edge = |k: u8| ((left + f32::from(k) * width / 51.) * scale).round() / scale;
            for step in 0..=50u8 {
                let x = (edge(step) + edge(step + 1)) / 2.;
                let got = opacity_at(x, left, width);
                assert_eq!(got, Some(step * 2), "width {width} scale {scale}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 5 * 1283 * 51);
}
