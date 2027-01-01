//! A pane is drawn as wide as its split ratio and the fixed minimums say, whatever text it
//! holds. The terminal in it must have no more columns than that width shows: the rest of
//! every line would be cut off at the pane's right edge.
#![allow(warnings, clippy::all)]

use std::collections::BTreeMap;

use arvine::layout::compute_pane_grid_sizes;
use arvine_mux::workspace::SplitAxis::{self, Horizontal, Vertical};
use arvine_mux::workspace::SplitNode::{self, Leaf, Split};

/// The plan's numbers: narrowest pane, divider, and the border and padding beside the text.
const MIN: f32 = 380.0;
const GAP: f32 = 3.0;
const CHROME: f32 = 2.0 + 16.0;
const HEIGHT: f32 = 800.0;
const MAX_COLS: u16 = 400;
const CELL: (f32, f32) = (6.6, 19.0);

fn split(axis: SplitAxis, ratio: f32, a: SplitNode, b: SplitNode) -> SplitNode {
    Split {
        axis,
        ratio,
        first: Box::new(a),
        second: Box::new(b),
    }
}

fn min_width(node: &SplitNode) -> f32 {
    match node {
        Leaf(_) => MIN,
        Split {
            axis,
            first,
            second,
            ..
        } => {
            let (a, b) = (min_width(first), min_width(second));
            if *axis == Horizontal {
                a + GAP + b
            } else {
                a.max(b)
            }
        }
    }
}

/// Width of every pane inside `width`. With `floors`, as it is drawn: both sides keep their
/// minimum. Without, the plain share of the ratio.
fn widths(node: &SplitNode, width: f32, floors: bool, out: &mut BTreeMap<u64, f32>) {
    match node {
        Leaf(id) => {
            out.insert(*id, width.max(MIN));
        }
        Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let ratio = if ratio.is_finite() { *ratio } else { 0.5 };
            let (mut a, mut b) = (width, width);
            if *axis == Horizontal {
                let room = (width - GAP).max(0.0);
                a = room * ratio;
                if floors {
                    a = a.min(room - min_width(second)).max(min_width(first));
                }
                b = room - a;
            }
            widths(first, a, floors, out);
            widths(second, b, floors, out);
        }
    }
}

fn drawn(node: &SplitNode, canvas: f32) -> BTreeMap<u64, f32> {
    let mut out = BTreeMap::new();
    widths(node, canvas.max(min_width(node)), true, &mut out);
    out
}

fn text_width(cols: u16, cell: f32) -> f32 {
    f32::from(cols) * cell + CHROME
}

#[test]
fn first_of_three_panes_has_no_columns_past_its_right_edge() {
    // A window 1180 px wide, split right twice: three panes of 380 px, wider than the canvas.
    let tree = split(
        Horizontal,
        0.5,
        Leaf(1),
        split(Horizontal, 0.5, Leaf(2), Leaf(3)),
    );
    let got = compute_pane_grid_sizes(&tree, 1132.0, HEIGHT, CELL);
    assert_eq!(got.len(), 3);
    for (id, (cols, _)) in got {
        let text = text_width(cols, CELL.0);
        assert!(
            text <= MIN + 0.1,
            "pane {id}: {cols} columns need {text} px, the pane is {MIN} px wide"
        );
        assert_eq!(cols, 54, "pane {id}: 362 px of text at 6.6 px a column");
    }
}

/// Every split tree with `n` panes, numbered from `from`, for one pair of ratios.
fn trees(n: u64, from: u64, ratios: (f32, f32)) -> Vec<SplitNode> {
    if n == 1 {
        return vec![Leaf(from)];
    }
    let mut out = Vec::new();
    for left in 1..n {
        for a in trees(left, from, (ratios.1, ratios.0)) {
            for b in trees(n - left, from + left, (ratios.1, ratios.0)) {
                for axis in [Horizontal, Vertical] {
                    out.push(split(axis, ratios.0, a.clone(), b.clone()));
                }
            }
        }
    }
    out
}

#[test]
fn no_pane_of_any_layout_has_columns_past_its_right_edge() {
    let ratios = [0.1, 0.3, 0.5, 0.9, f32::NAN];
    let canvases = [300.0, 700.0, 952.0, 1132.0, 1352.0, 1872.0, 3800.0];
    let mut cases = 0;
    let mut wrong = Vec::new();
    for n in 1..=4 {
        for r1 in ratios {
            for r2 in ratios {
                for tree in trees(n, 1, (r1, r2)) {
                    for canvas in canvases {
                        for cell in [CELL, (7.7, 21.0), (13.2, 38.0)] {
                            cases += 1;
                            let got = compute_pane_grid_sizes(&tree, canvas, HEIGHT, cell);
                            let shown = drawn(&tree, canvas);
                            let mut share = BTreeMap::new();
                            widths(&tree, canvas.max(MIN), false, &mut share);
                            assert_eq!(got.len() as u64, n);
                            for (id, (cols, _)) in got {
                                let (w, s) = (shown[&id], share[&id]);
                                let fits = text_width(cols, cell.0) <= w + 0.1;
                                // Nor may a pane give up columns it has the room for.
                                let full = cols == MAX_COLS
                                    || text_width(cols + 1, cell.0) > w.min(s) - 0.1;
                                if !fits || !full {
                                    wrong.push(format!(
                                        "pane {id}, {w} px wide: {cols} columns of {} px, \
                                         canvas {canvas}, {tree:?}",
                                        cell.0
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    // 1, 2, 8 and 40 trees for 1 to 4 panes.
    assert_eq!(cases, (1 + 2 + 8 + 40) * 25 * 7 * 3);
    assert!(
        wrong.is_empty(),
        "{} panes, first: {}",
        wrong.len(),
        wrong[0]
    );
}

#[test]
fn keeps_every_column_of_panes_that_have_room() {
    let three = split(
        Horizontal,
        1.0 / 3.0,
        Leaf(1),
        split(Horizontal, 0.5, Leaf(2), Leaf(3)),
    );
    // (layout, canvas, columns by pane): (room * share - 18) / 6.6, rounded down.
    for (tree, canvas, want) in [
        (Leaf(1), 1132.0, vec![168]),
        (
            split(Horizontal, 0.5, Leaf(1), Leaf(2)),
            1132.0,
            vec![82, 82],
        ),
        (
            split(Horizontal, 0.6, Leaf(1), Leaf(2)),
            1132.0,
            vec![99, 65],
        ),
        (
            split(Vertical, 0.5, Leaf(1), Leaf(2)),
            1132.0,
            vec![168, 168],
        ),
        (three, 1872.0, vec![91, 91, 91]),
    ] {
        let got = compute_pane_grid_sizes(&tree, canvas, HEIGHT, CELL);
        let cols: Vec<u16> = got.values().map(|g| g.0).collect();
        assert_eq!(cols, want, "{canvas} {tree:?}");
    }
}
