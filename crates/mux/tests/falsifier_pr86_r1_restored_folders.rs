#![allow(warnings, clippy::all)]
//! What a restart does with the folders that shells report, and with every layout that the
//! public operations can build.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use arvine_mux::osc::parse_file_uri;
use arvine_mux::workspace::restore::SavedLayout;
use arvine_mux::workspace::{
    MoveTarget, PaneId, SplitAxis, SplitNode, WorkspaceId, WorkspaceManager,
};

/// Saved as text and restored into a new manager, as over a restart.
fn restarted(before: &WorkspaceManager) -> WorkspaceManager {
    let text = serde_json::to_string(&before.saved_layout()).expect("serialize");
    let saved: SavedLayout = serde_json::from_str(&text).expect("parse");
    let mut after = WorkspaceManager::new();
    after.restore_layout(&saved);
    after
}

/// The tree with every pane replaced by its place from left to right.
fn drawn(node: &SplitNode, order: &mut Vec<PaneId>) -> String {
    match node {
        SplitNode::Leaf(id) => {
            order.push(*id);
            format!("{}", order.len())
        }
        SplitNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let first = drawn(first, order);
            let second = drawn(second, order);
            format!("({axis:?} {ratio} {first} {second})")
        }
    }
}

/// Name, tree, place of the focused pane, and the folders from left to right.
type Seen = (String, String, usize, Vec<PathBuf>);

fn seen(m: &WorkspaceManager) -> (Vec<Seen>, Option<usize>) {
    let all = m.workspaces();
    let list = all
        .iter()
        .map(|ws| {
            let mut order = Vec::new();
            let tree = drawn(&ws.layout, &mut order);
            assert_eq!(order.len(), ws.panes.len(), "{}", ws.name);
            let focus = order.iter().position(|id| *id == ws.active_pane);
            let folders = order.iter().map(|id| ws.panes[id].cwd.clone()).collect();
            (ws.name.clone(), tree, focus.expect("focus"), folders)
        })
        .collect();
    let shown = all
        .iter()
        .position(|ws| Some(ws.id) == m.active_workspace_id());
    (list, shown)
}

/// The folders a restored pane may open in after its shell reported `path`.
fn allowed(path: &Path, start: &Path) -> Vec<PathBuf> {
    if !path.is_dir() {
        return vec![start.to_path_buf()];
    }
    if path.is_absolute() {
        return vec![path.to_path_buf()];
    }
    // `/` or `C:` without the rest: the folder it means now, or the one the pane began in.
    vec![
        std::path::absolute(path).expect("absolute"),
        start.to_path_buf(),
    ]
}

#[test]
fn a_shell_that_reports_the_root_keeps_its_workspace() {
    let dir = tempfile::tempdir().expect("tempdir");
    // What bash or fish in WSL or over ssh sends when it stands in `/`.
    let root = PathBuf::from(parse_file_uri("file://host/").expect("uri"));
    let mut before = WorkspaceManager::new();
    let (ws, pane) = before.create_workspace("remote", dir.path().to_path_buf());
    before.set_pane_cwd(ws, pane, root.clone());

    let after = restarted(&before);

    let (list, _) = seen(&after);
    let names: Vec<&str> = list.iter().map(|w| w.0.as_str()).collect();
    assert_eq!(names, ["remote"], "the workspace is lost");
    assert!(
        allowed(&root, dir.path()).contains(&list[0].3[0]),
        "{list:?}"
    );
}

/// Every form in which a shell can report a folder.
fn reports(dir: &Path) -> Vec<String> {
    let here = std::env::current_dir().expect("current dir");
    let mut uris = vec![
        "file://host/".to_string(),
        "file:///".to_string(),
        "file:////".to_string(),
        "file:///%5C".to_string(),
        "file:///no/such/folder".to_string(),
    ];
    for folder in here.ancestors().chain([dir]) {
        let text = folder.to_str().expect("utf-8").replace('\\', "/");
        let text = text.replace('%', "%25").replace(' ', "%20");
        let (drive, rest) = match text.split_once(':') {
            Some((drive, rest)) if cfg!(windows) => (format!("/{drive}:"), rest),
            _ => (String::new(), text.as_str()),
        };
        uris.push(format!("file://host{drive}{rest}"));
        uris.push(format!("file://host{rest}"));
        uris.push(format!("file://host{rest}/"));
        if !drive.is_empty() {
            uris.push(format!("file://host{drive}"));
        }
    }
    uris
}

/// Whether the path in `uri` is no full local folder: it begins with two separators, as
/// `//server/share` does, or is a drive without a folder (`C:`).
fn may_be_refused(uri: &str) -> bool {
    let rest = uri.strip_prefix("file://").expect("scheme");
    let path = &rest[rest.find('/').expect("path")..];
    let drive_only = path.len() == 3 && path.ends_with(':');
    path.starts_with("//") || path.starts_with("/%5C") || drive_only
}

