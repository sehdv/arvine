//! Command search looks like the planned prototype palette.
//! Source checks: the window code has no headless harness here.

use std::path::Path;

fn source() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/panels.rs");
    std::fs::read_to_string(path)
        .expect("read panels.rs")
        .replace("\r\n", "\n")
}

fn between(src: &str, from: &str, to: &str) -> String {
    let start = src.find(from).unwrap_or_else(|| panic!("no {from}"));
    let len = src[start..]
        .find(to)
        .unwrap_or_else(|| panic!("no {to} after {from}"));
    src[start..start + len].to_string()
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn overlay() -> String {
    between(
        &source(),
        "fn render_palette_overlay(",
        "fn render_barn_drawer(",
    )
}

fn row() -> String {
    between(&overlay(), "let row = div()", "div()\n                                    .flex_shrink_0()\n                                    .flex()\n                                    .flex_col()")
}

#[test]
fn the_row_is_one_line_with_no_border_fill_or_bar() {
    let row = squeeze(&row());
    let shortcut = row.find(".when_some(entry.shortcut").expect("shortcut");
    let own = &row[..shortcut];
    for banned in [
        "border",
        "bg_card()",
        "warm_orange",
        ".flex_col()",
        "justify_between",
    ] {
        assert!(!own.contains(banned), "row still has {banned}");
    }
    assert!(own.contains(".when(idx==selected,|el|el.bg(t.bg_card_active()))"));
    assert!(own.contains(".hover(|s|s.bg(t.bg_card_active()))"));
    assert!(!squeeze(&overlay()).contains("warm_orange"));
}

#[test]
fn the_title_is_cut_with_an_ellipsis_after_the_subtitle_gave_way() {
    let row = squeeze(&row());
    let title = between(&row, ".child(div()", ".child(flatten_line(&entry.title))");
    for need in [
        ".min_w(px(0.))",
        ".overflow_hidden()",
        ".whitespace_nowrap()",
        ".text_ellipsis()",
        "MEDIUM",
    ] {
        assert!(title.contains(need), "title lacks {need}");
    }
    assert!(!title.contains("flex_shrink_0"), "a long title must shrink");
    assert!(row.contains(".when_some(entry.shortcut,|el,sc|{el.child(div().flex_shrink_0()"));
    let subtitle = between(
        &row,
        ".child(flatten_line(&entry.title))",
        ".child(flatten_line(&entry.subtitle))",
    );
    for need in [
        ".flex_1()",
        ".min_w(px(0.))",
        ".overflow_hidden()",
        ".whitespace_nowrap()",
        ".text_ellipsis()",
        "text_muted",
    ] {
        assert!(subtitle.contains(need), "subtitle lacks {need}");
    }
}

#[test]
fn a_heading_sits_in_the_list_child_without_a_click() {
    let overlay = overlay();
    let start = overlay.find(".when_some(heading").expect("heading");
    let tail = squeeze(&overlay[start..]);
    assert!(tail.contains(".child(row)"));
    assert!(!tail.contains("on_mouse_down"), "a heading takes no click");
}

/// A column, so the card may shrink: in a row it would run past the bottom of a short window.
#[test]
fn the_card_is_wider_and_never_leaves_the_window() {
    let overlay = squeeze(&overlay());
    let backdrop = between(&overlay, ".id(\"palette-backdrop\")", ".on_scroll");
    for need in [
        ".flex().flex_col().items_center()",
        ".px(px(12.)).pt(px(64.))",
    ] {
        assert!(backdrop.contains(need), "backdrop lacks {need}");
    }
    for banned in ["justify_center", "items_start"] {
        assert!(!backdrop.contains(banned), "backdrop has {banned}");
    }
    let card = between(&overlay, ".id(\"palette-card\")", ".child(sheen");
    for need in [
        ".w(px(640.)).max_w_full().max_h(px(520.)).min_h(px(0.))",
        ".border_color(t.border())",
    ] {
        assert!(card.contains(need), "card lacks {need}");
    }
    assert!(!card.contains(".p(") && !card.contains(".gap("));
    assert!(overlay.contains(".id(\"palette-list\").min_h(px(0.))"));
    assert!(overlay.contains(".border_b_1()"));
    assert!(!overlay.contains(".h(px(1.))"), "the divider line is gone");
}

/// A pane title is set by the program in the pane: a line break in it must not split the row.
#[test]
fn no_text_from_outside_can_break_the_row_in_two() {
    let row = squeeze(&row());
    for text in ["entry.title", "entry.subtitle"] {
        assert!(row.contains(&format!(".child(flatten_line(&{text}))")));
        assert!(!row.contains(&format!(".child({text})")));
    }
}

#[test]
fn every_action_has_its_own_icon() {
    let icons = squeeze(&between(&source(), "fn palette_icon(", "\n}"));
    for (action, icon) in [
        ("NewWorkspace", "PLUS"),
        ("NewWorktree", "BRANCH"),
        ("SplitRight", "SPLIT_RIGHT"),
        ("SplitDown", "SPLIT_DOWN"),
        ("ToggleBarn", "BARN"),
        ("ToggleDiff", "DIFF"),
        ("CodePeek", "CODE_PEEK"),
        ("ToggleGlass", "GLASS"),
        ("ToggleSync", "SYNC"),
        ("ToggleZoom", "ZOOM"),
        ("ToggleZen", "ZEN"),
        ("NextUnread", "DOT"),
        ("CopyBuffer", "FILE_TEXT"),
        ("ScrollBottom", "ARROW_RIGHT"),
        ("ClosePane", "CLOSE"),
        ("FocusWorkspace(_)", "SIDEBAR"),
        ("FocusPane(..)", "SOLID"),
    ] {
        let arm = format!("PaletteAction::{action}=>icons::{icon},");
        assert!(icons.contains(&arm), "missing {arm}");
    }
    assert!(!icons.contains("_=>"), "no wildcard arm");
    assert!(icons.contains("*action==PaletteAction::ScrollBottom"));
    assert!(icons.contains("rotate(turns(0.25))"));
}
