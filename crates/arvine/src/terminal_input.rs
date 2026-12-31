use arvine_mux::workspace::WorkspaceId;

use crate::menu_state::wrap_index;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppShortcut {
    NewWorkspace,
    SplitRight,
    SplitDown,
    ClosePane,
    ToggleDiff,
    CodePeek,
    ToggleBarn,
    TogglePalette,
    ToggleSync,
    ToggleZoom,
    ToggleZen,
    ToggleFrost,
    ResizeShrink,
    ResizeGrow,
    ScrollUp,
    ScrollDown,
    NextUnread,
    CopyBuffer,
    PasteClipboard,
    Find,
    NextTab,
    PreviousTab,
    PreviousPrompt,
    NextPrompt,
    ReopenTab,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputAction {
    WritePty(Vec<u8>),
    Shortcut(AppShortcut),
    Ignore,
}

/// Map a GPUI keystroke into either an application shortcut or exact VT/PTY bytes.
pub fn map_keystroke(
    key: &str,
    key_char: Option<&str>,
    control: bool,
    shift: bool,
    alt: bool,
) -> InputAction {
    let lower = key.to_ascii_lowercase();

    // App-level shortcuts: Ctrl+Shift+<key>
    if control && shift && !alt {
        match lower.as_str() {
            "n" => return InputAction::Shortcut(AppShortcut::NewWorkspace),
            "o" => return InputAction::Shortcut(AppShortcut::ReopenTab),
            "d" => return InputAction::Shortcut(AppShortcut::SplitRight),
            "e" => return InputAction::Shortcut(AppShortcut::SplitDown),
            "w" => return InputAction::Shortcut(AppShortcut::ClosePane),
            "g" => return InputAction::Shortcut(AppShortcut::ToggleDiff),
            "r" => return InputAction::Shortcut(AppShortcut::CodePeek),
            "b" => return InputAction::Shortcut(AppShortcut::ToggleBarn),
            "p" => return InputAction::Shortcut(AppShortcut::TogglePalette),
            "s" => return InputAction::Shortcut(AppShortcut::ToggleSync),
            "z" => return InputAction::Shortcut(AppShortcut::ToggleZen),
            "t" => return InputAction::Shortcut(AppShortcut::ToggleFrost),
            "c" => return InputAction::Shortcut(AppShortcut::CopyBuffer),
            "y" => return InputAction::Shortcut(AppShortcut::PasteClipboard),
            "f" => return InputAction::Shortcut(AppShortcut::Find),
            "up" => return InputAction::Shortcut(AppShortcut::PreviousPrompt),
            "down" => return InputAction::Shortcut(AppShortcut::NextPrompt),
            _ => {}
        }
    }

    if shift && !control && !alt && lower == "insert" {
        return InputAction::Shortcut(AppShortcut::PasteClipboard);
    }

    // AltGr printable glyphs (Windows / international keyboards set control=true, alt=true).
    if control && alt {
        if let Some(ch) = key_char {
            if !ch.is_empty() {
                return InputAction::WritePty(ch.as_bytes().to_vec());
            }
        }
    }

    // Standard Ctrl+<key> control codes (Ctrl+A..Ctrl+Z and C0 punctuation, including shifted @/^/_).
    if control && !alt {
        match lower.as_str() {
            "space" | "@" | "2" => return InputAction::WritePty(vec![0x00]),
            "[" => return InputAction::WritePty(vec![0x1b]),
            "\\" => return InputAction::WritePty(vec![0x1c]),
            "]" => return InputAction::WritePty(vec![0x1d]),
            "^" | "6" => return InputAction::WritePty(vec![0x1e]),
            "_" | "-" => return InputAction::WritePty(vec![0x1f]),
            s if !shift && s.len() == 1 && s.as_bytes()[0].is_ascii_lowercase() => {
                return InputAction::WritePty(vec![s.as_bytes()[0] - b'a' + 1]);
            }
            _ => {}
        }
    }

    // Special terminal keys.
    match lower.as_str() {
        "enter" => {
            return InputAction::WritePty(if shift && !control && !alt {
                b"\x1b[13;2u".to_vec()
            } else {
                b"\r".to_vec()
            });
        }
        "backspace" => {
            return InputAction::WritePty(if alt && !control {
                b"\x1b\x7f".to_vec()
            } else {
                b"\x7f".to_vec()
            });
        }
        "tab" if control && !alt => {
            return InputAction::Shortcut(if shift {
                AppShortcut::PreviousTab
            } else {
                AppShortcut::NextTab
            });
        }
        "tab" => {
            return InputAction::WritePty(if shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            });
        }
        "escape" => return InputAction::WritePty(b"\x1b".to_vec()),
        "space" => return InputAction::WritePty(b" ".to_vec()),
        "up" => return InputAction::WritePty(b"\x1b[A".to_vec()),
        "down" => return InputAction::WritePty(b"\x1b[B".to_vec()),
        "right" => return InputAction::WritePty(b"\x1b[C".to_vec()),
        "left" => return InputAction::WritePty(b"\x1b[D".to_vec()),
        "home" => return InputAction::WritePty(b"\x1b[H".to_vec()),
        "end" => return InputAction::WritePty(b"\x1b[F".to_vec()),
        "delete" => return InputAction::WritePty(b"\x1b[3~".to_vec()),
        "pageup" => {
            return if shift && !control && !alt {
                InputAction::Shortcut(AppShortcut::ScrollUp)
            } else {
                InputAction::WritePty(b"\x1b[5~".to_vec())
            };
        }
        "pagedown" => {
            return if shift && !control && !alt {
                InputAction::Shortcut(AppShortcut::ScrollDown)
            } else {
                InputAction::WritePty(b"\x1b[6~".to_vec())
            };
        }
        _ => {}
    }

    // Printable character from OS key translation.
    if let Some(ch) = key_char {
        if !ch.is_empty() && !control {
            if alt {
                let mut bytes = vec![0x1b];
                bytes.extend_from_slice(ch.as_bytes());
                return InputAction::WritePty(bytes);
            }
            return InputAction::WritePty(ch.as_bytes().to_vec());
        }
    }

    // Fallback for single-character keys when `key_char` is omitted.
    if !control && key.chars().count() == 1 {
        let rendered = if shift {
            key.to_uppercase()
        } else {
            key.to_string()
        };
        if alt {
            let mut bytes = vec![0x1b];
            bytes.extend_from_slice(rendered.as_bytes());
            return InputAction::WritePty(bytes);
        }
        return InputAction::WritePty(rendered.into_bytes());
    }

    InputAction::Ignore
}

