//! Every key, paste and drop is written through the comment messages, so Enter drops the bar.

/// The body of `write_active_pty_each`, up to the next function.
fn write_path() -> &'static str {
    let source = include_str!("../src/gui/mod.rs");
    let from = source.split_once("fn write_active_pty_each(");
    let body = from.and_then(|(_, rest)| rest.split_once("\n    fn "));
    body.map_or("", |(body, _)| body)
}

#[test]
fn the_write_path_goes_through_the_comment_messages() {
    let body = write_path();
    assert!(body.contains("messages = &mut self.wiring.edits.messages;"));
    assert_eq!(body.matches("messages.write(pane_id").count(), 1);
    assert_eq!(body.matches("write_input(").count(), 1);
    assert!(body.contains("|b| session.write_input(b)"));
}

#[test]
fn a_hidden_terminal_still_gets_nothing() {
    let body = write_path();
    let hidden = body.find("if self.wiring.tab.shown()");
    let write = body.find("write_input(");
    assert!(hidden.is_some() && hidden < write);
}

/// Enter only comes from the key handler, which has to redraw for the bar to go.
#[test]
fn a_typed_key_redraws_after_it_is_written() {
    let source = include_str!("../src/gui/mod.rs");
    let source: String = source.split_whitespace().collect();
    assert!(source.contains("self.write_active_pty(&bytes);cx.notify();"));
}
