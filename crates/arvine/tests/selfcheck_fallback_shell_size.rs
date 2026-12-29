//! The plain shell that follows an exited launch is resized to its pane.
//!
//! By source: the remembered sizes belong to the window, which a test cannot open.

fn squash(s: &str) -> String {
    // Comment lines do not count: a commented-out removal is no removal.
    s.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect()
}

#[test]
fn a_dropped_session_takes_its_size_and_picture_along() {
    let source = squash(include_str!("../src/gui/mod.rs"));
    let loops = [
        ("exited", "for (ws, pid) in exited {", "let mut failures"),
        (
            "closed",
            "for pid in closed_pids {",
            "for (ws_id, pid, cwd, launch) in missing {",
        ),
    ];
    // Without the size gone, a new session in the same pane is never resized.
    let removals = [
        "ptys.remove(&pid);",
        "self.last_pty_gens.remove(&pid);",
        "self.last_pty_sizes.remove(&pid);",
        "self.cached_snapshots.remove(&pid);",
    ];
    for (name, start, end) in loops {
        let body = source
            .split_once(&squash(start))
            .and_then(|(_, rest)| rest.split_once(&squash(end)))
            .map(|(body, _)| body)
            .unwrap_or_default();
        for removal in removals {
            assert!(body.contains(&squash(removal)), "{name} loop: {removal}");
        }
    }
}
