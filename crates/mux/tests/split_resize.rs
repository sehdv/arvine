use arvine_mux::workspace::{SplitAxis, SplitNode, WorkspaceManager};

fn nested() -> (WorkspaceManager, u64, u64, u64) {
    let mut m = WorkspaceManager::new();
    let (ws, p1) = m.create_workspace("a", std::env::temp_dir());
    let p2 = m.split_pane(ws, p1, SplitAxis::Horizontal).unwrap();
    let p3 = m.split_pane(ws, p2, SplitAxis::Vertical).unwrap();
    (m, ws, p1, p3)
}

fn ratios(m: &WorkspaceManager, ws: u64) -> (f32, f32) {
    let SplitNode::Split { ratio, second, .. } = &m.workspace(ws).unwrap().layout else {
        panic!("root should be a split");
    };
    (*ratio, second.ratio().unwrap())
}

#[test]
fn empty_path_resizes_the_root_only() {
    let (mut m, ws, ..) = nested();
    m.resize_split(ws, &[], 0.3).unwrap();
    assert_eq!(ratios(&m, ws), (0.3, 0.5));
}

#[test]
fn path_resizes_a_nested_split_only() {
    let (mut m, ws, ..) = nested();
    m.resize_split(ws, &[true], 0.7).unwrap();
    assert_eq!(ratios(&m, ws), (0.5, 0.7));
}

#[test]
fn ratio_is_clamped_and_bad_input_is_rejected_without_a_bump() {
    let (mut m, ws, ..) = nested();
    m.resize_split(ws, &[true], 5.0).unwrap();
    assert_eq!(ratios(&m, ws).1, 0.9);
    let rev = m.revision();
    assert!(m.resize_split(ws, &[true], f32::NAN).is_err());
    assert!(
        m.resize_split(ws, &[false], 0.4).is_err(),
        "leaf has no ratio"
    );
    assert!(m.resize_split(ws, &[true, true, true], 0.4).is_err());
    assert!(m.resize_split(ws + 99, &[], 0.4).is_err());
    assert_eq!(m.revision(), rev);
}

#[test]
fn resize_bumps_the_revision() {
    let (mut m, ws, ..) = nested();
    let rev = m.revision();
    m.resize_split(ws, &[], 0.4).unwrap();
    assert_eq!(m.revision(), rev + 1);
}