/// Where Ctrl+Tab goes, in the order the tabs are drawn: `terminals`, then Code Peek's while
/// listed. `Some(None)` is Code Peek's tab; `None` means stay.
pub fn tab_step(
    terminals: &[WorkspaceId],
    active: Option<WorkspaceId>,
    peek_listed: bool,
    peek_shown: bool,
    forward: bool,
) -> Option<Option<WorkspaceId>> {
    let lit = if peek_shown {
        Some(terminals.len())
    } else {
        terminals.iter().position(|id| Some(*id) == active)
    };
    let count = terminals.len() + usize::from(peek_listed);
    let delta = if forward { 1 } else { -1 };
    let to = wrap_index(count, lit.unwrap_or(0), delta)?;
    Some(terminals.get(to).copied())
}

/// Insert a visible block cursor marker (`█`) at `cursor_col` (in Unicode scalar values),
/// clamping cleanly to the end of `line` without splitting multi-byte UTF-8 sequences.
pub fn insert_cursor_marker(line: &str, cursor_col: usize) -> String {
    let mut out = String::with_capacity(line.len() + 4);
    let mut inserted = false;
    for (idx, ch) in line.chars().enumerate() {
        if idx == cursor_col {
            out.push('█');
            inserted = true;
        }
        out.push(ch);
    }
    if !inserted {
        out.push('█');
    }
    out
}

/// Characters of a comment.
pub const MAX_CHARS: usize = 500;

/// What a key did to the text being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Edited,
    Cancel,
    Save,
}

/// Feeds one key to a one-line input of at most [`MAX_CHARS`] characters.
pub fn type_key(
    text: &mut String,
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
) -> Typed {
    match key.to_ascii_lowercase().as_str() {
        "escape" => return Typed::Cancel,
        "enter" => return Typed::Save,
        "backspace" if ctrl => {
            let word_start = text
                .trim_end()
                .trim_end_matches(|c: char| !c.is_whitespace())
                .len();
            text.truncate(word_start);
        }
        "backspace" => {
            text.pop();
        }
        _ if !ctrl && !alt => {
            let room = MAX_CHARS.saturating_sub(text.chars().count());
            let typed = key_char.unwrap_or_default().chars();
            text.extend(typed.filter(|c| !c.is_control()).take(room));
        }
        _ => {}
    }
    Typed::Edited
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_enter_emits_kitty_csi_u_and_plain_enter_emits_cr() {
        assert_eq!(
            map_keystroke("enter", None, false, true, false),
            InputAction::WritePty(b"\x1b[13;2u".to_vec())
        );
        assert_eq!(
            map_keystroke("enter", None, false, false, false),
            InputAction::WritePty(b"\r".to_vec())
        );
    }

    #[test]
    fn type_key_types_deletes_cancels_and_saves() {
        let mut text = "a".repeat(MAX_CHARS - 1);
        let full = format!("{text}é");
        let cut = "a".repeat(MAX_CHARS - 1);
        for (key, key_char, ctrl, typed, left) in [
            ("e", Some("é\nz"), false, Typed::Edited, &full),
            ("v", Some("v"), true, Typed::Edited, &full),
            ("Backspace", None, false, Typed::Edited, &cut),
            ("escape", None, false, Typed::Cancel, &cut),
            ("enter", None, false, Typed::Save, &cut),
        ] {
            assert_eq!(type_key(&mut text, key, key_char, ctrl, false), typed);
            assert_eq!(&text, left, "{key}");
        }
    }

    #[test]
    fn ctrl_backspace_deletes_the_last_word() {
        for (before, ctrl, presses, after) in [
            ("ab", true, 1, ""),
            ("one two", true, 1, "one "),
            ("one two  ", true, 1, "one "),
            ("one\t\ntwo", true, 1, "one\t\n"),
            ("one\u{3000}two", true, 1, "one\u{3000}"),
            ("  ", true, 1, ""),
            ("", true, 1, ""),
            ("é 日本", true, 1, "é "),
            ("a.b-c", true, 1, ""),
            ("one two", true, 2, ""),
            ("one two", false, 1, "one tw"),
            ("one two ", false, 1, "one two"),
        ] {
            for alt in [false, true] {
                let mut text = before.to_string();
                for _ in 0..presses {
                    let typed = type_key(&mut text, "Backspace", None, ctrl, alt);
                    assert_eq!(typed, Typed::Edited);
                }
                assert_eq!(text, after, "{before:?} ctrl {ctrl} alt {alt}");
            }
        }
    }
}
