//! Dragging a pane by its header: where it lands, and every way the drag ends.

use std::collections::BTreeMap;
use std::path::PathBuf;

use arvine::gui::pane_drag::{apply, mark_rect, spot, Landed, Mark, PaneDrag, Scene, Spot};
use arvine_mux::arrange::Side::{Above, Below, Left, Right};
use arvine_mux::workspace::{PaneId, SplitAxis, SplitNode, WorkspaceId, WorkspaceManager};
use gpui::{point, px, size, Bounds, Pixels, Point};

type Rects = BTreeMap<PaneId, Bounds<Pixels>>;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

fn at(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

/// Panes a and b side by side on a canvas below a 30 px bar, a 3 px gap between them.
struct Fixture {
    mgr: WorkspaceManager,
    ws: WorkspaceId,
    a: PaneId,
    b: PaneId,
    panes: Rects,
    blocked: bool,
}

const CANVAS: [f32; 4] = [0.0, 30.0, 1003.0, 600.0];
/// A free spot on a's header, and the middle of b.
const FROM: [f32; 2] = [100.0, 40.0];
const ON_B: [f32; 2] = [753.0, 330.0];

fn fixture() -> Fixture {
    let mut mgr = WorkspaceManager::new();
    let (ws, a) = mgr.create_workspace("t", PathBuf::from("."));
    let b = mgr.split_pane(ws, a, SplitAxis::Horizontal).unwrap();
    let panes = Rects::from([
        (a, rect(0.0, 30.0, 500.0, 600.0)),
        (b, rect(503.0, 30.0, 500.0, 600.0)),
    ]);
    Fixture {
        mgr,
        ws,
        a,
        b,
        panes,
        blocked: false,
    }
}

impl Fixture {
    fn scene(&self) -> Scene<'_> {
        Scene {
            mgr: &self.mgr,
            panes: &self.panes,
            canvas: rect(CANVAS[0], CANVAS[1], CANVAS[2], CANVAS[3]),
            window: rect(0.0, 0.0, 1003.0, 660.0),
            blocked: self.blocked,
        }
    }

    fn pressed(&self) -> PaneDrag {
        let mut drag = PaneDrag::default();
        drag.press(&self.scene(), self.ws, self.a, at(FROM[0], FROM[1]));
        drag
    }

    /// a is held and the pointer rests in the middle of b.
    fn over_b(&self) -> PaneDrag {
        let mut drag = self.pressed();
        drag.moved(&self.scene(), at(ON_B[0], ON_B[1]), true);
        drag
    }

    fn release(&self, drag: &mut PaneDrag, x: f32, y: f32) -> Option<Landed> {
        drag.release(&self.scene(), at(x, y))
    }
}

#[test]
fn a_drag_starts_only_past_the_click_distance() {
    let f = fixture();
    let cases = [
        (0.0, 0.0, false),
        (4.0, 0.0, false),
        (-4.0, 4.0, false),
        (0.0, -4.0, false),
        (4.1, 0.0, true),
        (-4.1, 0.0, true),
        (0.0, 4.1, true),
        (0.0, -4.1, true),
        (30.0, 30.0, true),
    ];
    for (dx, dy, moving) in cases {
        let mut drag = f.pressed();
        drag.moved(&f.scene(), at(FROM[0] + dx, FROM[1] + dy), true);
        assert_eq!(drag.is_moving(), moving, "{dx} {dy}");
        assert!(drag.is_pressed(), "{dx} {dy}");
    }
    // Once started, coming back does not make it a click again.
    let mut drag = f.over_b();
    drag.moved(&f.scene(), at(FROM[0], FROM[1]), true);
    assert!(drag.is_moving());
    // A press and release without a move is today's click.
    let mut drag = f.pressed();
    assert_eq!(f.release(&mut drag, ON_B[0], ON_B[1]), None);
    assert!(!drag.is_pressed());
}

