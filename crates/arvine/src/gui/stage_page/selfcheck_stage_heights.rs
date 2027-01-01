//! Attack tests of the merge of the commit field with the heights of the staging page.

use super::*;

const COMMITS: [f32; 11] = [
    0.0, 0.5, 28.0, 52.0, 56.0, 117.6, 154.0, 304.0, 306.25, 400.0, 1000.0,
];

#[test]
fn every_commit_height_takes_itself_and_one_gap() {
    let whole = (1..=400).map(|n| n as f32);
    let odd = [-304.0, -0.5, -0.0, 0.0, f32::NAN, 0.25, 51.5, 1e6];
    let mut ran = 0;
    for commit in whole.chain(odd).chain(COMMITS) {
        let taken = if commit > 0.0 {
            commit + Space::XS
        } else {
            0.0
        };
        // Without a commit block the reserve is the one of the page before the merge.
        assert_eq!(fixed_height(commit, false), taken, "{commit}");
        let bar = ROW_H + Space::XS;
        assert_eq!(fixed_height(commit, true), taken + bar, "{commit} marked");
        ran += 1;
    }
    assert_eq!(ran, 400 + 8 + 11);
}

/// The blocks of the area as they are stacked, a gap between each two, fill the room or the
/// least height of the area: nothing is pushed out of it, the commit button neither.
#[test]
fn the_stacked_blocks_fill_the_area_and_the_lists_give_way_first() {
    let counts = [
        [0, 0],
        [0, 1],
        [1, 6],
        [6, 1],
        [3, 3],
        [6, 6],
        [500, usize::MAX],
    ];
    let mut ran = 0;
    for rows in counts {
        let natural = rows.map(|n| HEAD_H + ROW_H * n.min(LIST_ROWS) as f32);
        let one = rows.map(|n| HEAD_H + ROW_H * n.min(1) as f32);
        for (diff_min, marked) in [(ROW_H, false), (96.0, false), (96.0, true)] {
            for step in 0..3000 {
                let room = step as f32 * 0.5;
                let mut before = ([f32::MAX; 2], f32::MAX);
                for commit in COMMITS {
                    let at = format!("{room} {rows:?} {diff_min} {commit} {marked}");
                    let fixed = fixed_height(commit, marked);
                    let (lists, diff) = split(room, rows, diff_min, fixed);
                    // What the page asks of the area at the least.
                    let (least, least_diff) = split(0.0, rows, diff_min, fixed);
                    let minimum = least[0] + least[1] + least_diff + fixed + 2.0 * Space::XS;
                    let blocks = 3 + usize::from(commit > 0.0) + usize::from(marked);
                    let bar = if marked { ROW_H } else { 0.0 };
                    let others = commit + bar + Space::XS * (blocks - 1) as f32;
                    let used = lists[0] + lists[1] + diff + others;
                    assert!((used - room.max(minimum)).abs() < 0.01, "{at}: {used}");
                    assert_eq!(least, one, "{at}");
                    assert!(diff >= diff_min, "{at}");
                    let whole = |i: usize| (lists[i] - natural[i]).abs() < 0.01;
                    assert!(diff - diff_min < 0.01 || (whole(0) && whole(1)), "{at}");
                    // With room, both lists are whole and the diff takes the rest.
                    if room >= natural[0] + natural[1] + diff_min + others {
                        assert!(whole(0) && whole(1), "{at}: {lists:?}");
                        let rest = room - natural[0] - natural[1] - others;
                        assert!((diff - rest).abs() < 0.01, "{at}: {diff}");
                    }
                    // A taller commit block never gives the others more.
                    assert!(lists[0] <= before.0[0] + 0.01, "{at}");
                    assert!(lists[1] <= before.0[1] + 0.01, "{at}");
                    assert!(diff <= before.1 + 0.01, "{at}");
                    before = (lists, diff);
                    ran += 1;
                }
            }
        }
    }
    assert_eq!(ran, 7 * 3 * 3000 * 11);
}
