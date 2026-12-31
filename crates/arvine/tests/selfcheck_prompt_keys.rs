//! Self-check for Ctrl+Shift+Up and Ctrl+Shift+Down: the keys, what they do where, the labels.

use arvine::shortcuts::{long_label, prompt_key, PromptKey};
use arvine::terminal_input::{map_keystroke, AppShortcut, InputAction};

const KEYS: [(&str, AppShortcut, &str, &[u8], PromptKey); 2] = [
    (
        "up",
        AppShortcut::PreviousPrompt,
        "Ctrl+Shift+Up",
        b"\x1b[A",
        PromptKey::Older,
    ),
    (
        "down",
        AppShortcut::NextPrompt,
        "Ctrl+Shift+Down",
        b"\x1b[B",
        PromptKey::Newer,
    ),
];

#[test]
fn only_ctrl_shift_takes_an_arrow_from_the_program() {
    for (key, shortcut, _, arrow, _) in KEYS {
        for name in [key.to_string(), key.to_ascii_uppercase()] {
            for key_char in [None, Some("")] {
                for bits in 0..8u8 {
                    let (ctrl, shift, alt) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                    let want = if ctrl && shift && !alt {
                        InputAction::Shortcut(shortcut)
                    } else {
                        InputAction::WritePty(arrow.to_vec())
                    };
                    let got = map_keystroke(&name, key_char, ctrl, shift, alt);
                    assert_eq!(got, want, "{name} {key_char:?} {ctrl} {shift} {alt}");
                }
            }
        }
    }
    for (key, arrow) in [("left", b"\x1b[D"), ("right", b"\x1b[C")] {
        let got = map_keystroke(key, None, true, true, false);
        assert_eq!(got, InputAction::WritePty(arrow.to_vec()), "{key}");
    }
}

#[test]
fn the_screen_and_who_has_the_keys_decide() {
    for (_, shortcut, _, arrow, jump) in KEYS {
        for (alternate, elsewhere, want) in [
            (false, false, jump),
            (true, false, PromptKey::Send(arrow)),
            (false, true, PromptKey::Nothing),
            (true, true, PromptKey::Nothing),
        ] {
            let got = prompt_key(shortcut, alternate, elsewhere);
            assert_eq!(got, want, "{shortcut:?} {alternate} {elsewhere}");
        }
    }
}

#[test]
fn no_other_shortcut_jumps_or_types() {
    use AppShortcut::*;
    for other in [ScrollUp, ScrollDown, NextTab, PreviousTab, Find, ClosePane] {
        for (alternate, elsewhere) in [(false, false), (false, true), (true, false), (true, true)] {
            let got = prompt_key(other, alternate, elsewhere);
            assert_eq!(got, PromptKey::Nothing, "{other:?}");
        }
    }
}

#[test]
fn each_label_presses_its_own_shortcut_and_is_in_the_readme() {
    let readme = include_str!("../../../README.md");
    for (key, shortcut, label, _, _) in KEYS {
        assert_eq!(long_label(shortcut).as_deref(), Some(label));
        let got = map_keystroke(key, None, true, true, false);
        assert_eq!(got, InputAction::Shortcut(shortcut), "{label}");
        let row = |line: &str| line.starts_with('|') && line.contains(&format!("`{label}`"));
        assert!(readme.lines().any(row), "{label}");
    }
}

#[test]
fn no_other_key_or_modifier_is_a_prompt_chord() {
    use AppShortcut::{NextPrompt, PreviousPrompt};
    let others = [
        "left",
        "right",
        "home",
        "end",
        "pageup",
        "pagedown",
        "insert",
        "delete",
        "enter",
        "tab",
        "escape",
        "space",
        "backspace",
        "u",
        "arrowup",
        "upp",
        "up ",
        "",
        "f5",
        "\u{e9}",
    ];
    let chars = [None, Some(""), Some("x"), Some("\u{65e5}")];
    let mut cases = 0;
    for key in ["up", "down", "Up", "DOWN"].into_iter().chain(others) {
        let arrow = ["up", "down"].contains(&key.to_ascii_lowercase().as_str());
        for key_char in chars {
            for bits in 0..8u8 {
                let (ctrl, shift, alt) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                let got = map_keystroke(key, key_char, ctrl, shift, alt);
                let prompt = matches!(got, InputAction::Shortcut(PreviousPrompt | NextPrompt));
                let case = format!("{key:?} {key_char:?} {ctrl} {shift} {alt}: {got:?}");
                assert_eq!(prompt, arrow && ctrl && shift && !alt, "{case}");
                // AltGr sends the character it typed.
                if let (true, true, Some(c)) = (ctrl, alt, key_char.filter(|c| !c.is_empty())) {
                    assert_eq!(got, InputAction::WritePty(c.as_bytes().to_vec()), "{case}");
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 24 * 4 * 8);
}
