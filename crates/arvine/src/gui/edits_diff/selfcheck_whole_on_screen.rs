//! Whole file or changes only, on screen.

use super::tests::{numbered, All};
use super::*;

/// 40 lines with line 20 changed and lines 30 and 31 removed. Side by side: a fold, pairs 16 to
/// 22, a fold from 23, pairs 26 to 33, a fold from 34.
fn mixed() -> (Option<String>, String) {
    let new = numbered(40, 20).replace("line 30\nline 31\n", "");
    (Some(numbered(40, 0)), new)
}

/// One file, selected and loaded, not in review-all.
fn one(file: (Option<String>, String)) -> (All, String) {
    let mut all = All::edited(&[file]);
    all.act(Action::ToggleReviewAll);
    all.load();
    let id = all.review.selected.clone().expect("the test's own file");
    (all, id)
}

fn wheel_to(all: &All, row: f32) {
    let handle = all.view.scroll.0.borrow().base_handle.clone();
    handle.set_offset(point(px(0.), px(-row * ROW)));
}

fn top(all: &All) -> (Option<usize>, Option<Side>) {
    let place = all.view.place(all.view.y()).expect("the test's own file");
    (place.pair, place.side)
}

#[test]
fn a_ten_line_file_has_other_rows_whole_and_keeps_its_folds() {
    let (mut all, id) = one((Some(numbered(10, 0)), numbered(10, 5)));
    let rows = |all: &All| (all.view.sections[0].rows.len(), all.view.rows());
    assert_eq!(rows(&all), (9, 9));
    all.act(Action::ToggleWhole(id.clone()));
    assert_eq!(rows(&all), (9, 11));
    all.act(Action::ToggleWhole(id.clone()));
    assert_eq!(rows(&all), (9, 9));
    all.act(Action::ToggleFold(id.clone(), 0));
    for want in [11, 10] {
        all.act(Action::ToggleWhole(id.clone()));
        assert_eq!(all.view.rows(), want);
    }
    assert_eq!(all.view.sections[0].open, HashSet::from([0]));
}

#[test]
fn the_line_at_the_top_stays_through_both_switches() {
    let (old, new) = (Some(Side::Old), Some(Side::New));
    // Row at the top side by side, the whole view's row for it, and the line.
    for (from, to, pair, side) in [
        (1, 16, 16, new),
        (4, 20, 19, new),
        (12, 30, 29, old),
        (13, 31, 30, old),
        (14, 32, 31, new),
        // A fold stands for its first hidden line.
        (0, 0, 0, new),
        (8, 24, 23, new),
    ] {
        let (mut all, id) = one(mixed());
        wheel_to(&all, from as f32 + 0.5);
        all.act(Action::ToggleWhole(id.clone()));
        assert_eq!(top(&all), (Some(pair), side), "row {from}");
        assert_eq!(all.view.y(), (to as f32 + 0.5) * ROW, "row {from}");
        all.act(Action::ToggleWhole(id));
        assert_eq!(all.view.y(), (from as f32 + 0.5) * ROW, "row {from}");
    }
}

#[test]
fn a_line_of_the_whole_file_leads_to_its_row_or_fold() {
    // Row of the whole view, then the row side by side.
    for (from, to) in [(19, 4), (20, 4), (31, 13), (5, 0), (25, 8), (40, 17)] {
        let (mut all, id) = one(mixed());
        all.act(Action::ToggleWhole(id.clone()));
        wheel_to(&all, from as f32);
        all.act(Action::ToggleWhole(id));
        assert_eq!(all.view.y(), to as f32 * ROW, "row {from}");
    }
}

