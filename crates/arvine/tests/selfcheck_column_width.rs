//! A pane's width comes from split ratios and fixed minimums, never from header text.

use arvine::resize::{min_extent, GAP_PX, MIN_H_PX, MIN_W_PX};
use arvine_mux::workspace::SplitAxis::{self, Horizontal, Vertical};
use arvine_mux::workspace::SplitNode::{self, Leaf, Split};

fn split(axis: SplitAxis, a: SplitNode, b: SplitNode) -> SplitNode {
    Split {
        axis,
        ratio: 0.3,
        first: Box::new(a),
        second: Box::new(b),
    }
}

#[test]
fn minimums_follow_the_tree_alone() {
    let row = |n: u64| (1..n).fold(Leaf(0), |acc, id| split(Horizontal, acc, Leaf(id)));
    let stack = |n: u64| (1..n).fold(Leaf(0), |acc, id| split(Vertical, acc, Leaf(id)));
    let wide = |n: f32| n * MIN_W_PX + (n - 1.0) * GAP_PX;
    let tall = |n: f32| n * MIN_H_PX + (n - 1.0) * GAP_PX;
    let cases = [
        ("one pane", Leaf(1), MIN_W_PX, MIN_H_PX),
        ("side by side", row(2), wide(2.0), MIN_H_PX),
        ("stacked", stack(2), MIN_W_PX, tall(2.0)),
        (
            "stack beside a pane",
            split(Horizontal, stack(2), Leaf(9)),
            wide(2.0),
            tall(2.0),
        ),
        (
            "rows stacked",
            split(Vertical, row(3), row(2)),
            wide(3.0),
            tall(2.0),
        ),
        ("20 side by side", row(20), wide(20.0), MIN_H_PX),
        ("20 stacked", stack(20), MIN_W_PX, tall(20.0)),
    ];
    for (name, node, w, h) in cases {
        assert_eq!(min_extent(&node, Horizontal), w, "{name}: width");
        assert_eq!(min_extent(&node, Vertical), h, "{name}: height");
    }
    assert_eq!(MIN_W_PX, 380.0);
}
