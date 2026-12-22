use std::time::{Duration, Instant};

use arvine::refresh::{git_refresh_due, GIT_REFRESH_INTERVAL};

#[test]
fn git_refresh_gating() {
    let t0 = Instant::now();
    let soon = t0 + Duration::from_secs(5);
    assert!(
        !git_refresh_due(None, None, true, t0),
        "no workspace, nothing to inspect"
    );
    assert!(git_refresh_due(None, Some(1), false, t0), "first run");
    assert!(
        !git_refresh_due(Some((1, t0)), Some(1), false, soon),
        "idle within 30s"
    );
    assert!(
        git_refresh_due(Some((1, t0)), Some(2), false, soon),
        "workspace switch"
    );
    assert!(
        git_refresh_due(Some((1, t0)), Some(1), true, soon),
        "focus gain"
    );
    assert!(!git_refresh_due(
        Some((1, t0)),
        Some(1),
        false,
        t0 + GIT_REFRESH_INTERVAL - Duration::from_millis(1)
    ));
    assert!(git_refresh_due(
        Some((1, t0)),
        Some(1),
        false,
        t0 + GIT_REFRESH_INTERVAL
    ));
}
