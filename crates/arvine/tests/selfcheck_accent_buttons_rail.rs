//! The text on the primary pill beside the diff takes the theme's on-accent colour.

/// The rail's source above its own tests, without comment lines.
fn source() -> String {
    let all = include_str!("../src/gui/edits_rail.rs");
    let code = all.split("#[cfg(test)]").next().unwrap_or_default();
    code.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn pill_look(source: &str) -> &str {
    let from = source
        .split("fn pill_look(")
        .nth(1)
        .expect("pill_look is in the rail");
    from.split("\nfn ").next().unwrap_or_default()
}

#[test]
fn pill_look_takes_on_accent() {
    let source = source();
    let body = pill_look(&source);
    for wanted in [
        "t.on_accent()",
        "(t.bg_card(), t.border(), t.text_primary())",
        ".text_color(text)",
    ] {
        assert!(body.contains(wanted), "pill_look lost {wanted}");
    }
}

#[test]
fn the_rail_does_not_pick_colours_by_theme() {
    let source = source();
    pill_look(&source);
    for banned in ["t.light", "t.bg_dropdown()"] {
        assert!(!source.contains(banned), "the rail has {banned}");
    }
}
