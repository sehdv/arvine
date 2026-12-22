use arvine_mux::workspace::{
    SplitAxis::{Horizontal, Vertical},
    SplitNode, WorkspaceManager,
};

/// Three panes stacked top to bottom: (manager, ws, p1, p2, p3).
fn stack3() -> (WorkspaceManager, u64, u64, u64, u64) {
    let mut m = WorkspaceManager::new();
    let (ws, p1) = m.create_workspace("a", std::env::temp_dir());
    let p2 = m.split_pane(ws, p1, Vertical).unwrap();
    let p3 = m.split_pane(ws, p2, Vertical).unwrap();
    (m, ws, p1, p2, p3)
}

#[test]
fn fourth_in_a_stack_is_refused() {
    let (mut m, ws, _, _, p3) = stack3();
    let err = m.split_pane(ws, p3, Vertical).unwrap_err();
    assert!(err.contains("vertically"), "{err}");
}

#[test]
fn splitting_the_top_of_a_full_stack_is_refused() {
    let (mut m, ws, p1, ..) = stack3();
    assert!(m.split_pane(ws, p1, Vertical).is_err());
}

#[test]
fn refusal_changes_nothing() {
    let (mut m, ws, _, _, p3) = stack3();
    let before = m.workspace(ws).unwrap().layout.clone();
    assert!(m.split_pane(ws, p3, Vertical).is_err());
    let w = m.workspace(ws).unwrap();
    assert_eq!(w.panes.len(), 3);
    assert_eq!(w.layout, before);
}

#[test]
fn side_by_side_is_not_capped() {
    let mut m = WorkspaceManager::new();
    let (ws, mut p) = m.create_workspace("a", std::env::temp_dir());
    for _ in 0..12 {
        p = m.split_pane(ws, p, Horizontal).unwrap();
    }
    assert_eq!(m.workspace(ws).unwrap().panes.len(), 13);
}

#[test]
fn columns_are_independent() {
    let mut m = WorkspaceManager::new();
    let (ws, p1) = m.create_workspace("a", std::env::temp_dir());
    let p2 = m.split_pane(ws, p1, Horizontal).unwrap();
    let p2b = m.split_pane(ws, p2, Vertical).unwrap();
    m.split_pane(ws, p2b, Vertical).unwrap();
    let p1b = m.split_pane(ws, p1, Vertical).unwrap();
    m.split_pane(ws, p1b, Vertical).unwrap();
    assert!(m.split_pane(ws, p1, Vertical).is_err());
}

#[test]
fn closing_a_pane_frees_a_slot() {
    let (mut m, ws, _, p2, p3) = stack3();
    m.close_pane(ws, p2).unwrap();
    assert!(m.split_pane(ws, p3, Vertical).is_ok());
}

#[test]
fn two_columns_hold_six() {
    let mut m = WorkspaceManager::new();
    let (ws, p1) = m.create_workspace("a", std::env::temp_dir());
    let p2 = m.split_pane(ws, p1, Horizontal).unwrap();
    for top in [p1, p2] {
        let b = m.split_pane(ws, top, Vertical).unwrap();
        m.split_pane(ws, b, Vertical).unwrap();
    }
    let ids: Vec<u64> = m.workspace(ws).unwrap().panes.keys().copied().collect();
    assert_eq!(ids.len(), 6);
    for id in ids {
        assert!(m.split_pane(ws, id, Vertical).is_err(), "pane {id}");
    }
}

#[test]
fn side_split_adds_a_full_height_column() {
    let (mut m, ws, _, p2, _) = stack3();
    let p4 = m.split_pane(ws, p2, Horizontal).unwrap();
    m.split_pane(ws, p4, Vertical).unwrap();
    let p6 = m.split_pane(ws, p4, Vertical).unwrap();
    assert!(m.split_pane(ws, p6, Vertical).is_err());
    assert!(m.split_pane(ws, p2, Vertical).is_err());
}

fn leaves(n: &SplitNode, out: &mut Vec<u64>) {
    match n {
        SplitNode::Leaf(id) => out.push(*id),
        SplitNode::Split { first, second, .. } => {
            leaves(first, out);
            leaves(second, out);
        }
    }
}

#[test]
fn side_split_wraps_the_whole_column() {
    let (mut m, ws, p1, p2, p3) = stack3();
    let p4 = m.split_pane(ws, p2, Horizontal).unwrap();
    let SplitNode::Split {
        axis,
        first,
        second,
        ..
    } = &m.workspace(ws).unwrap().layout
    else {
        panic!("root is a leaf");
    };
    assert_eq!(*axis, Horizontal);
    let mut ids = Vec::new();
    leaves(first, &mut ids);
    assert_eq!(ids, vec![p1, p2, p3]);
    assert_eq!(**second, SplitNode::Leaf(p4));
}
