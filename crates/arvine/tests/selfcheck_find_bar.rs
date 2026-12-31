//! The find shortcut: Ctrl+Shift+F, and nothing else the program types changes.

use arvine::shortcuts::{long_label, tip};
use arvine::terminal_input::{map_keystroke, AppShortcut, InputAction};

#[test]
fn ctrl_shift_f_is_the_find_shortcut_in_any_case() {
    for key in ["f", "F"] {
        for key_char in [None, Some("F"), Some("f")] {
            assert_eq!(
                map_keystroke(key, key_char, true, true, false),
                InputAction::Shortcut(AppShortcut::Find),
                "{key} {key_char:?}"
            );
        }
    }
    assert_eq!(
        long_label(AppShortcut::Find).as_deref(),
        Some("Ctrl+Shift+F")
    );
    assert_eq!(tip("Find", Some(AppShortcut::Find)), "Find (Ctrl+Shift+F)");
}

#[test]
fn other_f_chords_still_reach_the_program() {
    let write = |bytes: &[u8]| InputAction::WritePty(bytes.to_vec());
    // (key char, control, shift, alt, what happens)
    let cases = [
        (Some("f"), false, false, false, write(b"f")),
        (Some("F"), false, true, false, write(b"F")),
        (None, true, false, false, write(&[0x06])),
        (Some("f"), false, false, true, write(b"\x1bf")),
        (Some("f"), true, false, true, write(b"f")),
        (Some("F"), true, true, true, write(b"F")),
    ];
    for (key_char, control, shift, alt, want) in cases {
        let got = map_keystroke("f", key_char, control, shift, alt);
        assert_eq!(got, want, "{control} {shift} {alt}");
    }
}

#[test]
fn only_ctrl_shift_f_finds() {
    let mut cases = 0;
    for key in ('a'..='z').chain('0'..='9') {
        let key = key.to_string();
        for mods in 0..8u8 {
            let [control, shift, alt] = [1, 2, 4].map(|bit| mods & bit != 0);
            for key_char in [None, Some(key.as_str())] {
                let got = map_keystroke(&key, key_char, control, shift, alt);
                let finds = got == InputAction::Shortcut(AppShortcut::Find);
                assert_eq!(
                    finds,
                    key == "f" && control && shift && !alt,
                    "{key} {mods} {key_char:?}"
                );
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 36 * 8 * 2);
}
