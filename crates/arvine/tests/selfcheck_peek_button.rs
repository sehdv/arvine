//! The top bar's Code Peek button. A source check; a click needs the running app.

/// The Code Peek button's part of the top bar, without whitespace.
fn button() -> String {
    let src: String = include_str!("../src/gui/menu.rs")
        .split_whitespace()
        .collect();
    let (_, bar) = src.split_once("fnrender_menubar(").expect("render_menubar");
    let (bar, _) = bar
        .split_once("fnrender_menu_dropdown(")
        .expect("the function after it");
    let (_, rest) = bar.split_once("\"tb-peek\"").expect("the button");
    // It ends where the next button starts.
    rest.split("\"tb-").next().unwrap_or(rest).to_string()
}

#[test]
fn a_click_opens_code_peek_or_goes_back_and_keeps_its_tab() {
    let button = button();
    for part in [
        "this.open_peek(cx)",
        "this.wiring.tab.leave()",
        "this.sync_pages()",
        "cx.notify()",
    ] {
        assert!(button.contains(part), "the button misses {part}");
    }
    assert!(!button.contains("close_peek_tab("), "the tab must stay");
}

#[test]
fn it_shows_the_same_waiting_number_as_the_status_bar() {
    assert!(button().contains("self.pending_number()"));
}

#[test]
fn the_number_lies_over_the_button_on_a_fill_of_its_own() {
    let button = button();
    let (_, number) = button.split_once("pending_number()").expect("the number");
    assert!(number.contains(".absolute()"), "the number takes room");
    // The bar's own fill lets the icon under the number show through in the glass looks.
    assert!(
        !number.contains("bg_menubar"),
        "the number's fill is see-through"
    );
}

#[test]
fn it_is_lit_by_what_is_shown_and_sits_beside_the_overview_button() {
    let src: String = include_str!("../src/gui/menu.rs")
        .split_whitespace()
        .collect();
    let (before, after) = src.split_once("\"tb-peek\"").expect("the button");
    let (_, lit) = before.rsplit_once("icons::CODE_PEEK,").expect("its icon");
    assert!(lit.contains("shown"), "not lit by what is shown: {lit}");
    let (_, next) = after.split_once("\"tb-").expect("a button after it");
    assert!(next.starts_with("overview\""), "not beside the Overview's");
}
