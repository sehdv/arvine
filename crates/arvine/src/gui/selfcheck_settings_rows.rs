//! Attack tests for `settings_rows`: many queries against a second matcher, and every
//! key label pressed against the real key mapping.

use gpui::AssetSource;

use super::*;
use crate::shortcuts::leader_action;
use crate::terminal_input::{map_keystroke, InputAction};

/// Character windows, not `str::contains`; only right for ASCII text, which is asserted.
fn holds(text: &str, needle: &str) -> bool {
    assert!(text.is_ascii(), "{text:?}");
    let text: Vec<char> = text.chars().collect();
    let needle: Vec<char> = needle.chars().collect();
    needle.is_empty()
        || text.windows(needle.len()).any(|w| {
            w.iter()
                .zip(&needle)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        })
}

fn fields(row: &Row) -> [&'static str; 3] {
    [row.title, row.detail, row.page.label()]
}

fn check(all: &[Row], query: &str) {
    let needle = query.trim();
    for page in Page::ALL {
        let want: Vec<&Row> = all
            .iter()
            .filter(|r| {
                if needle.is_empty() {
                    r.page == page
                } else {
                    fields(r).iter().any(|f| holds(f, needle))
                }
            })
            .collect();
        assert_eq!(visible(all, page, query), want, "{query:?} on {page:?}");
    }
}

#[test]
fn every_piece_of_every_field_is_found_in_any_case_and_padding() {
    let all = rows();
    let mut queries = std::collections::BTreeSet::new();
    for row in &all {
        for field in fields(row) {
            for start in 0..field.len() {
                for end in start + 1..=field.len() {
                    queries.insert(field[start..end].to_string());
                }
            }
        }
    }
    assert!(queries.len() > 2000, "only {} pieces", queries.len());
    for piece in &queries {
        let swapped: String = piece
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect();
        for query in [
            piece.clone(),
            piece.to_uppercase(),
            format!(" \t{swapped}\r\n\u{a0}"),
        ] {
            check(&all, &query);
        }
    }
}

#[test]
fn what_is_not_in_one_field_finds_nothing() {
    let all = rows();
    let mut queries: Vec<String> = [
        "Theme Auto",
        "Appearance Theme",
        "follows the system. Appearance",
        "Ctrl",
        "Ctrl+Shift+N",
        "ReviewMode",
        "Keys",
        "them e",
        "edit  history",
        ".*",
        "%",
        "\0",
        "\\",
        "é",
        "ß",
        "İ",
        "テーマ",
        "Colours",
        "Saved archives",
    ]
    .map(String::from)
    .to_vec();
    queries.push("a".repeat(1 << 20));
    queries.push(format!("Theme{}", " x".repeat(1000)));
    for query in &queries {
        check(&all, query);
        assert!(visible(&all, Page::Appearance, query).is_empty());
    }
}

#[test]
fn any_whitespace_alone_is_not_a_search() {
    let all = rows();
    let blanks = [
        "", " ", "\t", "\r\n", "\u{b}", "\u{c}", "\u{a0}", "\u{2003}", "\u{3000}",
    ];
    for a in blanks {
        for b in blanks {
            check(&all, &format!("{a}{b}"));
        }
    }
}

#[test]
fn pages_split_the_rows_without_loss_or_reordering() {
    let all = rows();
    let joined: Vec<&Row> = Page::ALL
        .into_iter()
        .flat_map(|p| visible(&all, p, ""))
        .collect();
    assert_eq!(joined, all.iter().collect::<Vec<_>>());
    let titles: std::collections::HashSet<_> = all.iter().map(|r| r.title).collect();
    assert_eq!(titles.len(), all.len());
    for page in Page::ALL {
        let icon = crate::gui::icons::Assets
            .load(page.icon())
            .expect("icons load");
        assert!(icon.is_some(), "{page:?}");
    }
}

#[test]
fn every_key_label_does_what_its_row_says() {
    use AppShortcut as S;
    let pressed = |label: &str| -> Vec<AppShortcut> {
        if let Some(letter) = label.strip_prefix("Ctrl+Shift+") {
            let key = letter.to_ascii_lowercase();
            return match map_keystroke(&key, None, true, true, false) {
                InputAction::Shortcut(s) => vec![s],
                other => panic!("{label}: {other:?}"),
            };
        }
        let letters = label.strip_prefix("Ctrl+Space ").expect(label);
        letters
            .split(" / ")
            .map(|k| leader_action(&k.to_ascii_lowercase()).expect(label))
            .collect()
    };
    let want: [(&str, &[AppShortcut]); 14] = [
        ("New workspace", &[S::NewWorkspace]),
        ("Split right", &[S::SplitRight]),
        ("Split down", &[S::SplitDown]),
        ("Close pane", &[S::ClosePane]),
        ("Command palette", &[S::TogglePalette]),
        ("Code Peek", &[S::CodePeek]),
        ("Git diff", &[S::ToggleDiff]),
        ("Workspace Barn", &[S::ToggleBarn]),
        ("Broadcast sync input", &[S::ToggleSync]),
        ("Zen focus mode", &[S::ToggleZen]),
        ("Frosted glass", &[S::ToggleFrost]),
        ("Zoom pane", &[S::ToggleZoom]),
        ("Next unread pane", &[S::NextUnread]),
        ("Shrink or grow pane", &[S::ResizeShrink, S::ResizeGrow]),
    ];
    let all = rows();
    for (title, actions) in want {
        let row = all.iter().find(|r| r.title == title).expect(title);
        let Control::Keys(label) = &row.control else {
            panic!("{title} shows no keys");
        };
        assert_eq!(pressed(label), actions, "{title}: {label}");
    }
}
