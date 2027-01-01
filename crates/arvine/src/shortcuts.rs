//! Single table of app chords shown in menus, tooltips and hints, checked against the real
//! key mapping in `terminal_input` so a label cannot drift from the chord.
use crate::terminal_input::AppShortcut;

/// Every app shortcut that is a Ctrl+Shift+<letter> chord.
pub const CHORDS: [(AppShortcut, char); 15] = [
    (AppShortcut::NewWorkspace, 'N'),
    (AppShortcut::ReopenTab, 'O'),
    (AppShortcut::SplitRight, 'D'),
    (AppShortcut::SplitDown, 'E'),
    (AppShortcut::ClosePane, 'W'),
    (AppShortcut::ToggleDiff, 'G'),
    (AppShortcut::CodePeek, 'R'),
    (AppShortcut::ToggleBarn, 'B'),
    (AppShortcut::TogglePalette, 'P'),
    (AppShortcut::ToggleSync, 'S'),
    (AppShortcut::ToggleZen, 'Z'),
    (AppShortcut::ToggleFrost, 'T'),
    (AppShortcut::CopyBuffer, 'C'),
    (AppShortcut::PasteClipboard, 'Y'),
    (AppShortcut::Find, 'F'),
];

/// Actions reached by pressing Ctrl+Space, then one plain letter.
pub const LEADER: [(AppShortcut, char); 5] = [
    (AppShortcut::ResizeShrink, 'h'),
    (AppShortcut::ResizeGrow, 'l'),
    (AppShortcut::NextUnread, 'i'),
    (AppShortcut::ToggleZoom, 'm'),
    (AppShortcut::PasteClipboard, 'v'),
];

/// How long an armed leader waits for its letter.
pub const LEADER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

/// True while a leader armed at `armed_at` has not timed out.
pub fn leader_live(armed_at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    armed_at.is_some_and(|at| now.saturating_duration_since(at) < LEADER_TIMEOUT)
}

/// True for Ctrl+Space with no Shift or Alt.
pub fn is_leader(key: &str, control: bool, shift: bool, alt: bool) -> bool {
    key == "space" && control && !shift && !alt
}

/// Action for the key pressed after the leader (lowercase letter, no modifiers).
pub fn leader_action(key: &str) -> Option<AppShortcut> {
    let mut cs = key.chars();
    let c = cs.next().filter(|_| cs.next().is_none())?;
    LEADER.iter().find(|(_, k)| *k == c).map(|(a, _)| *a)
}

fn leader_key(s: AppShortcut) -> Option<char> {
    LEADER.iter().find(|(a, _)| *a == s).map(|(_, k)| *k)
}

/// Compact leader label such as `^Space h`.
pub fn leader_label(s: AppShortcut) -> Option<String> {
    leader_key(s).map(|k| format!("^Space {k}"))
}

/// Spelled-out leader label such as `Ctrl+Space H`.
pub fn leader_long_label(s: AppShortcut) -> Option<String> {
    leader_key(s).map(|k| format!("Ctrl+Space {}", k.to_ascii_uppercase()))
}

/// Status line shown while the leader is armed.
pub fn leader_hint() -> String {
    let keys: Vec<String> = LEADER.iter().map(|(_, k)| k.to_string()).collect();
    format!("leader: {}  esc cancels", keys.join(" "))
}

fn key(s: AppShortcut) -> Option<char> {
    CHORDS.iter().find(|(a, _)| *a == s).map(|(_, k)| *k)
}

/// Compact menu label such as `^⇧N`; None when the action has no chord.
pub fn label(s: AppShortcut) -> Option<String> {
    key(s).map(|k| format!("^⇧{k}"))
}

/// Spelled-out chord such as `Ctrl+Shift+N`.
pub fn long_label(s: AppShortcut) -> Option<String> {
    match s {
        AppShortcut::NextTab => Some("Ctrl+Tab".into()),
        AppShortcut::PreviousTab => Some("Ctrl+Shift+Tab".into()),
        AppShortcut::PreviousPrompt => Some("Ctrl+Shift+Up".into()),
        AppShortcut::NextPrompt => Some("Ctrl+Shift+Down".into()),
        _ => key(s).map(|k| format!("Ctrl+Shift+{k}")),
    }
}

/// What a prompt chord does to the focused pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKey {
    Older,
    Newer,
    /// The program gets these bytes.
    Send(&'static [u8]),
    Nothing,
}

/// A full-screen program (`alternate` screen) keeps its arrows; `elsewhere` means something
/// other than the pane has the keys.
pub fn prompt_key(s: AppShortcut, alternate: bool, elsewhere: bool) -> PromptKey {
    let (jump, arrow): (_, &[u8]) = match s {
        AppShortcut::PreviousPrompt => (PromptKey::Older, b"\x1b[A"),
        AppShortcut::NextPrompt => (PromptKey::Newer, b"\x1b[B"),
        _ => return PromptKey::Nothing,
    };
    match (elsewhere, alternate) {
        (true, _) => PromptKey::Nothing,
        (false, true) => PromptKey::Send(arrow),
        (false, false) => jump,
    }
}

/// Tooltip text: the action name plus its chord when it has one.
pub fn tip(name: &str, s: Option<AppShortcut>) -> String {
    match s.and_then(|a| long_label(a).or_else(|| leader_long_label(a))) {
        Some(chord) => format!("{name} ({chord})"),
        None => name.to_string(),
    }
}