#[test]
fn every_point_of_a_pane_gives_the_nearest_edge_or_the_middle() {
    let shapes = [
        (900.0, 100.0),
        (100.0, 900.0),
        (400.0, 400.0),
        (8.0, 8.0),
        (3.0, 1.0),
    ];
    for (w, h) in shapes {
        let pane = rect(10.0, 20.0, w, h);
        for i in 0..40 {
            for j in 0..40 {
                let (fx, fy) = (i as f32 / 40.0, j as f32 / 40.0);
                let got = spot(pane, at(10.0 + fx * w, 20.0 + fy * h)).expect("inside");
                let near = [fx, 1.0 - fx, fy, 1.0 - fy]
                    .into_iter()
                    .fold(1.0_f32, f32::min);
                let by_spot = match got {
                    Spot::Swap => {
                        assert!(near > 0.249, "{w}x{h} {fx} {fy}");
                        continue;
                    }
                    Spot::Beside(Left) => fx,
                    Spot::Beside(Right) => 1.0 - fx,
                    Spot::Beside(Above) => fy,
                    Spot::Beside(Below) => 1.0 - fy,
                };
                assert!(near < 0.251, "{w}x{h} {fx} {fy}");
                assert!((by_spot - near).abs() < 1e-3, "{w}x{h} {fx} {fy} {got:?}");
            }
        }
    }
    // On a 400 by 400 pane: exact points, the tie order and the half-open sides.
    let pane = rect(0.0, 0.0, 400.0, 400.0);
    let cases = [
        ((0.0, 0.0), Some(Spot::Beside(Left))),
        ((399.0, 0.0), Some(Spot::Beside(Above))),
        ((360.0, 40.0), Some(Spot::Beside(Right))),
        ((40.0, 360.0), Some(Spot::Beside(Left))),
        ((200.0, 399.0), Some(Spot::Beside(Below))),
        ((100.0, 200.0), Some(Spot::Swap)),
        ((99.0, 200.0), Some(Spot::Beside(Left))),
        ((200.0, 200.0), Some(Spot::Swap)),
        ((400.0, 200.0), None),
        ((200.0, 400.0), None),
        ((-0.5, 200.0), None),
    ];
    for ((x, y), want) in cases {
        assert_eq!(spot(pane, at(x, y)), want, "{x} {y}");
    }
    for empty in [rect(0.0, 0.0, 0.0, 400.0), rect(0.0, 0.0, 400.0, 0.0)] {
        assert_eq!(spot(empty, at(0.0, 0.0)), None);
    }
}

#[test]
fn the_marker_is_the_half_or_the_whole_of_the_pane() {
    let pane = rect(10.0, 20.0, 400.0, 200.0);
    let cases = [
        (Spot::Swap, pane),
        (Spot::Beside(Left), rect(10.0, 20.0, 200.0, 200.0)),
        (Spot::Beside(Right), rect(210.0, 20.0, 200.0, 200.0)),
        (Spot::Beside(Above), rect(10.0, 20.0, 400.0, 100.0)),
        (Spot::Beside(Below), rect(10.0, 120.0, 400.0, 100.0)),
    ];
    for (spot, want) in cases {
        assert_eq!(mark_rect(pane, spot), want, "{spot:?}");
    }
}

#[test]
fn no_mark_off_the_panes_off_the_canvas_or_where_nothing_would_move() {
    let f = fixture();
    let b = f.b;
    let cases = [
        ("middle of b", ON_B, Some(Spot::Swap)),
        (
            "right edge of b",
            [1000.0, 330.0],
            Some(Spot::Beside(Right)),
        ),
        ("top of b", [753.0, 31.0], Some(Spot::Beside(Above))),
        // a is already left of b.
        ("left edge of b", [505.0, 330.0], None),
        ("the gap", [501.0, 330.0], None),
        ("its own pane", [250.0, 330.0], None),
        ("above the canvas", [753.0, 10.0], None),
        ("below the canvas", [753.0, 640.0], None),
    ];
    for (name, [x, y], want) in cases {
        let mut drag = f.pressed();
        drag.moved(&f.scene(), at(x, y), true);
        let want = want.map(|spot| Mark { pane: b, spot });
        assert_eq!(drag.mark(), want, "{name}");
        assert!(drag.is_moving(), "{name}");
        assert_eq!(f.release(&mut drag, x, y).map(|l| l.mark), want, "{name}");
    }
}

#[test]
fn a_full_stack_refuses_above_and_below() {
    let mut f = fixture();
    let c = f.mgr.split_pane(f.ws, f.b, SplitAxis::Vertical).unwrap();
    f.mgr.split_pane(f.ws, c, SplitAxis::Vertical).unwrap();
    f.panes.insert(f.b, rect(503.0, 30.0, 500.0, 200.0));
    for (y, want) in [(31.0, None), (229.0, None), (130.0, Some(Spot::Swap))] {
        let mut drag = f.pressed();
        drag.moved(&f.scene(), at(753.0, y), true);
        assert_eq!(drag.mark().map(|m| m.spot), want, "{y}");
    }
}

