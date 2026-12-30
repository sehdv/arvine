//! Self-check for the tab row: the press wiring, which module tests cannot see.

const SOURCE: &str = include_str!("../src/gui/tabs.rs");

/// The listeners registered for `button`, each up to the end of its call.
fn presses(button: &str) -> Vec<&'static str> {
    let code = SOURCE.split("#[cfg(test)]").next().unwrap_or_default();
    let button = format!("MouseButton::{button},");
    code.split(".on_mouse_down(")
        .skip(1)
        .filter(|call| call.trim_start().starts_with(&button))
        .map(|call| call.split("}),").next().unwrap_or_default())
        .collect()
}

#[test]
fn a_close_press_stops_before_it_closes() {
    for close in ["close_workspace_by_id(", "close_peek_tab("] {
        let presses = presses("Left");
        let closing: Vec<_> = presses.iter().filter(|p| p.contains(close)).collect();
        assert!(!closing.is_empty(), "no left press calls {close}");
        for press in closing {
            let stop = press.find("cx.stop_propagation()");
            assert!(stop.is_some() && stop < press.find(close), "{press}");
        }
    }
}

#[test]
fn a_middle_press_closes() {
    for close in ["close_workspace_by_id(", "close_peek_tab("] {
        let presses = presses("Middle");
        assert!(presses.iter().any(|p| p.contains(close)), "{close}");
    }
}

#[test]
fn a_double_press_renames_and_the_new_button_opens() {
    let left = presses("Left");
    let renames = |p: &&str| p.contains("click_count >= 2") && p.contains("begin_rename(");
    assert!(left.iter().any(renames));
    assert!(left.iter().any(|p| p.contains("spawn_new_workspace(")));
}