#[test]
fn no_reported_folder_costs_a_pane_or_a_workspace() {
    let root = tempfile::tempdir().expect("tempdir");
    let wide = root.path().join("é 日本");
    let start = root.path().join("start");
    std::fs::create_dir(&wide).expect("mkdir");
    std::fs::create_dir(&start).expect("mkdir");

    let uris = reports(&wide);
    let (mut cases, mut without_drive, mut followed) = (0, 0, 0);
    for uri in &uris {
        // A refused report means that no folder was reported; every full folder must be given.
        let path = parse_file_uri(uri).map(PathBuf::from);
        assert!(path.is_some() || may_be_refused(uri), "{uri} is refused");
        let may = match &path {
            Some(path) => allowed(path, &start),
            None => vec![start.clone()],
        };
        let is_dir = path.as_ref().is_some_and(|p| p.is_dir());
        let is_absolute = path.as_ref().is_some_and(|p| p.is_absolute());
        without_drive += usize::from(is_dir && !is_absolute);
        followed += usize::from(is_dir && is_absolute);
        // Each set of the four panes that reports it; the last workspace has one pane only.
        for who in 1..16_usize {
            for focus in 0..3_usize {
                let mut before = WorkspaceManager::new();
                let (a, p) = before.create_workspace("three", start.clone());
                let q = before.split_pane(a, p, SplitAxis::Vertical).expect("down");
                let r = before
                    .split_pane(a, p, SplitAxis::Horizontal)
                    .expect("side");
                let (b, s) = before.create_workspace("one", start.clone());
                before.focus_pane(a, [p, q, r][focus]).expect("focus");
                let panes = [(a, p), (a, q), (a, r), (b, s)];
                for (bit, (ws, pane)) in panes.into_iter().enumerate() {
                    if let (Some(path), true) = (&path, who & (1 << bit) != 0) {
                        before.set_pane_cwd(ws, pane, path.clone());
                    }
                }
                let what = format!("{uri} reported by {who:04b}, focus {focus}");

                let after = restarted(&before);

                let ((old, old_shown), (new, new_shown)) = (seen(&before), seen(&after));
                assert_eq!(new.len(), 2, "{what}: a workspace is lost");
                assert_eq!(new_shown, old_shown, "{what}");
                for (old, new) in old.iter().zip(&new) {
                    assert_eq!((&new.0, &new.1, new.2), (&old.0, &old.1, old.2), "{what}");
                    for folder in &new.3 {
                        assert!(folder.is_absolute() && folder.is_dir(), "{what}: {new:?}");
                    }
                }
                for (bit, (ws, pane)) in panes.into_iter().enumerate() {
                    let mut order = Vec::new();
                    drawn(&before.workspace(ws).expect("ws").layout, &mut order);
                    let at = order.iter().position(|id| *id == pane).expect("pane");
                    let got = &new[usize::from(ws == b)].3[at];
                    if who & (1 << bit) != 0 {
                        assert!(may.contains(got), "{what}: {got:?} is none of {may:?}");
                    } else {
                        assert_eq!(got, &start, "{what}");
                    }
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, uris.len() * 45);
    assert!(followed >= 3, "{followed}");
    if cfg!(windows) {
        assert!(without_drive >= 3, "{without_drive}");
    }
}

#[test]
fn keeps_every_layout_that_can_be_built() {
    let root = tempfile::tempdir().expect("tempdir");
    let folders: Vec<PathBuf> = ["a", "b b", "ü"]
        .iter()
        .map(|name| root.path().join(name))
        .collect();
    for folder in &folders {
        std::fs::create_dir(folder).expect("mkdir");
    }
    let mut split_layouts = 0;
    for seed in 1..=300_u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut pick = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) as usize % n
        };
        let mut m = WorkspaceManager::new();
        m.create_workspace("first", folders[0].clone());
        for step in 0..30 {
            let all: Vec<(WorkspaceId, PaneId)> = m
                .workspaces()
                .iter()
                .flat_map(|ws| ws.panes.keys().map(move |p| (ws.id, *p)))
                .collect();
            let (ws, pane) = all[pick(all.len())];
            let (other, _) = all[pick(all.len())];
            // A refusal (too many stacked, last pane) leaves the layout as it was.
            match pick(9) {
                0 => drop(m.create_workspace(format!("w {seed} {step}"), folders[pick(3)].clone())),
                1 | 2 => drop(m.split_pane(ws, pane, SplitAxis::Horizontal)),
                3 => drop(m.split_pane(ws, pane, SplitAxis::Vertical)),
                4 => drop(m.set_pane_cwd(ws, pane, folders[pick(3)].clone())),
                5 => drop(m.resize_split(ws, &[pick(2) == 0], pick(100) as f32 / 97.0)),
                6 => drop(m.move_pane(ws, pane, MoveTarget::Workspace(other))),
                7 => drop(m.close_pane(ws, pane)),
                _ => drop(m.focus_pane(ws, pane)),
            }
        }
        let after = restarted(&m);
        assert_eq!(seen(&after), seen(&m), "seed {seed}");
        assert_eq!(seen(&restarted(&after)), seen(&m), "seed {seed}, twice");
        for ws in after.workspaces() {
            assert_eq!(ws.cwd, ws.panes[&ws.active_pane].cwd, "seed {seed}");
            assert!(ws.panes.values().all(|p| p.launch.is_none()), "seed {seed}");
        }
        split_layouts += usize::from(after.workspaces().iter().any(|w| w.panes.len() > 2));
    }
    assert!(split_layouts > 200, "{split_layouts}");
}