#[test]
fn a_release_on_a_mark_moves_the_pane_and_focuses_it() {
    let cases = [ON_B, [1000.0, 330.0], [753.0, 31.0], [753.0, 629.0]];
    for [x, y] in cases {
        let mut f = fixture();
        let before = f.mgr.workspace(f.ws).unwrap().layout.clone();
        f.mgr.focus_pane(f.ws, f.b).unwrap();
        let mut drag = f.over_b();
        drag.moved(&f.scene(), at(x, y), true);
        assert_eq!(f.mgr.workspace(f.ws).unwrap().layout, before);
        let landed = f.release(&mut drag, x, y).expect("a mark");
        assert_eq!((landed.ws, landed.pane), (f.ws, f.a));
        assert!(apply(&mut f.mgr, landed), "{x} {y}");
        let ws = f.mgr.workspace(f.ws).unwrap();
        assert_ne!(ws.layout, before, "{x} {y}");
        assert_eq!(ws.active_pane, f.a, "{x} {y}");
        assert!(!drag.is_pressed());
    }
}

type End = fn(&mut Fixture, &mut PaneDrag);

fn move_to(f: &Fixture, drag: &mut PaneDrag, x: f32, y: f32, held: bool) {
    drag.moved(&f.scene(), at(x, y), held);
}

#[test]
fn every_way_to_end_the_drag_ends_it_for_good() {
    let ends: [(&str, End); 10] = [
        ("Esc", |_, d| assert!(d.escape())),
        ("focus lost or mouse left", |_, d| d.cancel()),
        ("outside the window", |f, d| {
            move_to(f, d, 1100.0, 330.0, true)
        }),
        ("left of the window", |f, d| {
            move_to(f, d, -1.0, 330.0, true)
        }),
        ("button no longer held", |f, d| {
            move_to(f, d, ON_B[0], ON_B[1], false)
        }),
        ("dragged pane closed", |f, d| {
            f.mgr.split_pane(f.ws, f.b, SplitAxis::Vertical).unwrap();
            f.mgr.close_pane(f.ws, f.a).unwrap();
            d.refresh(&f.scene());
        }),
        ("target closed", |f, d| {
            f.mgr.split_pane(f.ws, f.a, SplitAxis::Vertical).unwrap();
            f.mgr.close_pane(f.ws, f.b).unwrap();
            d.refresh(&f.scene());
        }),
        ("one pane left", |f, d| {
            f.mgr.close_pane(f.ws, f.b).unwrap();
            d.refresh(&f.scene());
        }),
        ("other tab", |f, d| {
            f.mgr.create_workspace("u", PathBuf::from("."));
            d.refresh(&f.scene());
        }),
        ("zoom, zen, Peek or a menu", |f, d| {
            f.blocked = true;
            d.refresh(&f.scene());
        }),
    ];
    for (name, end) in ends {
        let mut f = fixture();
        let mut drag = f.over_b();
        assert!(drag.mark().is_some(), "{name}");
        end(&mut f, &mut drag);
        assert!(!drag.is_pressed(), "{name}");
        assert_eq!(drag.mark(), None, "{name}");
        // Undoing the cause does not bring the drag back.
        f.blocked = false;
        move_to(&f, &mut drag, ON_B[0], ON_B[1], true);
        assert_eq!(f.release(&mut drag, ON_B[0], ON_B[1]), None, "{name}");
    }
}

#[test]
fn a_release_in_the_frame_the_target_went_changes_nothing() {
    // The pane rectangles are still those of the last frame.
    let mut f = fixture();
    let c = f.mgr.split_pane(f.ws, f.b, SplitAxis::Vertical).unwrap();
    f.panes.insert(f.b, rect(503.0, 30.0, 500.0, 300.0));
    f.panes.insert(c, rect(503.0, 333.0, 500.0, 297.0));
    let mut drag = f.pressed();
    drag.moved(&f.scene(), at(753.0, 180.0), true);
    assert_eq!(drag.mark().map(|m| m.pane), Some(f.b));
    f.mgr.close_pane(f.ws, f.b).unwrap();
    // Even when released over another pane.
    assert_eq!(f.release(&mut drag, 753.0, 480.0), None);
}

