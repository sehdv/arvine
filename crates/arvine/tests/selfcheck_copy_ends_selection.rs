//! Copying ends the selection, and a drag ends when its release was missed.

fn squash(s: &str) -> String {
    s.split_whitespace().collect()
}

fn source() -> String {
    squash(include_str!("../src/gui/mouse.rs"))
}

/// The source from `from` up to the next `to`.
fn between(from: &str, to: &str) -> String {
    let source = source();
    let body = source
        .split_once(&squash(from))
        .and_then(|(_, rest)| rest.split_once(&squash(to)));
    assert!(body.is_some(), "not found: {from} .. {to}");
    body.map_or_else(String::new, |(body, _)| body.to_string())
}

#[test]
fn both_copy_ways_end_the_selection() {
    let copy = between("fn copy_selection(&mut self", "fn copy_selection_or_buffer");
    assert!(copy.contains(&squash("self.mouse.take_copy(&self.cached_snapshots)")));
    // Repainted before the early return, so a mark of blanks disappears too.
    let repaint = copy.find(&squash("cx.notify();"));
    assert!(repaint.is_some() && repaint < copy.find(&squash("return false;")));

    let shortcut = between("fn copy_selection_or_buffer", "fn open_context_menu");
    assert!(shortcut.contains(&squash("if !self.copy_selection(cx)")));
    let menu = between("MenuAction::Copy =>", "MenuAction::Paste =>");
    assert!(menu.contains(&squash("self.copy_selection(cx);")));
    // No second way to the clipboard that would keep the selection.
    assert_eq!(source().matches(".write_to_clipboard(").count(), 1);
    assert_eq!(source().matches(".extract(").count(), 1);
}

#[test]
fn a_move_asks_for_the_missed_release_before_hover_focus() {
    let moved = between("fn mouse_move(", "fn mouse_up_left");
    let ask = squash("if self.mouse.missed_release(ev.pressed_button) { self.mouse_up_left(cx); }");
    let asked = moved.find(&ask);
    assert!(asked.is_some());
    // `selecting` must already see the ended drag.
    assert!(asked < moved.find(&squash("let selecting =")));
    assert!(asked < moved.find("should_hover_focus("));
}
