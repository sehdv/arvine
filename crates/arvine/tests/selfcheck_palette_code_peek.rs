//! The command palette's Code Peek entry says what Code Peek does today.

use arvine::palette::{build_palette_entries, filter_palette, PaletteAction};

#[test]
fn entry_reads_as_specified_and_keeps_its_title_shortcut_and_action() {
    let entries = build_palette_entries(&[]);
    let peek: Vec<_> = entries
        .iter()
        .filter(|e| e.action == PaletteAction::CodePeek)
        .collect();
    assert_eq!(peek.len(), 1);
    assert_eq!(peek[0].title, "Open Code Peek");
    assert_eq!(
        peek[0].subtitle,
        "Read files whole, comment on lines, approve or deny commits"
    );
    assert_eq!(peek[0].shortcut, Some("Ctrl+Shift+R"));
}

#[test]
fn searching_for_what_code_peek_does_finds_it_first() {
    let entries = build_palette_entries(&[]);
    for query in [
        "comment",
        "approve",
        "  Comment ",
        "APPROVE",
        "deny",
        "whole",
        "code peek",
    ] {
        let first = filter_palette(&entries, query).first().map(|e| &e.action);
        assert_eq!(first, Some(&PaletteAction::CodePeek), "query {query:?}");
    }
}
