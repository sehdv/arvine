//! Closing a tab or a pane asks first: the calls that a unit test cannot reach.

fn calls(source: &str) -> String {
    let code = source.split("#[cfg(test)]").next().unwrap_or_default();
    code.split_whitespace().collect()
}

#[test]
fn every_way_of_closing_a_tab_or_pane_can_ask() {
    for (file, source, call) in [
        (
            "tabs.rs",
            include_str!("../src/gui/tabs.rs"),
            "ask_or_close_workspace_by_id(",
        ),
        (
            "mod.rs",
            include_str!("../src/gui/mod.rs"),
            "ask_or_close_pane(",
        ),
        (
            "pane_header.rs",
            include_str!("../src/gui/pane_header.rs"),
            "ask_or_close_pane(",
        ),
        (
            "mouse.rs",
            include_str!("../src/gui/mouse.rs"),
            "ask_or_close_pane(",
        ),
    ] {
        let code = calls(source);
        assert!(code.contains(call), "{file}: {call}");
        for unasked in [".close_workspace_by_id(", ".close_pane_or_workspace("] {
            assert!(!code.contains(unasked), "{file}: {unasked}");
        }
    }
}

#[test]
fn the_x_and_the_middle_click_of_a_tab_both_ask() {
    let code = calls(include_str!("../src/gui/tabs.rs"));
    let asks = code.matches("ask_or_close_workspace_by_id(ws_id,").count();
    assert_eq!(asks, 2);
}