/// Bottom-bar hint line built from the same table.
pub fn status_hint() -> String {
    let l = |s, name: &str| {
        let lab = label(s).or_else(|| leader_label(s)).unwrap_or_default();
        format!("{lab} {name}")
    };
    [
        l(AppShortcut::TogglePalette, "palette"),
        l(AppShortcut::ToggleSync, "sync"),
        l(AppShortcut::ToggleZoom, "zoom"),
        l(AppShortcut::ToggleZen, "zen"),
        l(AppShortcut::ToggleFrost, "glass"),
    ]
    .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_input::{map_keystroke, InputAction};

    fn press(k: char) -> InputAction {
        map_keystroke(&k.to_ascii_lowercase().to_string(), None, true, true, false)
    }

    #[test]
    fn every_label_is_a_real_chord() {
        for (s, k) in CHORDS {
            assert_eq!(press(k), InputAction::Shortcut(s), "Ctrl+Shift+{k}");
            assert_eq!(label(s).unwrap(), format!("^⇧{k}"));
            assert_eq!(long_label(s).unwrap(), format!("Ctrl+Shift+{k}"));
        }
    }

    #[test]
    fn every_real_ctrl_shift_chord_is_in_the_table() {
        for k in 'a'..='z' {
            if let InputAction::Shortcut(s) = press(k) {
                if leader_key(s).is_some() && key(s).is_none() {
                    continue; // moved to the leader
                }
                assert_eq!(key(s), Some(k.to_ascii_uppercase()), "chord {k} missing");
            }
        }
    }

    #[test]
    fn status_hint_matches_the_old_text() {
        assert_eq!(
            status_hint(),
            "^⇧P palette · ^⇧S sync · ^Space m zoom · ^⇧Z zen · ^⇧T glass"
        );
    }

    #[test]
    fn chords_are_unique() {
        for (i, (_, a)) in CHORDS.iter().enumerate() {
            assert!(CHORDS[i + 1..].iter().all(|(_, b)| a != b), "{a} repeated");
        }
    }

    #[test]
    fn actions_without_a_chord_show_none() {
        assert_eq!(label(AppShortcut::ScrollUp), None);
        assert_eq!(tip("New Git Worktree", None), "New Git Worktree");
        assert_eq!(
            tip("Close pane", Some(AppShortcut::ClosePane)),
            "Close pane (Ctrl+Shift+W)"
        );
    }

    #[test]
    fn palette_shortcut_strings_match_real_chords() {
        use crate::palette::build_palette_entries;
        for e in build_palette_entries(&[]) {
            let Some(sc) = e.shortcut else { continue };
            if let Some(k) = sc.strip_prefix("Ctrl+Space ") {
                let a = leader_action(&k.to_ascii_lowercase()).expect(sc);
                assert_eq!(leader_long_label(a).as_deref(), Some(sc));
                continue;
            }
            let k = sc.strip_prefix("Ctrl+Shift+").expect(sc);
            let k = k.chars().next().unwrap();
            assert!(matches!(press(k), InputAction::Shortcut(_)), "{sc}");
        }
    }

    #[test]
    fn leader_maps_letters_and_rejects_others() {
        for (a, k) in LEADER {
            assert_eq!(leader_action(&k.to_string()), Some(a));
            assert_eq!(leader_action(&k.to_ascii_uppercase().to_string()), None);
        }
        for k in ["x", "n", "space", "", "hh", "escape"] {
            assert_eq!(leader_action(k), None, "{k}");
        }
    }

    #[test]
    fn leader_needs_plain_ctrl_space() {
        assert!(is_leader("space", true, false, false));
        assert!(!is_leader("space", false, false, false));
        assert!(!is_leader("space", true, true, false));
        assert!(!is_leader("space", true, false, true));
        assert!(!is_leader("h", true, false, false));
    }

    #[test]
    fn leader_letters_unique_and_labels_render() {
        for (i, (_, a)) in LEADER.iter().enumerate() {
            assert!(LEADER[i + 1..].iter().all(|(_, b)| a != b), "{a} repeated");
        }
        assert_eq!(leader_label(AppShortcut::ToggleZoom).unwrap(), "^Space m");
        assert_eq!(
            leader_long_label(AppShortcut::ResizeShrink).unwrap(),
            "Ctrl+Space H"
        );
        assert_eq!(leader_label(AppShortcut::ClosePane), None);
        assert_eq!(label(AppShortcut::ToggleZoom), None);
        assert_eq!(
            tip("Zoom", Some(AppShortcut::ToggleZoom)),
            "Zoom (Ctrl+Space M)"
        );
        assert_eq!(leader_hint(), "leader: h l i m v  esc cancels");
    }

    #[test]
    fn leader_live_window() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let ago = |s| now.checked_sub(Duration::from_secs(s)).unwrap();
        assert!(!leader_live(None, now));
        assert!(leader_live(Some(now), now));
        assert!(leader_live(Some(ago(1)), now));
        assert!(!leader_live(Some(ago(2)), now));
        assert!(!leader_live(Some(ago(10)), now));
        assert!(leader_live(Some(now + Duration::from_secs(1)), now));
    }
}
