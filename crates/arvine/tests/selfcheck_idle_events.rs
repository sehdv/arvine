use std::time::{Duration, Instant};

use arvine::refresh::{git_refresh_due, may_refresh, GIT_REFRESH_INTERVAL};

#[test]
fn hidden_refreshes_only_what_was_never_inspected_and_shown_is_unchanged() {
    let at = Instant::now();
    let recent = at + Duration::from_secs(5);
    let old = at + GIT_REFRESH_INTERVAL;
    let table = [
        // (last, now, due while hidden)
        (None, recent, true),
        (Some((1, at)), recent, false),
        (Some((1, at)), old, false),
        (Some((2, at)), recent, true),
        (Some((2, at)), old, true),
    ];
    for (last, now, hidden) in table {
        for focus in [false, true] {
            for shown in [false, true] {
                for active in [Some(1), None] {
                    let due = git_refresh_due(last, active, focus, now);
                    let want = match (shown, active) {
                        (true, _) => due,
                        (false, Some(_)) => hidden,
                        (false, None) => false,
                    };
                    assert_eq!(
                        due && may_refresh(shown, last, active),
                        want,
                        "{last:?} {active:?} focus {focus} shown {shown}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_view_asks_both_questions() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gui/mod.rs");
    let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    let flat = src.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains(
        "if git_refresh_due(self.git_last, active, self.git_focus_gained, now) \
         && may_refresh(self.shown, self.git_last, active) {"
    ));
}
