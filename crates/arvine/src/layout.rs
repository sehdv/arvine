use std::collections::BTreeMap;

use arvine_mux::workspace::{PaneId, SplitAxis, SplitNode};

// Header is h(px(30)) at gui/pane_header.rs:37; the pane has border_1 top and bottom.
const PANE_HEADER_PX: f32 = 30.0 + 2.0;
const PANE_PADDING_PX: f32 = 16.0;
use crate::resize::GAP_PX as SPLIT_GAP_PX;
use crate::resize::MIN_H_PX as MIN_PANE_HEIGHT_PX;
use crate::resize::MIN_W_PX as MIN_PANE_WIDTH_PX;
const PANE_BORDER_PX: f32 = 2.0;
/// `(width, height)` of a cell until the first paint: Consolas at `text_xs`.
pub const FALLBACK_CELL_PX: (f32, f32) = (6.6, 19.0);

/// Compute `(cols, rows)` for every leaf pane in `layout` given the available
/// canvas pixel dimensions. Respects pane minimum dimensions and clamps safely
/// against `NaN`, infinite, or negative bounds.
pub fn compute_pane_grid_sizes(
    layout: &SplitNode,
    canvas_width_px: f32,
    canvas_height_px: f32,
    cell_px: (f32, f32),
) -> BTreeMap<PaneId, (u16, u16)> {
    let w = sanitize_dim(canvas_width_px, MIN_PANE_WIDTH_PX);
    let h = sanitize_dim(canvas_height_px, MIN_PANE_HEIGHT_PX);
    let mut out = BTreeMap::new();
    walk(layout, w, h, cell_px, &mut out);
    out
}

fn sanitize_dim(value: f32, min: f32) -> f32 {
    if !value.is_finite() || value < min {
        min
    } else {
        value
    }
}

fn px_to_cells(width_px: f32, height_px: f32, (cell_w, cell_h): (f32, f32)) -> (u16, u16) {
    let inner_w = (width_px - PANE_BORDER_PX - PANE_PADDING_PX).max(150.0);
    let inner_h = (height_px - PANE_HEADER_PX - PANE_PADDING_PX).max(96.0);
    let cols = (inner_w / cell_w).floor().clamp(20.0, 400.0) as u16;
    let rows = (inner_h / cell_h).floor().clamp(6.0, 150.0) as u16;
    (cols, rows)
}

fn walk(
    node: &SplitNode,
    width_px: f32,
    height_px: f32,
    cell_px: (f32, f32),
    out: &mut BTreeMap<PaneId, (u16, u16)>,
) {
    match node {
        SplitNode::Leaf(pid) => {
            let eff_w = width_px.max(MIN_PANE_WIDTH_PX);
            let eff_h = height_px.max(MIN_PANE_HEIGHT_PX);
            out.insert(*pid, px_to_cells(eff_w, eff_h, cell_px));
        }
        SplitNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let r = if ratio.is_finite() {
                ratio.clamp(0.1, 0.9)
            } else {
                0.5
            };
            match axis {
                SplitAxis::Horizontal => {
                    let avail = (width_px - SPLIT_GAP_PX).max(0.0);
                    walk(first, avail * r, height_px, cell_px, out);
                    walk(second, avail * (1.0 - r), height_px, cell_px, out);
                }
                SplitAxis::Vertical => {
                    let avail = (height_px - SPLIT_GAP_PX).max(0.0);
                    walk(first, width_px, avail * r, cell_px, out);
                    walk(second, width_px, avail * (1.0 - r), cell_px, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hsplit(a: PaneId, b: PaneId) -> SplitNode {
        SplitNode::Split {
            axis: SplitAxis::Horizontal,
            ratio: 0.5,
            first: Box::new(SplitNode::Leaf(a)),
            second: Box::new(SplitNode::Leaf(b)),
        }
    }

    #[test]
    fn two_leaves_get_equal_cols() {
        let m = compute_pane_grid_sizes(
            &hsplit(1, 2),
            2.0 * 400.0 + SPLIT_GAP_PX,
            760.0,
            FALLBACK_CELL_PX,
        );
        assert_eq!(m[&1], m[&2]);
    }

    #[test]
    fn gap_is_subtracted_from_split() {
        let w = 1500.0;
        let m = compute_pane_grid_sizes(&hsplit(1, 2), w, 760.0, FALLBACK_CELL_PX);
        let single = compute_pane_grid_sizes(
            &SplitNode::Leaf(9),
            (w - SPLIT_GAP_PX) / 2.0,
            760.0,
            FALLBACK_CELL_PX,
        );
        assert_eq!(m[&1], single[&9]);
        assert_eq!(m[&2], single[&9]);
    }

    #[test]
    fn vertical_stack_shares_height() {
        let v = |a, b| SplitNode::Split {
            axis: SplitAxis::Vertical,
            ratio: 0.5,
            first: Box::new(a),
            second: Box::new(b),
        };
        let l = SplitNode::Leaf;
        let tree = v(v(l(1), l(2)), v(l(3), l(4)));
        let h = 4.0 * MIN_PANE_HEIGHT_PX + 3.0 * SPLIT_GAP_PX;
        let m = compute_pane_grid_sizes(&tree, 1000.0, h, FALLBACK_CELL_PX);
        assert!(m.values().all(|c| c.1 >= 6), "{m:?}");
        assert!(m.values().all(|c| c.0 == m[&1].0), "{m:?}");
    }

    #[test]
    fn grid_fits_the_pane_at_any_cell_size() {
        for cell in [FALLBACK_CELL_PX, (13.2, 38.0)] {
            let (cols, rows) =
                compute_pane_grid_sizes(&SplitNode::Leaf(1), 1000.0, 760.0, cell)[&1];
            assert!(f32::from(cols) * cell.0 <= 1000.0 - PANE_BORDER_PX - PANE_PADDING_PX);
            assert!(f32::from(rows) * cell.1 <= 760.0 - PANE_HEADER_PX - PANE_PADDING_PX);
        }
    }

    #[test]
    fn single_leaf_is_roomy() {
        let m = compute_pane_grid_sizes(&SplitNode::Leaf(1), 1000.0, 760.0, FALLBACK_CELL_PX);
        assert!(m[&1].0 >= 100 && m[&1].1 >= 35, "{:?}", m[&1]);
    }
}
