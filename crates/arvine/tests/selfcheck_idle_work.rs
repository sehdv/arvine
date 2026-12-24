use arvine::refresh::came_back;

/// Source with Unix line endings and single spaces, so checkouts and rustfmt do not matter.
fn flat(rel: &str) -> String {
    let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    src.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn only_the_way_back_from_minimised_counts() {
    let table = [
        // (was shown, shown, came back)
        (false, false, false),
        (false, true, true),
        (true, false, false),
        (true, true, false),
    ];
    for (was, shown, want) in table {
        assert_eq!(came_back(was, shown), want, "{was} -> {shown}");
    }
}

#[test]
fn every_timed_job_asks_whether_the_window_is_shown() {
    let view = flat("src/gui/mod.rs");
    let gates = [
        "if this.shown || this.launch_exited() { tick_wake.notify(); }",
        "if self.shown && self.last_rss_refresh.elapsed()",
        "if git_refresh_due(self.git_last, active, self.git_focus_gained, now) && may_refresh(self.shown, self.git_last, active) {",
    ];
    for gate in gates {
        assert!(view.contains(gate), "missing: {gate}");
    }
    assert_eq!(view.matches("tick_wake.notify()").count(), 1);
}

#[test]
fn coming_back_refreshes_at_once() {
    let watch = flat("src/gui/refresh.rs");
    assert!(watch.contains(
        "if came_back(this.shown, shown) { this.git_focus_gained = true; this.wake.notify(); }"
    ));
}
