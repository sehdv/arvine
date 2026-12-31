//! Self-check for Ctrl+Tab and Ctrl+Shift+Tab: the keys, the order of the tabs and the labels.

use arvine::shortcuts::long_label;
use arvine::terminal_input::{map_keystroke, tab_step, AppShortcut, InputAction};

#[test]
fn only_ctrl_and_ctrl_shift_take_tab_from_the_program() {
    use AppShortcut::{NextTab, PreviousTab};
    let write = |bytes: &[u8]| InputAction::WritePty(bytes.to_vec());
    for key in ["tab", "Tab", "TAB"] {
        for key_char in [None, Some(""), Some("\t")] {
            for bits in 0..8u8 {
                let (ctrl, shift, alt) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                let typed = key_char.filter(|c| !c.is_empty());
                let want = match (ctrl, shift, alt) {
                    (true, false, false) => InputAction::Shortcut(NextTab),
                    (true, true, false) => InputAction::Shortcut(PreviousTab),
                    // AltGr sends the character it typed.
                    (true, _, true) if typed.is_some() => write(b"\t"),
                    (_, true, _) => write(b"\x1b[Z"),
                    _ => write(b"\t"),
                };
                let got = map_keystroke(key, key_char, ctrl, shift, alt);
                assert_eq!(got, want, "{key} {key_char:?} {ctrl} {shift} {alt}");
            }
        }
    }
}

/// The drawn row is the terminals, then Code Peek's while listed (`None` here).
#[test]
fn a_step_follows_the_drawn_row_and_wraps() {
    // Ids out of order: the row's order counts, not the numbers.
    let ids = [7, 2, 9, 4];
    for count in 0..=ids.len() {
        let terminals = &ids[..count];
        for listed in [false, true] {
            let mut row: Vec<Option<u64>> = terminals.iter().copied().map(Some).collect();
            row.extend(listed.then_some(None));
            for (at, lit) in row.iter().enumerate() {
                // Under Code Peek some terminal stays active; it must not count.
                let active = lit.or_else(|| terminals.first().copied());
                for (forward, by) in [(true, 1), (false, row.len() - 1)] {
                    let want = (row.len() > 1).then(|| row[(at + by) % row.len()]);
                    let got = tab_step(terminals, active, listed, lit.is_none(), forward);
                    assert_eq!(got, want, "{row:?} from {at} forward {forward}");
                }
            }
        }
    }
}

#[test]
fn with_no_lit_tab_a_step_counts_from_the_first() {
    for active in [None, Some(100)] {
        assert_eq!(
            tab_step(&[7, 2, 9], active, false, false, true),
            Some(Some(2))
        );
        assert_eq!(
            tab_step(&[7, 2, 9], active, false, false, false),
            Some(Some(9))
        );
        assert_eq!(tab_step(&[], active, false, false, true), None);
    }
}

#[test]
fn each_label_presses_its_own_shortcut() {
    for (shortcut, label) in [
        (AppShortcut::NextTab, "Ctrl+Tab"),
        (AppShortcut::PreviousTab, "Ctrl+Shift+Tab"),
    ] {
        assert_eq!(long_label(shortcut).as_deref(), Some(label));
        let shift = label.contains("Shift+");
        let got = map_keystroke("tab", None, true, shift, false);
        assert_eq!(got, InputAction::Shortcut(shortcut), "{label}");
    }
}

/// Rules of any row: a step back undoes a step, and as many steps as it has tabs see each one
/// once and end where they began.
#[test]
fn stepping_round_the_row_sees_every_tab_once() {
    let mut walked = 0;
    for count in [1, 2, 3, 10, 257] {
        let terminals: Vec<u64> = (0..count).map(|i| (count - i) * 7).collect();
        for listed in [false, true] {
            let len = terminals.len() + usize::from(listed);
            if len < 2 {
                continue;
            }
            // The tab a step lands on: `None` is Code Peek's.
            let step = |lit: Option<u64>, forward| {
                let active = lit.or(Some(terminals[0]));
                let to = tab_step(&terminals, active, listed, lit.is_none(), forward);
                to.unwrap_or_else(|| panic!("{count} {listed} stays at {lit:?}"))
            };
            for forward in [true, false] {
                let mut lit = Some(terminals[0]);
                let mut seen = Vec::new();
                for _ in 0..len {
                    let next = step(lit, forward);
                    assert_eq!(step(next, !forward), lit, "{count} {listed} {forward}");
                    assert!(!seen.contains(&next), "{count} {listed} {next:?} twice");
                    seen.push(next);
                    lit = next;
                }
                assert_eq!(lit, Some(terminals[0]), "{count} {listed} {forward}");
                walked += 1;
            }
        }
    }
    assert_eq!(walked, 18);
}
