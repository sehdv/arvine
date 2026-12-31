//! Splitting a pane and resizing the root split, from whichever `gui` file holds them.

use std::path::Path;

/// The body of `fn name`, without comments and white space.
fn body(name: &str) -> String {
    let gui = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui");
    let mut code = String::new();
    for entry in std::fs::read_dir(gui).expect("src/gui") {
        let path = entry.expect("gui entry").path();
        if path.extension().is_some_and(|e| e == "rs") {
            let source = std::fs::read_to_string(&path).expect("gui source");
            for line in source.lines() {
                let line = line.split("//").next().unwrap_or_default();
                code.extend(line.split_whitespace());
            }
        }
    }
    let found: Vec<&str> = code.split(&format!("fn{name}(")).skip(1).collect();
    assert_eq!(found.len(), 1, "one fn {name}");
    let mut depth = 0;
    for (at, c) in found[0].char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth == 1 => return found[0][..=at].to_string(),
            '}' => depth -= 1,
            _ => {}
        }
    }
    panic!("fn {name} never ends");
}

/// Each step is there once, and they come in this order.
fn assert_in_order(name: &str, steps: &[&str]) {
    let body = body(name);
    let mut last = 0;
    for step in steps {
        assert_eq!(body.matches(step).count(), 1, "{name}: {step}");
        let at = body.find(step).unwrap_or_default();
        assert!(at >= last, "{name}: {step} comes too early");
        last = at;
    }
}

#[test]
fn a_split_goes_to_the_active_pane_of_the_active_workspace() {
    assert_in_order(
        "split_active",
        &[
            "mgr.active_workspace_id()",
            "mgr.workspace(ws_id).map(|w|(ws_id,w.active_pane))",
            "ifletSome((ws_id,pane_id))=target{",
            "self.split_pane_by_id(ws_id,pane_id,axis,window,cx);",
        ],
    );
}

/// The poll locks the manager too, so the lock has to be gone before it.
#[test]
fn a_split_lets_go_of_the_manager_before_the_poll() {
    assert_in_order(
        "split_pane_by_id",
        &[
            "mgr.split_pane(ws_id,pane_id,axis)",
            "drop(mgr);",
            "self.poll_dirty_events();",
            "window.focus(&self.focus_handle,cx);",
            "cx.notify();",
        ],
    );
}

/// Nothing else may end a split or a resize early, or the steps above never run.
#[test]
fn the_only_early_exit_is_the_shown_tab_guard_before_the_lock() {
    for (name, exits) in [
        ("split_active", 0),
        ("split_pane_by_id", 1),
        ("adjust_root_ratio", 1),
    ] {
        let body = body(name);
        assert_eq!(body.matches("return").count(), exits, "{name}: {body}");
        if exits == 1 {
            let guard = "{ifself.wiring.tab.shown(){return;}letmutmgr=self.manager.lock()";
            assert_eq!(body.matches(guard).count(), 1, "{name}: {body}");
        }
    }
}

#[test]
fn a_resize_steps_from_the_current_ratio_and_stays_in_bounds() {
    assert_in_order(
        "adjust_root_ratio",
        &[
            "mgr.active_workspace_id()",
            "and_then(|w|w.layout.ratio())",
            "mgr.resize_root(ws_id,(cur+delta).clamp(0.15,0.85))",
            "drop(mgr);",
            "cx.notify();",
        ],
    );
}
