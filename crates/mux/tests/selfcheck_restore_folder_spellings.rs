//! Panes that saved one folder in different spellings all come back in that folder.

use arvine_mux::workspace::restore::{SavedLayout, SavedWorkspace};
use arvine_mux::workspace::{SplitAxis, SplitNode, WorkspaceManager};

#[test]
fn every_spelling_of_one_folder_restores_its_pane() {
    let dir = tempfile::tempdir().expect("tempdir");
    let folder = dir.path().to_path_buf();
    let mut spellings = vec![folder.clone(), folder.join("")];
    if cfg!(windows) {
        let mut text = folder.to_str().expect("utf-8").to_string();
        text[..1].make_ascii_lowercase();
        spellings.push(text.into());
    }
    let count = spellings.len();
    let layout = (2..=count as u64).fold(SplitNode::Leaf(1), |first, id| SplitNode::Split {
        axis: SplitAxis::Vertical,
        ratio: 0.5,
        first: Box::new(first),
        second: Box::new(SplitNode::Leaf(id)),
    });
    let saved = SavedLayout {
        active: 0,
        workspaces: vec![SavedWorkspace {
            name: "w".into(),
            worktree_branch: None,
            active_pane: 1,
            layout,
            panes: (1..).zip(spellings).collect(),
        }],
    };

    let mut mgr = WorkspaceManager::new();
    assert_eq!(mgr.restore_layout(&saved), 1);

    let panes = &mgr.workspaces()[0].panes;
    assert_eq!(panes.len(), count);
    let expected = folder.canonicalize().expect("canonicalize");
    for pane in panes.values() {
        assert_eq!(pane.cwd.canonicalize().expect("canonicalize"), expected);
    }
}
