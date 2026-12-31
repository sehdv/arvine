//! Both the tick and the write path move a comment whose pane program ended off the sent line.

const SOURCE: &str = include_str!("../src/gui/mod.rs");

/// The body of a function of the view, up to the next one, without white space.
fn body(name: &str) -> String {
    let from = SOURCE.split_once(&format!("fn {name}("));
    let body = from.and_then(|(_, rest)| rest.split_once("\n    fn "));
    let body = body.map_or("", |(body, _)| body);
    body.split_whitespace().collect()
}

/// Each part is in `body`, in this order.
fn in_order(body: &str, parts: &[&str]) {
    let mut last = 0;
    for part in parts {
        let at = body[last..].find(&part.replace(' ', ""));
        assert!(at.is_some(), "missing or out of order: {part}");
        last += at.unwrap_or_default();
    }
}

/// A missing session counts as ended, as does one with an exit code.
const ENDED: &str = "ptys.get(&pane).is_none_or(|s| s.exit_code().is_some())";

#[test]
fn both_paths_ask_the_same_thing_once() {
    for name in ["poll_dirty_events", "write_active_pty_each"] {
        let body = body(name);
        assert_eq!(body.matches("program_ended(").count(), 1, "{name}");
        assert!(body.contains(&ENDED.replace(' ', "")), "{name}");
    }
}

#[test]
fn the_write_path_asks_before_it_writes() {
    let body = body("write_active_pty_each");
    in_order(
        &body,
        &[
            "program_ended(",
            "for pane_id in targets",
            "messages.write(pane_id",
        ],
    );
}

/// A call inside a loop or an `if` of the tick or the write path would be skipped on most runs.
#[test]
fn neither_call_hides_in_a_block_that_may_not_run() {
    // The tick asks in the function body, the write path in its `if !targets.is_empty()`.
    for (name, depth) in [("poll_dirty_events", 1), ("write_active_pty_each", 2)] {
        let body = body(name);
        let before = body.split_once("program_ended(").map_or("", |(b, _)| b);
        let open = before.matches('{').count();
        let closed = before.matches('}').count();
        assert_eq!(open.checked_sub(closed), Some(depth), "{name}");
    }
}

/// After the closed panes are gone and before an ended one gets its new shell.
#[test]
fn the_tick_asks_before_it_spawns_and_redraws() {
    let body = body("poll_dirty_events");
    in_order(
        &body,
        &[
            "for pid in closed_pids",
            "dirty |=",
            "program_ended(",
            "for (ws_id, pid, cwd, launch) in missing",
            "PtySession::spawn(cfg)",
        ],
    );
}