#[test]
fn a_release_off_the_mark_changes_nothing() {
    let f = fixture();
    for (x, y) in [
        (501.0, 330.0),
        (250.0, 330.0),
        (753.0, 10.0),
        (2000.0, 330.0),
    ] {
        let mut drag = f.over_b();
        assert_eq!(f.release(&mut drag, x, y), None, "{x} {y}");
        assert!(!drag.is_pressed());
    }
}

#[test]
fn there_is_no_drag_with_one_pane_or_when_blocked() {
    let mut one = fixture();
    one.mgr.close_pane(one.ws, one.b).unwrap();
    let mut blocked = fixture();
    blocked.blocked = true;
    let mut hidden = fixture();
    hidden.mgr.create_workspace("u", PathBuf::from("."));
    for f in [one, blocked, hidden] {
        let drag = f.pressed();
        assert!(!drag.is_pressed());
    }
}

#[test]
fn esc_is_taken_only_from_a_running_drag() {
    let f = fixture();
    assert!(!PaneDrag::default().escape());
    let mut drag = f.pressed();
    assert!(!drag.escape(), "a held click keeps Esc for the pane");
    assert!(drag.is_pressed());
    let mut drag = f.over_b();
    assert!(drag.escape());
    assert!(!drag.escape());
}

/// A tab of `splits` random splits; the same seed gives the same tab.
fn grown(seed: u64, splits: usize) -> (WorkspaceManager, WorkspaceId, Vec<PaneId>) {
    let mut n = seed;
    let mut mgr = WorkspaceManager::new();
    let (ws, first) = mgr.create_workspace("t", PathBuf::from("."));
    let mut ids = vec![first];
    for _ in 0..splits * 3 {
        n = n
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let from = ids[(n >> 33) as usize % ids.len()];
        let axis = if (n >> 17) & 1 == 0 {
            SplitAxis::Horizontal
        } else {
            SplitAxis::Vertical
        };
        if ids.len() <= splits {
            if let Ok(id) = mgr.split_pane(ws, from, axis) {
                ids.push(id);
            }
        }
    }
    (mgr, ws, ids)
}

/// Whole-pixel boxes for the layout, a 3 px gap between the sides of a split.
fn lay(node: &SplitNode, [x, y, w, h]: [i64; 4], out: &mut Vec<(PaneId, [i64; 4])>) {
    match node {
        SplitNode::Leaf(id) => out.push((*id, [x, y, w, h])),
        SplitNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            if *axis == SplitAxis::Horizontal {
                let half = (w - 3) / 2;
                lay(first, [x, y, half, h], out);
                lay(second, [x + half + 3, y, w - half - 3, h], out);
            } else {
                let half = (h - 3) / 2;
                lay(first, [x, y, w, half], out);
                lay(second, [x, y + half + 3, w, h - half - 3], out);
            }
        }
    }
}

/// The rule in whole numbers: the nearest edge when it is under a quarter away, first one on
/// a tie, else a swap.
fn ruled(x: i64, y: i64, w: i64, h: i64) -> Spot {
    // Distances over one common denominator, w * h.
    let edges = [
        (Left, x * h),
        (Right, (w - x) * h),
        (Above, y * w),
        (Below, (h - y) * w),
    ];
    let mut best = edges[0];
    for e in edges {
        if e.1 < best.1 {
            best = e;
        }
    }
    if best.1 * 4 < w * h {
        Spot::Beside(best.0)
    } else {
        Spot::Swap
    }
}

