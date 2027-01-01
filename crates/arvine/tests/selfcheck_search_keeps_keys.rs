//! While a field of the Overview has the keys, no key and no paste reaches a pane. This
//! drives the decision; the window that asks it is not driven here.

use arvine::gui::commits::search::{field_with_keys, key_use, Field, KeyUse, MAX_TEXT};
use arvine::gui::commits::Commits;
use arvine::shortcuts::{is_leader, leader_action, prompt_key, PromptKey};
use arvine::terminal_input::{map_keystroke, AppShortcut, InputAction};

const PROMPTS: [AppShortcut; 2] = [AppShortcut::PreviousPrompt, AppShortcut::NextPrompt];

/// Message field focused, search focused, commits section on screen, who has the keys.
const CASES: [(bool, bool, bool, Option<Field>); 8] = [
    (false, false, false, None),
    (false, false, true, None),
    // Off screen the search field has nothing: the terminal gets its keys.
    (false, true, false, None),
    (false, true, true, Some(Field::Search)),
    (true, false, false, Some(Field::Message)),
    (true, false, true, Some(Field::Message)),
    (true, true, false, Some(Field::Message)),
    (true, true, true, Some(Field::Message)),
];

#[test]
fn a_field_has_the_keys_only_when_it_is_focused_and_there() {
    for (message, search, on_screen, want) in CASES {
        let got = field_with_keys(message, search, on_screen);
        assert_eq!(got, want, "{message} {search} {on_screen}");
    }
}

#[test]
fn the_prompt_keys_do_nothing_in_the_pane_while_a_field_has_the_keys() {
    for (message, search, on_screen, field) in CASES {
        let elsewhere = field_with_keys(message, search, on_screen).is_some();
        for (chord, jump, arrow) in [
            (PROMPTS[0], PromptKey::Older, b"\x1b[A"),
            (PROMPTS[1], PromptKey::Newer, b"\x1b[B"),
        ] {
            for (alternate, terminal) in [(false, jump), (true, PromptKey::Send(arrow))] {
                let want = if field.is_some() {
                    PromptKey::Nothing
                } else {
                    terminal
                };
                assert_eq!(
                    prompt_key(chord, alternate, elsewhere),
                    want,
                    "{message} {search} {on_screen} {chord:?} {alternate}"
                );
            }
        }
    }
}

/// The keys the window asks about are the ones it takes them to be.
#[test]
fn the_keys_that_reach_a_field_mean_what_the_window_asks_about() {
    assert!(is_leader("space", true, false, false));
    assert_eq!(leader_action("v"), Some(AppShortcut::PasteClipboard));
    for (key, control, shift, want) in [
        ("y", true, true, AppShortcut::PasteClipboard),
        ("insert", false, true, AppShortcut::PasteClipboard),
        ("up", true, true, AppShortcut::PreviousPrompt),
        ("down", true, true, AppShortcut::NextPrompt),
    ] {
        let got = map_keystroke(key, None, control, shift, false);
        assert_eq!(got, InputAction::Shortcut(want), "{key}");
    }
}

#[test]
fn a_paste_into_the_search_takes_one_clean_line_of_limited_length() {
    let long = "x".repeat(MAX_TEXT + 50);
    let full = "x".repeat(MAX_TEXT);
    for (pasted, want) in [
        ("fix", "fix"),
        ("fix\nrm -rf .\n", "fix"),
        ("fix\r\nmore", "fix"),
        ("a\x1b[201~\x00b\u{202e}c", "a[201~bc"),
        // An image or an empty clipboard has no text.
        ("", ""),
        (long.as_str(), full.as_str()),
    ] {
        let mut commits = Commits::default();
        let pause = commits.paste_search(pasted);
        assert_eq!(commits.search.text(), want, "{pasted:?}");
        assert_eq!(pause.is_some(), !want.is_empty(), "{pasted:?}");
    }
}

/// The field leaves the app's chords to the window, which then asks who has the keys.
#[test]
fn of_every_leader_letter_and_chord_only_the_paste_ones_paste() {
    let letters: Vec<String> = ('a'..='z').map(String::from).collect();
    let pasting: Vec<&String> = letters
        .iter()
        .filter(|key| leader_action(key) == Some(AppShortcut::PasteClipboard))
        .collect();
    assert_eq!(pasting, ["v"]);
    for bits in 0..8u8 {
        let [control, shift, alt] = [1, 2, 4].map(|bit| bits & bit != 0);
        assert_eq!(is_leader("space", control, shift, alt), bits == 1, "{bits}");
    }
    for (key, control, shift, want) in [
        ("y", true, true, KeyUse::Paste),
        ("insert", false, true, KeyUse::Paste),
        ("up", true, true, KeyUse::Pass),
        ("down", true, true, KeyUse::Pass),
        ("space", true, false, KeyUse::Pass),
    ] {
        let got = key_use(key, None, control, shift, false, false);
        assert_eq!(got, want, "{key}");
    }
}

#[test]
fn no_paste_into_the_search_breaks_a_line_hides_a_character_or_grows_too_long() {
    let parts = [
        "",
        "a",
        " ",
        "\n",
        "\r",
        "\r\n",
        "\t",
        "\0",
        "\x1b[200~",
        "\u{7f}",
        "\u{85}",
        "\u{61c}",
        "\u{200f}",
        "\u{2028}",
        "\u{2029}",
        "\u{202e}",
        "\u{2066}",
        "é",
        "日本",
        "🦀",
    ];
    let long = "é".repeat(MAX_TEXT - 1);
    let mut cases = 0;
    for before in ["", "old ", long.as_str()] {
        for first in parts {
            for second in parts {
                let pasted = format!("{first}{second}z");
                let mut commits = Commits::default();
                commits.paste_search(before);
                commits.paste_search(&pasted);
                let text = commits.search.text().to_string();
                let why = format!("{:?} then {pasted:?} gave {text:?}", before.len());
                assert!(text.starts_with(before), "{why}");
                assert!(text.chars().count() <= MAX_TEXT, "{why}");
                assert!(
                    !text.chars().any(|c| c.is_control()
                        || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}'
                            | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
                    "{why}"
                );
                let broken = pasted.contains(['\n', '\r']);
                assert!(!(broken && text.ends_with('z')), "{why}");
                // What was kept is kept again as it is.
                let mut again = Commits::default();
                again.paste_search(&text);
                assert_eq!(again.search.text(), text, "{why}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 3 * 20 * 20);
}
