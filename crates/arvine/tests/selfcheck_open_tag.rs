//! The "open" tag of a worktree row marks the worktrees some pane sits in, without the disk.

use std::path::{Path, PathBuf};

use arvine_mux::git::parse_worktree_porcelain;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

const ROWS: [&str; 4] = ["/r", "/r/wt/nested", "/a", "/b"];

/// What the view does for one row; `the_view_marks_rows_this_way` pins it to the source.
fn marked(mgr: &WorkspaceManager, row: &str) -> bool {
    mgr.workspaces().iter().any(|ws| {
        ws.panes.keys().any(|pane| {
            mgr.pane_worktree(ws.id, *pane)
                .is_some_and(|w| w.path == Path::new(row))
        })
    })
}

#[test]
fn a_row_is_marked_when_a_pane_sits_in_its_worktree() {
    let list: String = ROWS.iter().map(|r| format!("worktree {r}\n\n")).collect();
    // Pane folders of each workspace, and which rows must be marked.
    let table: [(&[&[&str]], [bool; 4]); 8] = [
        (&[], [false; 4]),
        (&[&["/elsewhere", "/r-2", "/a-2"]], [false; 4]),
        (&[&["/a", "/b"]], [false, false, true, true]),
        (&[&["/r/src", "/a"]], [true, false, true, false]),
        (&[&["/r/wt/nested"]], [false, true, false, false]),
        (&[&["/r/wt/nested/src", "/b"]], [false, true, false, true]),
        (&[&["/a", "/a"]], [false, false, true, false]),
        (&[&["/r"], &["/b/src"]], [true, false, false, true]),
    ];
    for (spaces, want) in table {
        let panes = spaces.iter().map(|s| s.len()).max().unwrap_or(1);
        for focus in 0..panes {
            let mut mgr = WorkspaceManager::new();
            for cwds in spaces {
                let (ws, first) = mgr.create_workspace("w", PathBuf::from(cwds[0]));
                let mut ids = vec![first];
                for cwd in &cwds[1..] {
                    let id = mgr
                        .split_pane(ws, first, SplitAxis::Horizontal)
                        .expect("split");
                    let space = mgr.workspace_mut(ws).expect("workspace");
                    space.panes.get_mut(&id).expect("pane").cwd = PathBuf::from(cwd);
                    ids.push(id);
                }
                mgr.focus_pane(ws, ids[focus.min(ids.len() - 1)])
                    .expect("focus");
                let cwd = mgr.workspace_mut(ws).expect("workspace").cwd.clone();
                assert!(mgr.set_workspace_worktrees(ws, &cwd, parse_worktree_porcelain(&list)));
            }
            for (row, want) in ROWS.iter().zip(want) {
                assert_eq!(marked(&mgr, row), want, "{spaces:?} {focus} {row}");
            }
        }
    }
}

#[test]
fn the_view_marks_rows_this_way() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/worktrees_view.rs");
    let src: String = std::fs::read_to_string(path)
        .expect("read")
        .split_whitespace()
        .collect();
    let part = |from: &str, to: &str| {
        let (_, rest) = src.split_once(from).expect(from);
        rest.split_once(to).expect(to).0.to_string()
    };
    let rule = part("fnagents_in(", "fnagent_name(");
    let drawer = part("fnrender_worktrees_drawer(", "#[cfg(test)]");
    assert!(rule.contains("mgr.pane_worktree(*ws,p.id).is_some_and(|w|w.path==path)"));
    for code in [
        "worktrees.iter().map(|w|agents_in(&mgr,&w.path)).collect()",
        "letis_open=agents.get(idx).is_some_and(Option::is_some);",
    ] {
        assert!(drawer.contains(code), "{code}");
    }
    for disk in ["canonicalize", "canon(", "is_dir"] {
        assert!(!rule.contains(disk) && !drawer.contains(disk), "{disk}");
    }
}
