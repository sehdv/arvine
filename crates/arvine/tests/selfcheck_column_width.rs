//! A pane's width comes from split ratios and fixed minimums, never from header text.

use std::path::PathBuf;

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

/// The source without blanks, so that rustfmt's line breaks do not matter.
fn code(rel: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    let src = std::fs::read_to_string(path).unwrap();
    src.split_whitespace().collect()
}

#[test]
fn every_box_of_the_split_tree_ignores_its_content() {
    let resize = code("src/gui/resize.rs");
    let gui = code("src/gui/mod.rs");
    for (name, src, needle) in [
        (
            "zero basis and both minimums",
            &resize,
            "div().flex_basis(px(0.))\
             .min_w(px(min_extent(node,SplitAxis::Horizontal)))\
             .min_h(px(min_extent(node,SplitAxis::Vertical)))",
        ),
        (
            "split side",
            &resize,
            "node_box(side).flex().flex_grow(share*10.0).overflow_hidden()",
        ),
        (
            "split",
            &resize,
            "node_box(node).relative().flex().flex_grow(1.0).overflow_hidden()",
        ),
        ("first side", &resize, "part(children.0,r,first)"),
        ("second side", &resize, "part(children.1,1.0-r,second)"),
        ("pane", &gui, "resize::node_box(node).flex_grow(1.)"),
    ] {
        assert!(src.contains(needle), "{name}: {needle}");
    }
    assert!(!resize.contains("::relative("), "percentage sizes are back");
    assert!(!resize.contains("flex_1()"), "percentage basis is back");
    for src in [&gui, &code("src/layout.rs")] {
        assert!(!src.contains("380"), "the pane minimum is written twice");
    }
}

#[test]
fn the_title_gives_way_before_the_buttons() {
    let header = code("src/gui/pane_header.rs");
    for (name, needle) in [
        (
            "left group may shrink",
            "div().min_w(px(0.)).overflow_hidden().flex()",
        ),
        ("dot keeps its size", "div().flex_shrink_0().w(px(6.))"),
        (
            "title is cut off",
            "div().min_w(px(0.)).truncate().text_color(t.text_primary()).child(title)",
        ),
        (
            "buttons keep their size",
            "div().flex_shrink_0().flex().flex_row().items_center().gap(Space::xs())\
             .child(div().id((\"pane-zoom\",pid))",
        ),
    ] {
        assert!(header.contains(needle), "{name}: {needle}");
    }
}
