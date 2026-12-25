use std::path::PathBuf;

use arvine_mux::workspace::{PaneId, PaneState, SplitAxis, WorkspaceId, WorkspaceManager};

fn one_pane() -> (WorkspaceManager, WorkspaceId, PaneId) {
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    (m, ws, p)
}

fn pane(m: &WorkspaceManager, ws: WorkspaceId, p: PaneId) -> &PaneState {
    &m.workspace(ws).unwrap().panes[&p]
}

fn set_title(m: &mut WorkspaceManager, ws: WorkspaceId, p: PaneId, title: &str) {
    let panes = &mut m.workspace_mut(ws).unwrap().panes;
    panes.get_mut(&p).unwrap().title = title.to_string();
}

#[test]
fn a_name_outlasts_the_titles_the_program_sets() {
    let (mut m, ws, p) = one_pane();
    assert_eq!(pane(&m, ws, p).name, None);
    assert_eq!(pane(&m, ws, p).label(), "w");
    m.rename_pane(p, "mine").unwrap();
    for title in ["claude", "", "other"] {
        set_title(&mut m, ws, p, title);
        assert_eq!(pane(&m, ws, p).label(), "mine");
        assert_eq!(pane(&m, ws, p).title, title);
    }
    m.rename_pane(p, "").unwrap();
    assert_eq!(pane(&m, ws, p).label(), "other");
}

#[test]
fn names_are_cleaned_and_empty_ones_remove_the_name() {
    let long = "x".repeat(60);
    let wide = "\u{e9}\u{1f600}".repeat(30);
    let cut_at_space = format!("{} tail", "y".repeat(47));
    let cases: [(&str, Option<String>); 10] = [
        ("build", Some("build".into())),
        ("  spaced out  ", Some("spaced out".into())),
        ("a\u{1b}b\nc\u{7}\u{9b}", Some("abc".into())),
        (&long, Some("x".repeat(48))),
        (&wide, Some("\u{e9}\u{1f600}".repeat(24))),
        (&cut_at_space, Some("y".repeat(47))),
        ("", None),
        ("   ", None),
        ("\n\t\u{1b}", None),
        (" \u{0} ", None),
    ];
    for (raw, want) in cases {
        let (mut m, ws, p) = one_pane();
        m.rename_pane(p, "before").unwrap();
        m.rename_pane(p, raw).unwrap();
        assert_eq!(pane(&m, ws, p).name, want, "{raw:?}");
        let label = want.as_deref().unwrap_or("w");
        assert_eq!(pane(&m, ws, p).label(), label, "{raw:?}");
    }
}

#[test]
fn the_revision_moves_only_on_a_real_change() {
    let (mut m, _, p) = one_pane();
    // (pane, name, is ok, bumps)
    let steps = [
        (p, "", true, 0),
        (p, "a", true, 1),
        (p, "a", true, 0),
        (p, "  a\n", true, 0),
        (p + 99, "b", false, 0),
        (p + 99, "", false, 0),
        (p, "b", true, 1),
        (p, " ", true, 1),
        (p, "", true, 0),
    ];
    for (id, name, ok, bumps) in steps {
        let before = m.revision();
        assert_eq!(m.rename_pane(id, name).is_ok(), ok, "{id} {name:?}");
        assert_eq!(m.revision(), before + bumps, "{id} {name:?}");
    }
}

#[test]
fn only_the_named_pane_changes_and_a_split_starts_unnamed() {
    let (mut m, a, p) = one_pane();
    let q = m.split_pane(a, p, SplitAxis::Horizontal).unwrap();
    let (b, r) = m.create_workspace("b", PathBuf::from("."));
    // `a` is not the active workspace here.
    m.rename_pane(q, "q").unwrap();
    assert_eq!(pane(&m, a, q).label(), "q");
    assert_eq!(pane(&m, a, p).name, None);
    assert_eq!(pane(&m, b, r).name, None);
    assert_eq!(m.workspace(a).unwrap().name, "w");
    let child = m.split_pane(a, q, SplitAxis::Horizontal).unwrap();
    assert_eq!(pane(&m, a, child).name, None);
}

#[test]
fn a_saved_pane_keeps_its_name_and_an_old_one_has_none() {
    let (mut m, ws, p) = one_pane();
    m.rename_pane(p, "kept").unwrap();
    let mut v = serde_json::to_value(pane(&m, ws, p)).unwrap();
    let back: PaneState = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(back.label(), "kept");
    v.as_object_mut().unwrap().remove("name");
    let old: PaneState = serde_json::from_value(v).unwrap();
    assert_eq!((old.name.as_deref(), old.label()), (None, "w"));
}
