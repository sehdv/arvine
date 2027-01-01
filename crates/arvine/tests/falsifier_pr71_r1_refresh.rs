#![allow(warnings, clippy::all)]
//! Guards for the refresh decisions a minimised window depends on.

use std::time::{Duration, Instant};

use arvine::refresh::{came_back, git_refresh_due, GIT_REFRESH_INTERVAL};

const MS: Duration = Duration::from_millis(1);

/// What a visible window did before minimised windows were paused.
#[test]
fn keeps_every_reason_for_a_visible_window_to_refresh() {
    let t0 = Instant::now();
    assert_eq!(GIT_REFRESH_INTERVAL, Duration::from_secs(30));
    let ages = [
        (Duration::ZERO, false),
        (MS, false),
        (Duration::from_secs(2), false),
        (GIT_REFRESH_INTERVAL - MS, false),
        (GIT_REFRESH_INTERVAL, true),
        (GIT_REFRESH_INTERVAL + MS, true),
        (Duration::from_secs(86_400), true),
    ];
    let mut cases = 0;
    for (age, old) in ages {
        for focus in [false, true] {
            let now = t0 + age;
            let case = format!("age {age:?}, focus gained {focus}");
            let due = |last, active| git_refresh_due(last, active, focus, now);
            assert_eq!(
                due(Some((1, t0)), Some(1)),
                old || focus,
                "same workspace, {case}"
            );
            assert!(due(Some((1, t0)), Some(2)), "workspace switch, {case}");
            // The view forgets the last refresh when the active folder changes.
            assert!(due(None, Some(1)), "folder change, {case}");
            assert!(!due(Some((1, t0)), None), "no workspace, {case}");
            assert!(!due(None, None), "no workspace and no refresh yet, {case}");
            cases += 5;
        }
    }
    assert_eq!(cases, 70);
}

/// Replays every order of eight visibility reports, repeated ones included.
#[test]
fn keeps_one_refresh_for_each_way_back_from_hidden() {
    let mut cases = 0;
    for bits in 0u32..256 {
        for start in [false, true] {
            let mut shown = start;
            let mut refreshes = 0;
            let mut story = String::from(if start { "S" } else { "h" });
            for i in 0..8 {
                let now = bits >> i & 1 == 1;
                story.push(if now { 'S' } else { 'h' });
                refreshes += usize::from(came_back(shown, now));
                shown = now;
            }
            assert_eq!(refreshes, story.matches("hS").count(), "{story}");
            cases += 1;
        }
    }
    assert_eq!(cases, 512);
}
