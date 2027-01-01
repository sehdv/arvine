//! Closing a tab uses up the whole click: the further presses of the same double or triple
//! click do nothing in the tab row.

use super::ClosingClick;

/// What was pressed, and whether that press closes a tab or asks to close it.
#[derive(Debug, Clone, Copy)]
enum On {
    Body,
    Close,
    Middle,
    New,
    Peek,
    PeekClose,
    PeekMiddle,
}

impl On {
    fn closes(self) -> bool {
        matches!(
            self,
            On::Close | On::Middle | On::PeekClose | On::PeekMiddle
        )
    }
}

#[test]
fn a_closing_click_does_nothing_more_in_the_row() {
    use On::{Body, Close, Middle, New, Peek, PeekClose, PeekMiddle};
    // Presses in order: what was pressed, its click count, whether it may act.
    let runs: &[&[(On, usize, bool)]] = &[
        // Kept: one press closes one tab, and two separate presses close two.
        &[(Close, 1, true)],
        &[(Close, 1, true), (Close, 1, true)],
        &[(Middle, 1, true), (Middle, 1, true)],
        // Kept: a double click on a name renames, and two quick presses on + open two tabs.
        &[(Body, 1, true), (Body, 2, true)],
        &[(New, 1, true), (New, 2, true), (New, 3, true)],
        &[(Peek, 1, true), (Peek, 2, true)],
        // The rest of a double or triple click that closed something.
        &[(Close, 1, true), (Close, 2, false), (Close, 3, false)],
        &[(Close, 1, true), (Body, 2, false), (Body, 3, false)],
        &[(Close, 1, true), (New, 2, false), (New, 3, false)],
        &[(Close, 1, true), (Peek, 2, false), (PeekClose, 3, false)],
        &[(Middle, 1, true), (Middle, 2, false), (Middle, 9, false)],
        &[(PeekClose, 1, true), (Close, 2, false), (New, 3, false)],
        &[
            (PeekMiddle, 1, true),
            (PeekMiddle, 2, false),
            (Body, 3, false),
        ],
        // A press with count 1 ends it.
        &[
            (Close, 1, true),
            (New, 2, false),
            (New, 1, true),
            (New, 2, true),
        ],
        &[(Close, 1, true), (Body, 1, true), (Body, 2, true)],
        &[
            (Close, 1, true),
            (Close, 2, false),
            (Close, 1, true),
            (Close, 2, false),
        ],
        // A later press of a double click can be the one that closes.
        &[
            (Body, 1, true),
            (Close, 2, true),
            (Close, 3, false),
            (New, 4, false),
        ],
    ];
    for run in runs {
        let mut click = ClosingClick::default();
        for (step, &(on, count, may)) in run.iter().enumerate() {
            let got = click.press(count, on.closes());
            assert_eq!(got, may, "step {step} of {run:?}");
        }
    }
}

/// Every series of up to five presses against the rule itself: a press with count 2 or more is
/// refused when a press that acted since the last count 1 closed something.
#[test]
fn every_short_series_follows_the_rule() {
    let presses: Vec<(usize, bool)> = (0..=3).flat_map(|n| [(n, false), (n, true)]).collect();
    let all = presses.len().pow(5);
    assert_eq!(all, 32_768);
    for series in 0..all {
        let mut click = ClosingClick::default();
        let mut used_up = false;
        let mut rest = series;
        for step in 0..5 {
            let (count, closes) = presses[rest % presses.len()];
            rest /= presses.len();
            if count < 2 {
                used_up = false;
            }
            let may = !used_up;
            used_up |= may && closes;
            assert_eq!(click.press(count, closes), may, "{series} at {step}");
        }
    }
}

/// A click that goes on for long, or a count far past a triple click, stays used up, and the
/// next count 1 still ends it.
#[test]
fn a_long_or_huge_click_stays_used_up_until_count_one() {
    let counts: Vec<usize> = (2..=1000)
        .chain([usize::from(u16::MAX), usize::MAX - 1, usize::MAX])
        .collect();
    assert_eq!(counts.len(), 1002);
    for closes in [false, true] {
        let mut click = ClosingClick::default();
        assert!(click.press(1, true));
        for &count in &counts {
            // Neither kind of refused press ends or restarts anything.
            assert!(!click.press(count, closes), "{count} {closes}");
            assert!(!click.press(count, !closes), "{count} {closes}");
        }
        assert!(click.press(1, false), "{closes}");
        assert!(click.press(2, false), "{closes}");
    }
}

/// With nothing closed yet every press acts, also when its first press went elsewhere and the
/// row only sees a later one.
#[test]
fn a_row_that_closed_nothing_refuses_no_press() {
    for count in [0, 1, 2, 3, 4, usize::MAX] {
        for closes in [false, true] {
            let mut row = super::TabRow::default();
            assert!(row.click.press(count, closes), "{count} {closes}");
            // Drawing the row again between presses changes nothing about the click.
            row.scroll_target(None, false);
            assert_eq!(row.click.press(2, false), !closes, "{count} {closes}");
        }
    }
}
