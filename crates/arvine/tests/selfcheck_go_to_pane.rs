//! Going to a pane on purpose asks for it to be brought into view: the wiring the table test
//! in `gui/canvas.rs` cannot reach.

use std::path::PathBuf;

/// The part of a source file from `from` up to the next `to`, without any whitespace.
fn part(file: &str, from: &str, to: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/gui")
        .join(file);
    let src = std::fs::read_to_string(path).unwrap();
    let src: String = src.split_whitespace().collect();
    let start = src.find(from).unwrap_or_else(|| panic!("{from}"));
    let rest = &src[start..];
    rest[..rest.find(to).unwrap_or_else(|| panic!("{to}"))].to_string()
}

fn asks(code: &str) -> bool {
    code.contains(".reveal_again()") || code.contains(".canvas_scroll.ask()")
}

#[test]
fn every_way_to_a_named_pane_asks_for_it_to_be_in_view() {
    for (file, from, to) in [
        // Leaving full size: header button, shortcut, menu and command search.
        ("mod.rs", "fntoggle_zoom(", "fncycle_workspace("),
        ("mod.rs", "PaletteAction::FocusPane(", "fnwrite_active_pty("),
        ("mod.rs", "fnjump_next_unread(", "fntoggle_zen_mode("),
        // The Overview's list.
        ("overview.rs", "mgr.focus_pane(ws_id,pid);", "cx.notify();"),
    ] {
        assert!(asks(&part(file, from, to)), "{file}: {from}");
    }
}

#[test]
fn next_unread_asks_only_when_there_is_an_unread_pane() {
    let found = part("mod.rs", "mgr.next_unread_pane()", "}drop(mgr);");
    assert!(asks(&found));
    let body = part("mod.rs", "fnjump_next_unread(", "fntoggle_zen_mode(");
    assert_eq!(
        body.matches("reveal_again").count() + body.matches("canvas_scroll.ask").count(),
        1
    );
}

#[test]
fn only_leaving_full_size_asks_not_entering_it() {
    assert!(asks(&part("mod.rs", "fntoggle_zoom(", "}else{")));
    let body = part("mod.rs", "fntoggle_zoom(", "fncycle_workspace(");
    assert_eq!(
        body.matches("reveal_again").count() + body.matches("canvas_scroll.ask").count(),
        1
    );
}

#[test]
fn a_render_starts_the_ask_after_a_focus_move_and_after_a_click() {
    // The same pane asked for again moves no focus, so both places are needed.
    let moved = part("canvas.rs", "awaited(hovered,ws.active_pane);", "return;");
    assert!(moved.contains(".take_ask()"), "{moved}");
    let same = part(
        "canvas.rs",
        "clicked.take()==Some(ws.active_pane)",
        "canvas_scroll.pending.take()",
    );
    assert!(same.contains(".take_ask()"), "{same}");
    // `reveal_again` is an ask too: a held press or a hover must not undo it.
    let again = part("canvas.rs", "fnreveal_again(", "fnreveal_focus(");
    assert!(again.contains(".ask()"), "{again}");
}

#[test]
fn an_ask_does_not_outlive_a_render_without_a_canvas() {
    let gone = part("canvas.rs", "letSome(ws)=ws.filter", "return;");
    assert!(gone.contains("canvas_scroll.asked=false;"), "{gone}");
}
