//! A terminal has the rows and columns that its pane, as drawn, shows. A pane is never drawn
//! under its minimum: its neighbours give up the room, and the canvas grows when all are at it.
use std::collections::BTreeMap;

use arvine::layout::compute_pane_grid_sizes;
use arvine_mux::workspace::SplitAxis::{self, Horizontal, Vertical};
use arvine_mux::workspace::SplitNode::{self, Leaf, Split};

// The drawn numbers, written again here on purpose.
const MIN: (f32, f32) = (380.0, 100.0);
const GAP: f32 = 3.0;
/// Border and padding beside the text; border, header and padding above and below it.
const CHROME: (f32, f32) = (18.0, 48.0);
const CELLS: [(f32, f32); 3] = [(6.6, 19.0), (7.7, 21.0), (13.2, 38.0)];
const RATIOS: [f32; 5] = [0.1, 0.3, 0.5, 0.9, f32::NAN];

fn split(axis: SplitAxis, ratio: f32, a: SplitNode, b: SplitNode) -> SplitNode {
    Split {
        axis,
        ratio,
        first: Box::new(a),
        second: Box::new(b),
    }
}

/// Smallest (width, height) the drawn node can have.
fn least(node: &SplitNode) -> (f32, f32) {
    match node {
        Leaf(_) => MIN,
        Split {
            axis,
            first,
            second,
            ..
        } => {
            let (a, b) = (least(first), least(second));
            match axis {
                Horizontal => (a.0 + GAP + b.0, a.1.max(b.1)),
                Vertical => (a.0.max(b.0), a.1 + GAP + b.1),
            }
        }
    }
}

/// The drawn (width, height) of every pane in a box of `size`.
fn boxes(node: &SplitNode, size: (f32, f32), out: &mut BTreeMap<u64, (f32, f32)>) {
    let Split {
        axis,
        ratio,
        first,
        second,
    } = node
    else {
        if let Leaf(id) = node {
            out.insert(*id, size);
        }
        return;
    };
    let across = *axis == Horizontal;
    let pick = |p: (f32, f32)| if across { p.0 } else { p.1 };
    let room = pick(size) - GAP;
    let (min_a, min_b) = (pick(least(first)), pick(least(second)));
    // As drawn: the ratio stays in the range the mux accepts, a broken one centres.
    let share = if ratio.is_finite() {
        ratio.clamp(0.1, 0.9)
    } else {
        0.5
    };
    let mut a = room * share;
    if a < min_a {
        a = min_a;
    } else if room - a < min_b {
        a = room - min_b;
    }
    let sized = |len: f32| if across { (len, size.1) } else { (size.0, len) };
    boxes(first, sized(a), out);
    boxes(second, sized(room - a), out);
}

/// Whether `got` is the count of whole cells in `px`, within 0.1 px of rounding.
fn counts(got: u16, px: f32, cell: f32, (lo, hi): (f32, f32)) -> bool {
    let n = |px: f32| (px / cell).floor().clamp(lo, hi);
    (n(px - 0.1)..=n(px + 0.1)).contains(&f32::from(got))
}

/// Panes of `tree` whose terminal differs from what their drawn box shows.
fn wrong(tree: &SplitNode, window: (f32, f32), cell: (f32, f32)) -> Vec<String> {
    let got = compute_pane_grid_sizes(tree, window.0, window.1, cell);
    let min = least(tree);
    let mut drawn = BTreeMap::new();
    boxes(tree, (window.0.max(min.0), window.1.max(min.1)), &mut drawn);
    assert_eq!(got.len(), drawn.len(), "{tree:?}");
    got.iter()
        .filter(|(id, (cols, rows))| {
            let (w, h) = drawn[*id];
            !counts(*cols, w - CHROME.0, cell.0, (20.0, 400.0))
                || !counts(*rows, h - CHROME.1, cell.1, (2.0, 150.0))
        })
        .map(|(id, got)| {
            format!(
                "pane {id} {:?} got {got:?}, window {window:?}, cell {cell:?}, {tree:?}",
                drawn[id]
            )
        })
        .collect()
}

/// Every split tree with `n` panes, numbered from `from`, the ratios taking turns by depth.
fn trees(n: u64, from: u64, ratios: (f32, f32), axes: &[SplitAxis]) -> Vec<SplitNode> {
    if n == 1 {
        return vec![Leaf(from)];
    }
    let mut out = Vec::new();
    for left in 1..n {
        for a in trees(left, from, (ratios.1, ratios.0), axes) {
            for b in trees(n - left, from + left, (ratios.1, ratios.0), axes) {
                for &axis in axes {
                    out.push(split(axis, ratios.0, a.clone(), b.clone()));
                }
            }
        }
    }
    out
}

