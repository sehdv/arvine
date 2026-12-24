//! Pure maths for dragging a split divider: pointer position to split ratio.
use arvine_mux::workspace::{SplitAxis, SplitNode};

pub const GAP_PX: f32 = 3.0;
pub const MIN_W_PX: f32 = 380.0;
// Height floor: the canvas never scrolls vertically, so panes shrink to this, then clip.
pub const MIN_H_PX: f32 = 100.0;

/// Smallest extent of `node` along `axis`: a leaf needs the pane minimum; a split on the same
/// axis needs both children plus the gap; a split on the other axis needs its larger child.
pub fn min_extent(node: &SplitNode, axis: SplitAxis) -> f32 {
    match node {
        SplitNode::Leaf(_) => match axis {
            SplitAxis::Horizontal => MIN_W_PX,
            SplitAxis::Vertical => MIN_H_PX,
        },
        SplitNode::Split {
            axis: a,
            first,
            second,
            ..
        } => {
            let (f, s) = (min_extent(first, axis), min_extent(second, axis));
            if *a == axis {
                f + s + GAP_PX
            } else {
                f.max(s)
            }
        }
    }
}

/// Ratio for a pointer at `pointer` (window px along the split axis) inside a split that starts
/// at `start` and is `len` long. Keeps both sides at least their minimum; when there is no room
/// for both minimums the split stays centred. Always within the 0.1..0.9 the mux accepts.
pub fn ratio_from_pointer(
    pointer: f32,
    start: f32,
    len: f32,
    min_first: f32,
    min_second: f32,
) -> f32 {
    let avail = len - GAP_PX;
    if !(pointer.is_finite() && start.is_finite() && avail.is_finite()) || avail <= 0.0 {
        return 0.5;
    }
    let lo = (min_first / avail).max(0.1);
    let hi = (1.0 - min_second / avail).min(0.9);
    if lo > hi {
        return 0.5;
    }
    ((pointer - start - GAP_PX / 2.0) / avail).clamp(lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arvine_mux::workspace::SplitNode::{Leaf, Split};

    fn split(axis: SplitAxis, a: SplitNode, b: SplitNode) -> SplitNode {
        Split {
            axis,
            ratio: 0.5,
            first: Box::new(a),
            second: Box::new(b),
        }
    }

    #[test]
    fn centre_pointer_gives_half() {
        let r = ratio_from_pointer(500.0 + GAP_PX / 2.0, 0.0, 1000.0 + GAP_PX, 380.0, 380.0);
        assert!((r - 0.5).abs() < 1e-4, "{r}");
    }

    #[test]
    fn offset_start_is_respected() {
        let r = ratio_from_pointer(
            500.0 + 500.0 + GAP_PX / 2.0,
            500.0,
            1000.0 + GAP_PX,
            380.0,
            380.0,
        );
        assert!((r - 0.5).abs() < 1e-4, "{r}");
    }

    #[test]
    fn clamps_to_both_minimums() {
        let len = 1000.0 + GAP_PX;
        let lo = ratio_from_pointer(-50.0, 0.0, len, 380.0, 380.0);
        let hi = ratio_from_pointer(5000.0, 0.0, len, 380.0, 380.0);
        assert!((lo - 380.0 / 1000.0).abs() < 1e-4, "{lo}");
        assert!((hi - 620.0 / 1000.0).abs() < 1e-4, "{hi}");
    }

    #[test]
    fn height_floor_is_small() {
        assert!((64.0..=120.0).contains(&MIN_H_PX));
    }

    #[test]
    fn vertical_minimums_are_shorter() {
        let lo = ratio_from_pointer(0.0, 0.0, 900.0 + GAP_PX, 220.0, 220.0);
        assert!((lo - 220.0 / 900.0).abs() < 1e-4, "{lo}");
    }

    #[test]
    fn no_room_or_bad_numbers_centre_the_split() {
        assert_eq!(ratio_from_pointer(100.0, 0.0, 700.0, 380.0, 380.0), 0.5);
        assert_eq!(ratio_from_pointer(f32::NAN, 0.0, 1000.0, 380.0, 380.0), 0.5);
        assert_eq!(ratio_from_pointer(10.0, 0.0, GAP_PX, 380.0, 380.0), 0.5);
    }

    #[test]
    fn gap_is_thin() {
        assert!((1.0..=4.0).contains(&GAP_PX));
    }

    #[test]
    fn huge_room_still_stays_inside_mux_bounds() {
        let r = ratio_from_pointer(0.0, 0.0, 20000.0, 10.0, 10.0);
        assert_eq!(r, 0.1);
        let r = ratio_from_pointer(20000.0, 0.0, 20000.0, 10.0, 10.0);
        assert_eq!(r, 0.9);
    }

    #[test]
    fn nested_same_axis_adds_up_and_cross_axis_takes_the_max() {
        let h = SplitAxis::Horizontal;
        let v = SplitAxis::Vertical;
        let same = split(h, Leaf(1), Leaf(2));
        assert_eq!(min_extent(&same, h), 380.0 * 2.0 + GAP_PX);
        let cross = split(v, Leaf(1), Leaf(2));
        assert_eq!(min_extent(&cross, h), 380.0);
        assert_eq!(min_extent(&cross, v), MIN_H_PX * 2.0 + GAP_PX);
        let deep = split(h, same, Leaf(3));
        assert_eq!(min_extent(&deep, h), 380.0 * 3.0 + GAP_PX * 2.0);
    }
}
