//! Self-check for Ctrl+Shift+O: the key, its labels and the steps that bring a closed tab back.

use std::fs;
use std::path::{Path, PathBuf};

use arvine::shortcuts::{label, long_label};
use arvine::terminal_input::{map_keystroke, AppShortcut, InputAction};
use arvine_mux::workspace::{WorkspaceId, WorkspaceManager};

#[test]
fn ctrl_shift_o_reopens_and_never_reaches_the_pane() {
    let write = |bytes: &[u8]| InputAction::WritePty(bytes.to_vec());
    for key in ["o", "O"] {
        for key_char in [None, Some(""), Some("o"), Some("O"), Some("\u{f}")] {
            for alt in [false, true] {
                let got = map_keystroke(key, key_char, true, true, alt);
                let reopen = InputAction::Shortcut(AppShortcut::ReopenTab);
                assert_eq!(got == reopen, !alt, "{key} {key_char:?} {alt}");
            }
        }
        // The neighbours of the chord keep their bytes.
        assert_eq!(map_keystroke(key, None, true, false, false), write(&[0x0f]));
        for shift in [false, true] {
            let got = map_keystroke(key, Some(key), false, shift, false);
            assert!(!matches!(got, InputAction::Shortcut(_)), "{got:?}");
        }
    }
}

#[test]
fn the_new_chord_leaves_the_others_as_they_were() {
    use AppShortcut as S;
    for (shortcut, letter) in [
        (S::ReopenTab, 'O'),
        (S::NewWorkspace, 'N'),
        (S::SplitRight, 'D'),
        (S::SplitDown, 'E'),
        (S::ClosePane, 'W'),
        (S::ToggleDiff, 'G'),
        (S::CodePeek, 'R'),
        (S::ToggleBarn, 'B'),
        (S::TogglePalette, 'P'),
        (S::ToggleSync, 'S'),
        (S::ToggleZen, 'Z'),
        (S::ToggleFrost, 'T'),
        (S::CopyBuffer, 'C'),
        (S::PasteClipboard, 'Y'),
    ] {
        let key = letter.to_ascii_lowercase().to_string();
        let got = map_keystroke(&key, None, true, true, false);
        assert_eq!(got, InputAction::Shortcut(shortcut), "{letter}");
        assert_eq!(label(shortcut), Some(format!("^⇧{letter}")));
        assert_eq!(long_label(shortcut), Some(format!("Ctrl+Shift+{letter}")));
    }
}

fn names(mgr: &WorkspaceManager) -> Vec<String> {
    mgr.workspaces().iter().map(|w| w.name.clone()).collect()
}

/// Tabs named a, b, c in one folder.
fn three_tabs(folder: &Path) -> (WorkspaceManager, Vec<WorkspaceId>) {
    let mut mgr = WorkspaceManager::new();
    let ids = ["a", "b", "c"]
        .map(|name| {
            mgr.create_workspace(name.to_string(), folder.to_path_buf())
                .0
        })
        .to_vec();
    (mgr, ids)
}

/// Each press takes its tab at once; the tabs are put back in the order of the presses.
#[test]
fn two_presses_put_back_the_two_tabs_closed_last() {
    let folder = std::env::temp_dir();
    for (first, second) in [(0, 1), (1, 0), (2, 0), (0, 2), (1, 2), (2, 1)] {
        let (mut mgr, ids) = three_tabs(&folder);
        for at in [first, second] {
            mgr.close_workspace(ids[at]).expect("closes");
        }
        let taken = [mgr.take_closed(), mgr.take_closed()];
        let found: Vec<_> = taken
            .into_iter()
            .flatten()
            .map(|closed| (closed.find_folders(), closed))
            .collect();
        assert_eq!(found.len(), 2);
        let mut last = None;
        for (folders, closed) in found {
            last = mgr.reopen(closed, &folders);
        }
        assert_eq!(names(&mgr), ["a", "b", "c"], "{first} {second}");
        assert_eq!(mgr.active_workspace_id(), last);
        let shown = last
            .and_then(|id| mgr.workspace(id))
            .map(|w| w.name.as_str());
        assert_eq!(shown, Some(["a", "b", "c"][first]));
    }
}

#[test]
fn nothing_closed_or_no_folder_changes_nothing_and_the_next_still_runs() {
    let mut mgr = WorkspaceManager::new();
    assert!(mgr.take_closed().is_none());

    // A relative folder is never found.
    let (mut mgr, ids) = three_tabs(&std::env::temp_dir());
    let (gone, _) = mgr.create_workspace("gone".to_string(), PathBuf::from("gone"));
    for id in [ids[1], gone] {
        mgr.close_workspace(id).expect("closes");
    }
    let lost = mgr.take_closed().expect("gone");
    let kept = mgr.take_closed().expect("b");
    let before = (mgr.revision(), names(&mgr), mgr.active_workspace_id());
    let folders = lost.find_folders();
    assert!(mgr.reopen(lost, &folders).is_none());
    assert_eq!(
        (mgr.revision(), names(&mgr), mgr.active_workspace_id()),
        before
    );
    let folders = kept.find_folders();
    assert!(mgr.reopen(kept, &folders).is_some());
    assert_eq!(names(&mgr), ["a", "b", "c"]);
    assert!(mgr.take_closed().is_none());
}

/// The lookup can take seconds: it must leave the window and the manager free.
#[test]
fn folders_are_looked_up_in_the_background_without_the_lock() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/closing.rs");
    let source = fs::read_to_string(path).expect("source is readable");
    let source: String = source.split_whitespace().collect();
    let opening = "background_executor().spawn(asyncmove{";
    let start = source.find(opening).expect("background lookup") + opening.len();
    let mut depth = 1;
    let end = source[start..]
        .find(|c| {
            depth += i32::from(c == '{') - i32::from(c == '}');
            depth == 0
        })
        .expect("closure ends");
    let body = &source[start..start + end];
    assert!(body.contains("find_folders()"), "{body}");
    assert!(!body.contains("lock()"), "{body}");
    assert_eq!(source.matches("find_folders()").count(), 1);
}