#[test]
fn any_tab_marks_and_moves_as_the_rule_and_the_engine_say() {
    let (mut cases, mut marked, mut refused) = (0, 0, 0);
    for seed in 0..60_u64 {
        let splits = 1 + (seed as usize % 6);
        let (mgr, ws, ids) = grown(seed, splits);
        let mut boxes = Vec::new();
        let all = [0, 30, 1600, 960];
        lay(&mgr.workspace(ws).unwrap().layout, all, &mut boxes);
        let panes: Rects = boxes
            .iter()
            .map(|&(id, [x, y, w, h])| (id, rect(x as f32, y as f32, w as f32, h as f32)))
            .collect();
        let scene = |mgr| Scene {
            mgr,
            panes: &panes,
            canvas: rect(0.0, 30.0, 1600.0, 960.0),
            window: rect(0.0, 0.0, 1600.0, 1000.0),
            blocked: false,
        };
        for &dragged in &ids {
            for &(target, [x, y, w, h]) in &boxes {
                // Corners, quarter lines, the middle and the sides.
                for dx in [0, w / 8, w / 4, w / 2, 3 * w / 4, w - 1] {
                    for dy in [0, h / 8, h / 4, h / 2, 3 * h / 4, h - 1] {
                        let name = format!("seed {seed} {dragged}->{target} {dx},{dy} {w}x{h}");
                        let to = at((x + dx) as f32, (y + dy) as f32);
                        let mut drag = PaneDrag::default();
                        drag.press(&scene(&mgr), ws, dragged, at(-100.0, -100.0));
                        drag.moved(&scene(&mgr), to, true);
                        let spot = ruled(dx, dy, w, h);
                        let want = match spot {
                            _ if dragged == target => false,
                            Spot::Swap => true,
                            Spot::Beside(s) => mgr.can_place(ws, dragged, target, s) == Ok(true),
                        };
                        let want = want.then_some(Mark { pane: target, spot });
                        assert_eq!(drag.mark(), want, "{name}");
                        let landed = drag.release(&scene(&mgr), to);
                        assert_eq!(landed.map(|l| l.mark), want, "{name}");
                        cases += 1;
                        refused += usize::from(want.is_none() && dragged != target);
                        let Some(landed) = landed else {
                            continue;
                        };
                        marked += 1;
                        let (mut after, _, _) = grown(seed, splits);
                        let before = after.workspace(ws).unwrap().layout.clone();
                        assert!(apply(&mut after, landed), "{name}");
                        let tab = after.workspace(ws).unwrap();
                        assert_ne!(tab.layout, before, "{name}");
                        assert_eq!(tab.active_pane, dragged, "{name}");
                        let mut now = Vec::new();
                        lay(&tab.layout, all, &mut now);
                        let mut now: Vec<PaneId> = now.into_iter().map(|p| p.0).collect();
                        now.sort_unstable();
                        let mut was = ids.clone();
                        was.sort_unstable();
                        assert_eq!(now, was, "{name}");
                        if spot == Spot::Swap {
                            assert!(apply(&mut after, landed), "{name}");
                            assert_eq!(after.workspace(ws).unwrap().layout, before, "{name}");
                        }
                    }
                }
            }
        }
    }
    assert!(cases > 20_000, "{cases}");
    assert!(marked > 5_000 && refused > 1_000, "{marked} {refused}");
}

#[test]
fn the_marker_follows_what_moves_under_a_still_pointer() {
    // The row of panes scrolls: what was painted at the pointer is now another pane.
    let mut f = fixture();
    let c = f.mgr.split_pane(f.ws, f.b, SplitAxis::Horizontal).unwrap();
    f.panes.insert(c, rect(1006.0, 30.0, 500.0, 600.0));
    let mut drag = f.over_b();
    for (id, x) in [(f.a, -503.0), (f.b, 0.0), (c, 503.0)] {
        f.panes.insert(id, rect(x, 30.0, 500.0, 600.0));
    }
    drag.refresh(&f.scene());
    let shown = drag.mark();
    assert_eq!(shown.map(|m| m.pane), Some(c));
    let landed = f.release(&mut drag, ON_B[0], ON_B[1]);
    assert_eq!(landed.map(|l| l.mark), shown);

    // The place under the pointer becomes refused.
    let mut f = fixture();
    let mut drag = f.pressed();
    drag.moved(&f.scene(), at(753.0, 31.0), true);
    assert!(drag.mark().is_some());
    let c = f.mgr.split_pane(f.ws, f.b, SplitAxis::Vertical).unwrap();
    f.mgr.split_pane(f.ws, c, SplitAxis::Vertical).unwrap();
    drag.refresh(&f.scene());
    assert_eq!(drag.mark(), None);
    assert!(drag.is_moving(), "the drag itself goes on");

    // A press that has not moved gets no marker from a refresh.
    let f = fixture();
    let mut drag = f.pressed();
    drag.refresh(&f.scene());
    assert!(drag.is_pressed() && !drag.is_moving());
    assert_eq!(drag.mark(), None);
}
