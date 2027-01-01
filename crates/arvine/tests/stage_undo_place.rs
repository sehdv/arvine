//! Where the undo button stands on the staging page.

/// The page draws in the order of its source, so what is written before the button is above it
/// and moves it when it appears or goes. A refusal does both, and must stand below.
// shortcut: reads the source, as no test can draw the page; use a drawn one once it can.
#[test]
fn a_refusal_is_drawn_below_the_undo_button() {
    let source = include_str!("../src/gui/stage_page.rs");
    let (_, drawn) = source
        .split_once("impl Render for StagePage")
        .expect("the page's render");
    let (drawn, _) = drawn.split_once("impl ArvineView").expect("its end");
    let at = |part: &str| {
        let found: Vec<usize> = drawn.match_indices(part).map(|(at, _)| at).collect();
        assert_eq!(found.len(), 1, "{part}");
        found[0]
    };
    let button = at("self.undo_line(");
    assert!(button < at("self.page.note()"), "the refusal is above");
    assert!(button < at(".child(area)"), "one line above the area");
}
