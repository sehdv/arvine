//! A pane whose output waits behind a selection says so, and its header pills let it go on.

#[test]
fn the_header_says_paused_and_both_pills_end_the_selection() {
    let squash = |s: &str| s.split_whitespace().collect::<String>();
    let source = squash(include_str!("../src/gui/pane_header.rs"));
    let header = source
        .split_once(&squash("fn render_pane_header"))
        .and_then(|(_, rest)| rest.split_once("#[cfg(test)]"))
        .map(|(header, _)| header)
        .unwrap_or_default();
    // The header asks itself; the "Paused" pill stands before the "live" pill.
    let steps = [
        "let paused = paused(",
        "pid, self.mouse.selection,",
        "self.cached_snapshots.get(&pid)",
        "self.last_pty_gens.get(&pid)",
        ".when(paused,",
        "Text is selected. Copy it or press a key to go on.",
        "cx.stop_propagation(); this.mouse.selection = None; cx.notify();",
        ".child(\"Paused\")",
        ".when(scrollback > 0,",
        "cx.stop_propagation();",
        "this.mouse.selection = None;",
        "s.scroll_to_bottom();",
        "· live",
    ];
    let mut rest = header;
    for step in steps {
        let found = rest.split_once(&squash(step));
        assert!(found.is_some(), "missing or out of order: {step}");
        rest = found.map_or("", |(_, after)| after);
    }
    assert_eq!(header.matches(&squash("mouse.selection = None")).count(), 2);
}