fn sweep(panes: u64, axes: &[SplitAxis], windows: &[(f32, f32)]) {
    let mut bad = Vec::new();
    for n in 1..=panes {
        for r1 in RATIOS {
            for r2 in RATIOS {
                for tree in trees(n, 1, (r1, r2), axes) {
                    for &window in windows {
                        for cell in CELLS {
                            bad.extend(wrong(&tree, window, cell));
                        }
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} panes, first: {}", bad.len(), bad[0]);
}

#[test]
fn rows_of_every_stack_follow_the_drawn_height() {
    let windows: Vec<(f32, f32)> = [30.0, 100.0, 162.0, 250.0, 400.0, 700.0, 1010.0, 3000.0]
        .map(|h| (900.0, h))
        .into();
    sweep(4, &[Vertical], &windows);
}

#[test]
fn mixed_splits_follow_the_drawn_box_on_both_axes() {
    sweep(
        4,
        &[Horizontal, Vertical],
        &[
            (300.0, 90.0),
            (952.0, 230.0),
            (1132.0, 410.0),
            (1872.0, 1010.0),
            (3800.0, 2100.0),
        ],
    );
}

#[test]
fn exact_counts_with_and_without_a_held_pane() {
    let two = |axis, ratio| split(axis, ratio, Leaf(1), Leaf(2));
    let cases = [
        ("alone", Leaf(1), (1000.0, 800.0), vec![(148, 39)]),
        (
            "row",
            two(Horizontal, 0.5),
            (1132.0, 800.0),
            vec![(82, 39); 2],
        ),
        (
            "stack",
            two(Vertical, 0.5),
            (1000.0, 800.0),
            vec![(148, 18); 2],
        ),
        // The second pane is held at 100 px: the first gets 197 px, not 267.
        (
            "held below",
            two(Vertical, 0.9),
            (1000.0, 300.0),
            vec![(148, 7), (148, 2)],
        ),
        (
            "held above",
            two(Vertical, 0.1),
            (1000.0, 300.0),
            vec![(148, 2), (148, 7)],
        ),
        // The second pane is held at 380 px: the first gets 749 px, not 1016.
        (
            "held right",
            two(Horizontal, 0.9),
            (1132.0, 800.0),
            vec![(110, 39), (54, 39)],
        ),
        (
            "all held",
            two(Vertical, 0.5),
            (1000.0, 10.0),
            vec![(148, 2); 2],
        ),
    ];
    for (name, tree, (w, h), want) in cases {
        let got: Vec<(u16, u16)> = compute_pane_grid_sizes(&tree, w, h, CELLS[0])
            .into_values()
            .collect();
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn bad_window_and_cell_sizes_do_not_panic() {
    let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -50.0, 0.0];
    let tree = split(
        Vertical,
        f32::INFINITY,
        Leaf(1),
        split(Horizontal, -1.0, Leaf(2), Leaf(3)),
    );
    for x in bad {
        for y in bad {
            for cell in CELLS {
                for (cols, rows) in compute_pane_grid_sizes(&tree, x, y, cell).into_values() {
                    assert!(cols >= 20 && rows >= 2, "{x} {y}: {cols}x{rows}");
                }
            }
            assert_eq!(
                compute_pane_grid_sizes(&tree, 1000.0, 800.0, (x, y)).len(),
                3
            );
        }
    }
}

/// Numbers in 0..1, the same on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % 100_000) as f32 / 100_000.0
    }

    /// A tree of `panes` leaves numbered from `from`, with ratios also outside the range.
    fn tree(&mut self, panes: u64, from: u64) -> SplitNode {
        if panes == 1 {
            return Leaf(from);
        }
        let left = 1 + (self.roll() * (panes - 1) as f32) as u64;
        let axis = if self.roll() < 0.5 {
            Horizontal
        } else {
            Vertical
        };
        let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1.0];
        let ratio = match (self.roll() * 16.0) as usize {
            i if i < odd.len() => odd[i],
            _ => self.roll(),
        };
        let first = self.tree(left, from);
        let second = self.tree(panes - left, from + left);
        split(axis, ratio, first, second)
    }
}

#[test]
fn deep_random_trees_follow_the_drawn_box() {
    let mut dice = Dice(0x5eed_1234_abcd_0001);
    let mut bad = Vec::new();
    let mut panes = 0;
    for case in 0..20_000 {
        let n = 1 + case % 12;
        let tree = dice.tree(n, 1);
        let window = (dice.roll() * 6000.0, dice.roll() * 3000.0);
        let cell = (5.0 + dice.roll() * 15.0, 10.0 + dice.roll() * 35.0);
        panes += n;
        bad.extend(wrong(&tree, window, cell));
    }
    assert!(panes > 100_000, "{panes}");
    assert!(bad.is_empty(), "{} panes, first: {}", bad.len(), bad[0]);
}

#[test]
fn a_larger_window_never_takes_cells_away_and_no_size_is_off() {
    let mut bad = Vec::new();
    for ratio in [0.1, 0.37, 0.5, 0.9] {
        for axis in [Horizontal, Vertical] {
            let tree = split(
                axis,
                ratio,
                Leaf(1),
                split(axis, 1.0 - ratio, Leaf(2), Leaf(3)),
            );
            let mut before = BTreeMap::new();
            // Every half pixel, across all the sizes where a minimum takes or gives up.
            for step in 0..8000 {
                let len = step as f32 / 2.0;
                let window = match axis {
                    Horizontal => (len, 700.0),
                    Vertical => (900.0, len),
                };
                bad.extend(wrong(&tree, window, CELLS[0]));
                let got = compute_pane_grid_sizes(&tree, window.0, window.1, CELLS[0]);
                for (id, (cols, rows)) in &before {
                    let now = got[id];
                    assert!(
                        now.0 >= *cols && now.1 >= *rows,
                        "pane {id} shrank at {len}: {tree:?}"
                    );
                }
                before = got;
            }
        }
    }
    assert!(bad.is_empty(), "{} panes, first: {}", bad.len(), bad[0]);
}

#[test]
fn panes_with_room_keep_the_counts_of_the_plain_share() {
    // The rule before minimums counted: each side takes its share of the room.
    fn shares(node: &SplitNode, size: (f32, f32), out: &mut BTreeMap<u64, (f32, f32)>) {
        match node {
            Leaf(id) => {
                out.insert(*id, size);
            }
            Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let r = ratio.clamp(0.1, 0.9);
                let part = |len: f32, r: f32| (len - GAP).max(0.0) * r;
                let (a, b) = match axis {
                    Horizontal => (
                        (part(size.0, r), size.1),
                        ((size.0 - GAP) - part(size.0, r), size.1),
                    ),
                    Vertical => (
                        (size.0, part(size.1, r)),
                        (size.0, (size.1 - GAP) - part(size.1, r)),
                    ),
                };
                shares(first, a, out);
                shares(second, b, out);
            }
        }
    }
    let mut checked = 0;
    for r1 in [0.1, 0.25, 0.5, 0.7, 0.9] {
        for r2 in [0.3, 0.5, 0.8] {
            for tree in (1..=4).flat_map(|n| trees(n, 1, (r1, r2), &[Horizontal, Vertical])) {
                for window in [(1872.0, 1010.0), (3800.0, 2100.0), (7000.0, 4000.0)] {
                    let mut plain = BTreeMap::new();
                    shares(&tree, window, &mut plain);
                    // Room: every pane's share is at least its minimum and held six rows.
                    if plain
                        .values()
                        .any(|&(w, h)| w < MIN.0 || h < 48.0 + 6.0 * 19.0)
                    {
                        continue;
                    }
                    let got = compute_pane_grid_sizes(&tree, window.0, window.1, CELLS[0]);
                    for (id, (cols, rows)) in got {
                        let (w, h) = plain[&id];
                        checked += 1;
                        assert!(
                            counts(cols, w - CHROME.0, 6.6, (20.0, 400.0))
                                && counts(rows, h - CHROME.1, 19.0, (6.0, 150.0)),
                            "pane {id} {cols}x{rows}, share {w}x{h}, {tree:?}"
                        );
                    }
                }
            }
        }
    }
    assert!(checked > 2000, "{checked}");
}

#[test]
fn twenty_panes_in_one_line_are_all_at_their_minimum() {
    let line = |axis| (2..=20u64).fold(Leaf(1), |rest, id| split(axis, 0.5, rest, Leaf(id)));
    for (axis, want) in [(Horizontal, (54, 39)), (Vertical, (148, 2))] {
        let window = match axis {
            Horizontal => (100.0, 800.0),
            Vertical => (1000.0, 90.0),
        };
        let got = compute_pane_grid_sizes(&line(axis), window.0, window.1, CELLS[0]);
        assert_eq!(got.len(), 20);
        assert!(got.values().all(|g| *g == want), "{axis:?}: {got:?}");
    }
}