/// Keys that are, hold or look like the letter, and every other printable one.
fn keys() -> Vec<String> {
    let named = [
        "",
        "oo",
        " o",
        "o ",
        "ö",
        "Ö",
        "ο",
        "0",
        "tab",
        "enter",
        "escape",
        "insert",
        "space",
        "backspace",
        "pageup",
        "f1",
    ];
    (' '..='~')
        .map(String::from)
        .chain(named.map(String::from))
        .collect()
}

#[test]
fn no_other_key_or_modifier_reopens() {
    let reopen = InputAction::Shortcut(AppShortcut::ReopenTab);
    let mut cases = 0;
    for key in keys() {
        for key_char in [None, Some(""), Some(key.as_str()), Some("ø")] {
            for bits in 0..8u8 {
                let (ctrl, shift, alt) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                let got = map_keystroke(&key, key_char, ctrl, shift, alt);
                let chord = key.eq_ignore_ascii_case("o") && ctrl && shift && !alt;
                assert_eq!(got == reopen, chord, "{key:?} {key_char:?} {bits}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, (95 + 16) * 4 * 8);
}

/// Q has no chord, so apart from the new one O must act like it.
#[test]
fn without_the_chord_o_is_a_letter_like_any_other() {
    let as_o = |action: InputAction| match action {
        InputAction::WritePty(bytes) if bytes == [0x11] => InputAction::WritePty(vec![0x0f]),
        InputAction::WritePty(bytes) => InputAction::WritePty(
            bytes
                .into_iter()
                .map(|b| match b {
                    b'q' => b'o',
                    b'Q' => b'O',
                    other => other,
                })
                .collect(),
        ),
        other => other,
    };
    for (o, q) in [("o", "q"), ("O", "Q")] {
        for (o_char, q_char) in [(None, None), (Some(""), Some("")), (Some(o), Some(q))] {
            for bits in 0..8u8 {
                let (ctrl, shift, alt) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                if ctrl && shift && !alt {
                    continue;
                }
                let want = as_o(map_keystroke(q, q_char, ctrl, shift, alt));
                let got = map_keystroke(o, o_char, ctrl, shift, alt);
                assert_eq!(got, want, "{o} {o_char:?} {bits}");
            }
        }
    }
}

/// Every way to close some of `left`, in every order.
fn close_orders(left: &[usize]) -> Vec<Vec<usize>> {
    let mut orders = Vec::new();
    for &first in left {
        let others: Vec<usize> = left.iter().copied().filter(|&at| at != first).collect();
        orders.push(vec![first]);
        for mut rest in close_orders(&others) {
            rest.insert(0, first);
            orders.push(rest);
        }
    }
    orders
}

fn shown(mgr: &WorkspaceManager) -> Option<String> {
    let id = mgr.active_workspace_id()?;
    mgr.workspace(id).map(|w| w.name.clone())
}

/// `count` tabs, those in the bit set `gone` in a folder that is never found, closed in `order`.
fn closed_tabs(count: usize, gone: u32, order: &[usize]) -> WorkspaceManager {
    let mut mgr = WorkspaceManager::new();
    let ids: Vec<WorkspaceId> = (0..count)
        .map(|at| {
            let folder = if gone & (1 << at) != 0 {
                PathBuf::from("gone")
            } else {
                std::env::temp_dir()
            };
            mgr.create_workspace(at.to_string(), folder).0
        })
        .collect();
    for &at in order {
        mgr.close_workspace(ids[at]).expect("closes");
    }
    mgr
}

/// Presses during a lookup take their tabs before any is put back. That must end as one press
/// after the other does, whatever was closed and whichever folder is lost.
#[test]
fn quick_presses_end_like_slow_ones() {
    let mut cases = 0;
    for count in 1..=4 {
        let all: Vec<usize> = (0..count).collect();
        for order in close_orders(&all) {
            for gone in 0..1u32 << count {
                let case = format!("{count} tabs, closed {order:?}, gone {gone:b}");
                let mut slow = closed_tabs(count, gone, &order);
                let before = shown(&slow);
                while let Some(closed) = slow.take_closed() {
                    let folders = closed.find_folders();
                    slow.reopen(closed, &folders);
                }

                let mut quick = closed_tabs(count, gone, &order);
                let taken: Vec<_> = std::iter::from_fn(|| quick.take_closed()).collect();
                assert_eq!(taken.len(), order.len(), "{case}");
                for closed in taken {
                    let folders = closed.find_folders();
                    quick.reopen(closed, &folders);
                }
                assert_eq!(names(&quick), names(&slow), "{case}");
                assert_eq!(shown(&quick), shown(&slow), "{case}");

                let lost = |at: &usize| order.contains(at) && gone & (1 << at) != 0;
                let mut row = names(&quick);
                if !all.iter().any(lost) {
                    let original: Vec<String> = all.iter().map(usize::to_string).collect();
                    assert_eq!(row, original, "{case}");
                }
                row.sort();
                let kept: Vec<String> = all
                    .iter()
                    .filter(|at| !lost(at))
                    .map(usize::to_string)
                    .collect();
                assert_eq!(row, kept, "{case}");
                // Put back newest first, so the last one shown is the one closed first.
                let last = order.iter().find(|at| !lost(at));
                let want = last.map(usize::to_string).or(before);
                assert_eq!(shown(&quick), want, "{case}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 2 + 4 * 4 + 15 * 8 + 64 * 16);
}
