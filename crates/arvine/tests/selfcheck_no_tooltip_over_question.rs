//! A window button's tooltip must not stay drawn over the closing question.

use std::fs;
use std::path::Path;

/// `menu.rs` without whitespace, braces or commas, so layout does not matter.
fn menu() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/menu.rs");
    squash(&fs::read_to_string(path).expect("source is readable"))
}

fn squash(source: &str) -> String {
    source
        .chars()
        .filter(|c| !c.is_whitespace() && !"{},".contains(*c))
        .collect()
}

/// The builder of the three window buttons.
fn buttons(menu: &str) -> &str {
    let from = &menu[menu.find("controls_for(os)").expect("window buttons")..];
    &from[..from.find(".child(shape)").expect("end of a button")]
}

#[test]
fn the_window_buttons_have_a_tooltip_only_while_nothing_is_asked() {
    let menu = menu();
    let buttons = buttons(&menu);
    let guarded = squash(
        ".when(self.wiring.close_ask.is_none(), |el| el.tooltip(tip_for(t, label.to_string())))",
    );
    assert!(buttons.contains(&guarded), "{buttons}");
    assert_eq!(buttons.matches(".tooltip(").count(), 1);
}