#[test]
fn opening_whole_scrolls_to_the_first_change_once_it_is_loaded() {
    for (changed, row) in [(1, 0.), (20, 19.), (40, 39.)] {
        let file = (Some(numbered(40, 0)), numbered(40, changed));
        let mut all = All::edited(&[file]);
        let id = all.review.selected.clone().expect("the test's own file");
        all.act(Action::OpenWhole(id.clone()));
        assert_eq!(all.view.y(), 0., "nothing to scroll in yet");
        all.load();
        assert_eq!(all.view.y(), row * ROW, "line {changed}");
        // Only once: a later load leaves the position.
        wheel_to(&all, 7.);
        all.view.scrolled();
        all.act(Action::Reload);
        all.load();
        assert_eq!(all.view.y(), 7. * ROW, "line {changed}");
        // Back to the changes, then whole again with the diff there already.
        all.act(Action::OpenWhole(id.clone()));
        assert!(all.view.sections[0].whole.is_empty());
        all.act(Action::OpenWhole(id));
        assert_eq!(all.view.y(), row * ROW, "line {changed}, loaded");
    }
}

#[test]
fn every_text_has_the_toggle_and_only_text() {
    let section = |diff: Option<Diff>| Section {
        diff: diff.map(Arc::new),
        ..Section::default()
    };
    let text = |old: &[u8], new: &[u8]| Ok(arvine_mux::text_diff::diff(Some(old), Some(new)));
    for (diff, want) in [
        // No folds, no change, empty.
        (Some(text(b"a\n", b"b\n")), Some(false)),
        (Some(text(b"a\n", b"a\n")), Some(false)),
        (Some(text(b"", b"")), Some(false)),
        (Some(text(b"a\0", b"b")), None),
        (Some(Ok(FileDiff::TooLarge)), None),
        (Some(Err("unreadable".into())), None),
        (None, None),
    ] {
        let mut section = section(diff);
        assert_eq!(section.toggle(), want, "{:?}", section.diff);
        section.is_whole = true;
        assert_eq!(section.toggle(), want.map(|_| true));
    }
    let same = section(Some(text(b"a\n", b"a\n")));
    assert_eq!(same.first_change(), None);
}

#[test]
fn review_all_shows_each_file_its_own_way() {
    let file = (Some(numbered(10, 0)), numbered(10, 5));
    let mut all = All::edited(&[file.clone(), file]);
    all.load();
    let id = all.view.sections[1].id.clone();
    all.act(Action::ToggleWhole(id));
    let shown: Vec<_> = all
        .view
        .sections
        .iter()
        .map(|s| (s.first, s.len()))
        .collect();
    assert_eq!(shown, [(0, 10), (10, 12)]);
}

#[test]
fn a_comparison_has_its_own_view() {
    let (mut all, id) = one((Some(numbered(10, 0)), numbered(10, 5)));
    let path = all.view.sections[0].path.clone();
    let repo = all.dir.path().join("repo");
    std::fs::write(repo.join(path), "newer\n").expect("the test's own file");
    all.act(Action::Act(Act::Accept, id.clone()));
    all.act(Action::Compare);
    assert!(all.view.sections[0].whole.is_empty());
    all.act(Action::ToggleWhole(id));
    assert!(!all.view.sections[0].whole.is_empty());
}

#[test]
fn a_long_file_is_one_list_row_per_line_and_is_laid_out_once() {
    let (mut all, id) = one((Some(numbered(20_000, 0)), numbered(20_000, 10_000)));
    all.act(Action::ToggleWhole(id));
    // The list builds only the rows of the range it shows.
    assert_eq!(all.view.rows(), 20_001);
    let rows = all.view.sections[0].whole.as_ptr();
    all.act(Action::Reload);
    assert_eq!(all.view.sections[0].whole.as_ptr(), rows);
}

#[test]
fn the_longest_line_limits_the_sideways_scroll_of_each_view() {
    let (mut all, id) = one((None, format!("{}\n", "x".repeat(100))));
    let colours = Colours::of(
        "x",
        all.view.sections[0]
            .diff
            .as_deref()
            .expect("the test's own file"),
    );
    let number = all.view.sections[0].number;
    all.view.coloured(&id, number, colours);
    let longest = 100. * 6. + AFTER;
    for whole in [false, true] {
        if whole {
            all.act(Action::ToggleWhole(id.clone()));
        }
        for width in [200., 800., 5000.] {
            let room = if whole {
                width - GUTTER
            } else {
                width / 2. - NUMBER
            };
            let want = f32::max(longest - room, 0.);
            assert_eq!(all.view.past_edge(6., width), want, "{whole} {width}");
        }
    }
}
