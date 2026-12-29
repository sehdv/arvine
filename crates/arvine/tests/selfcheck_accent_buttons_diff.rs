//! Text on the diff view's primary buttons takes the theme's on-accent colour.

/// The source without any whitespace, so formatting and line endings do not matter.
fn source() -> String {
    let source = include_str!("../src/gui/edits_diff/controls.rs");
    source.split_whitespace().collect()
}

/// The text between the first `from` and the `to` after it.
fn between<'a>(source: &'a str, from: &str, to: &str) -> &'a str {
    let (_, rest) = source.split_once(from).unwrap_or(("", ""));
    rest.split_once(to).map_or("", |(part, _)| part)
}

#[test]
fn the_label_and_key_name_of_a_primary_button_are_on_accent() {
    let source = source();
    let pill = between(&source, "fnpill(", "fncomment_count(");
    assert!(pill.contains("leton_accent=t.on_accent();"));
    let primary = between(pill, "ifprimary{", "}else{");
    assert!(primary.contains(".bg(t.icon())"));
    assert!(primary.contains(".text_color(on_accent)"));
    let key = between(pill, "key_name(t,key).when(primary,", "}))");
    assert!(key.contains(".text_color(on_accent)"));
    assert!(key.contains(".border_color(on_accent.alpha(0.4))"));
}

#[test]
fn the_dropdown_background_is_never_a_text_colour() {
    let source = source();
    for (at, _) in source.match_indices("bg_dropdown()") {
        assert!(source[..at].ends_with(".bg(t."), "used at byte {at}");
    }
}
