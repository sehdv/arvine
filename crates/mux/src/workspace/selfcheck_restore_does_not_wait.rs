//! Attack on the folder lookup of a restore: the result is what the one-by-one lookup gave,
//! and a lookup that does not answer is not waited for.

use super::super::SplitAxis;
use super::*;
use std::sync::{Condvar, Mutex};

/// Well under the wait of a restore: nothing that answers may come near it.
const SOON: Duration = Duration::from_secs(5);

/// The lookup as it was before: one pane at a time, without a limit.
fn old_folder(path: &Path) -> Option<PathBuf> {
    let found = path
        .is_absolute()
        .then(|| path.ancestors().find(|p| p.is_dir()))?;
    found.map(Path::to_path_buf)
}

#[derive(Debug, PartialEq)]
struct Seen {
    name: String,
    shape: String,
    folders: Vec<PathBuf>,
    focus: usize,
    branch: Option<String>,
}

fn split_text(axis: SplitAxis, ratio: f32, first: String, second: String) -> String {
    format!("({axis:?} {ratio} {first} {second})")
}

/// The old restore written out: what must be seen, and which workspace is shown.
fn expected(saved: &SavedLayout) -> (Vec<Seen>, Option<usize>) {
    fn walk(
        node: &SplitNode,
        depth: usize,
        keep: &mut dyn FnMut(PaneId) -> bool,
    ) -> Option<String> {
        match node {
            SplitNode::Leaf(id) => keep(*id).then(|| "L".to_string()),
            SplitNode::Split { .. } if depth == 40 => None,
            SplitNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first = walk(first, depth + 1, keep);
                let second = walk(second, depth + 1, keep);
                match (first, second) {
                    (Some(a), Some(b)) => {
                        let ratio = if ratio.is_nan() {
                            0.5
                        } else {
                            ratio.clamp(0.1, 0.9)
                        };
                        Some(split_text(*axis, ratio, a, b))
                    }
                    (a, b) => a.or(b),
                }
            }
        }
    }
    let (mut all, mut shown, mut panes) = (Vec::new(), None, 0);
    for (index, ws) in saved.workspaces.iter().enumerate() {
        if all.len() == 64 {
            break;
        }
        let mut kept: Vec<(PaneId, PathBuf)> = Vec::new();
        let shape = walk(&ws.layout, 0, &mut |id| {
            if panes == 256 || kept.iter().any(|k| k.0 == id) {
                return false;
            }
            let folder = ws.panes.get(&id).and_then(|p| old_folder(p));
            folder.map(|f| kept.push((id, f))).is_some() && {
                panes += 1;
                true
            }
        });
        let Some(shape) = shape else {
            continue;
        };
        let focus = kept.iter().position(|k| k.0 == ws.active_pane).unwrap_or(0);
        let before = ws.panes.get(&ws.active_pane);
        let before = before.or_else(|| ws.panes.get(&kept[focus].0));
        let branch = ws.worktree_branch.clone().filter(|b| {
            before == Some(&kept[focus].1) && !b.is_empty() && !b.chars().any(char::is_control)
        });
        if index == saved.active {
            shown = Some(all.len());
        }
        all.push(Seen {
            name: ws.name.clone(),
            shape,
            folders: kept.into_iter().map(|k| k.1).collect(),
            focus,
            branch,
        });
    }
    let shown = shown.or((!all.is_empty()).then_some(0));
    (all, shown)
}

/// Restores into a new manager; also checks that ids run left to right and that nothing
/// which answers is waited for.
fn restored(saved: &SavedLayout, what: &str) -> (Vec<Seen>, Option<usize>) {
    fn walk(node: &SplitNode, ids: &mut Vec<PaneId>) -> String {
        match node {
            SplitNode::Leaf(id) => {
                ids.push(*id);
                "L".to_string()
            }
            SplitNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first = walk(first, ids);
                split_text(*axis, *ratio, first, walk(second, ids))
            }
        }
    }
    let mut mgr = WorkspaceManager::new();
    let start = Instant::now();
    let count = mgr.restore_layout(saved);
    assert!(start.elapsed() < SOON, "{what}: {:?}", start.elapsed());
    let all = mgr.workspaces();
    assert_eq!(count, all.len(), "{what}");
    let mut given = Vec::new();
    let seen = all
        .iter()
        .map(|ws| {
            let mut ids = Vec::new();
            let shape = walk(&ws.layout, &mut ids);
            assert_eq!(ids.len(), ws.panes.len(), "{what}");
            given.extend(ids.clone());
            let focus = ids.iter().position(|id| *id == ws.active_pane);
            assert_eq!(ws.cwd, ws.panes[&ws.active_pane].cwd, "{what}");
            Seen {
                name: ws.name.clone(),
                shape,
                folders: ids.iter().map(|id| ws.panes[id].cwd.clone()).collect(),
                focus: focus.expect("focus"),
                branch: ws.worktree_branch.clone(),
            }
        })
        .collect();
    assert!(
        given.iter().copied().eq(1..=given.len() as PaneId),
        "{what}"
    );
    let shown = all
        .iter()
        .position(|ws| Some(ws.id) == mgr.active_workspace_id());
    (seen, shown)
}

fn workspace(name: &str, layout: SplitNode, panes: Vec<(PaneId, PathBuf)>) -> SavedWorkspace {
    SavedWorkspace {
        name: name.into(),
        worktree_branch: Some("feat/x".into()),
        active_pane: 1,
        layout,
        panes: panes.into_iter().collect(),
    }
}

fn split(first: SplitNode, second: SplitNode) -> SplitNode {
    SplitNode::Split {
        axis: SplitAxis::Vertical,
        ratio: 0.5,
        first: Box::new(first),
        second: Box::new(second),
    }
}

/// A row of panes `1..=folders.len()`, deeper to the left.
fn row(name: &str, folders: &[PathBuf]) -> SavedWorkspace {
    let last = folders.len() as PaneId;
    let tree = (2..=last).fold(SplitNode::Leaf(1), |a, id| split(a, SplitNode::Leaf(id)));
    workspace(name, tree, (1..).zip(folders.iter().cloned()).collect())
}

/// Folders of every kind, several of them the same folder spelled in another way.
fn pool(root: &Path) -> Vec<PathBuf> {
    let a = root.join("a");
    for dir in [a.join("deep"), root.join("b b"), root.join("é 日本")] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    std::fs::write(root.join("file.txt"), "x").expect("write");
    let text = a.to_str().expect("utf-8").to_string();
    let mut pool = vec![
        root.to_path_buf(),
        a.clone(),
        a.join("deep"),
        root.join("b b"),
        root.join("é 日本"),
        root.join("é 日本").join("gone"),
        a.join("gone").join("deeper"),
        a.join("..").join("b b"),
        a.join("."),
        a.join(""),
        root.join("file.txt"),
        root.join("file.txt").join("under"),
        root.join("n\0l"),
        PathBuf::from(text.replace('\\', "/")),
    ];
    // A lower-case drive on Windows; on other systems the same text again.
    let mut lower = text.clone();
    if lower.get(1..2) == Some(":") {
        lower[..1].make_ascii_lowercase();
    }
    pool.push(PathBuf::from(lower));
    for relative in ["", ".", "..", "src", "a/b", "C:", "\\x", "/no/such/folder"] {
        pool.push(PathBuf::from(relative));
    }
    pool
}

#[test]
fn restores_what_the_lookup_of_one_pane_at_a_time_restored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = pool(dir.path());
    let (mut cases, mut panes, mut branches) = (0, 0, 0);
    for seed in 1..=600_u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut pick = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) as usize % n
        };
        // Few folders per case, so that panes share them often.
        let some: Vec<PathBuf> = (0..1 + pick(5))
            .map(|_| pool[pick(pool.len())].clone())
            .collect();
        let workspaces = (0..pick(5))
            .map(|w| {
                let mut tree = SplitNode::Leaf(1 + pick(6) as PaneId);
                for _ in 0..pick(7) {
                    let leaf = SplitNode::Leaf(1 + pick(9) as PaneId);
                    tree = SplitNode::Split {
                        axis: [SplitAxis::Vertical, SplitAxis::Horizontal][pick(2)],
                        ratio: [0.5, 0.0, 2.0, f32::NAN, 0.3][pick(5)],
                        first: Box::new(tree),
                        second: Box::new(leaf),
                    };
                }
                // Pane 9 is never in the map.
                let map = (1..9)
                    .map(|id| (id, some[pick(some.len())].clone()))
                    .collect();
                let mut ws = workspace(&format!("w{w}"), tree, map);
                ws.active_pane = 1 + pick(10) as PaneId;
                if pick(3) == 0 {
                    ws.worktree_branch =
                        [None, Some(String::new()), Some("a\nb".into())][pick(3)].clone();
                }
                ws
            })
            .collect();
        let saved = SavedLayout {
            active: pick(6),
            workspaces,
        };
        let what = format!("seed {seed}: {saved:?}");
        let got = restored(&saved, &what);
        assert_eq!(got, expected(&saved), "{what}");
        cases += 1;
        panes += got.0.iter().map(|w| w.folders.len()).sum::<usize>();
        branches += got.0.iter().filter(|w| w.branch.is_some()).count();
    }
    assert_eq!(cases, 600);
    assert!(panes > 1000 && branches > 100, "{panes} {branches}");
}

#[test]
fn keeps_the_caps_on_large_layouts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let here = vec![dir.path().to_path_buf()];
    let many: Vec<PathBuf> = (0..30).map(|_| here[0].clone()).collect();
    let cases = [
        ("70 workspaces", (0..70).map(|_| row("w", &here)).collect()),
        ("360 panes", (0..12).map(|_| row("w", &many)).collect()),
        (
            "deeper than the cap",
            vec![row("w", &[many.clone(), many].concat())],
        ),
    ];
    for (what, workspaces) in cases {
        let saved = SavedLayout {
            active: 69,
            workspaces,
        };
        assert_eq!(restored(&saved, what), expected(&saved), "{what}");
    }
}

#[test]
fn only_the_first_256_different_folders_are_looked_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real = vec![dir.path().to_path_buf()];
    let cases = [
        ("255 before it", 255, 255, 1),
        ("256 before it", 256, 256, 0),
        ("one folder 300 times before it", 300, 1, 1),
    ];
    for (what, panes, different, expected) in cases {
        let missing: Vec<PathBuf> = (0..panes)
            .map(|i| PathBuf::from(format!("gone{}", i % different)))
            .collect();
        // Rows of 30, so that none is cut by the depth cap.
        let mut workspaces: Vec<_> = missing.chunks(30).map(|c| row("gone", c)).collect();
        workspaces.push(row("real", &real));
        let saved = SavedLayout {
            active: 0,
            workspaces,
        };
        assert_eq!(restored(&saved, what).0.len(), expected, "{what}");
    }
}

/// Lookups wait at the gate until the test opens it (30 s at most, so a join fails).
#[derive(Default)]
struct Gate(Mutex<bool>, Condvar);

impl Gate {
    fn wait(&self) {
        let shut = self.0.lock().expect("lock");
        let limit = Duration::from_secs(30);
        drop(self.1.wait_timeout_while(shut, limit, |open| !*open));
    }

    fn open(&self) {
        *self.0.lock().expect("lock") = true;
        self.1.notify_all();
    }
}

#[test]
fn whichever_lookups_hang_the_others_are_found_at_the_limit() {
    let cases: [(usize, fn(usize) -> bool); 6] = [
        (12, |_| true),
        (12, |i| i == 0),
        (12, |i| i == 11),
        (12, |i| i != 5),
        (12, |i| i % 2 == 0),
        (256, |i| i % 2 == 1),
    ];
    for (count, hangs) in cases {
        let all: Vec<PathBuf> = (0..count)
            .map(|i| PathBuf::from(format!("{i:03}")))
            .collect();
        let quick: Vec<PathBuf> = (0..count)
            .filter(|i| !hangs(*i))
            .map(|i| all[i].clone())
            .collect();
        let gate = Arc::new(Gate::default());
        let shut = Arc::clone(&gate);
        let limit = Duration::from_secs(2);
        let start = Instant::now();
        let found = find_folders(all.iter().map(PathBuf::as_path), limit, move |p| {
            if hangs(p.to_str().and_then(|s| s.parse().ok()).expect("number")) {
                shut.wait();
            }
            Some(p.to_path_buf())
        });
        let took = start.elapsed();
        gate.open();
        let what = format!("{count} folders, {} quick: {took:?}", quick.len());
        assert!(took >= limit && took < limit + SOON, "{what}");
        assert_eq!(found.into_keys().collect::<Vec<_>>(), quick, "{what}");
    }
}

#[test]
fn a_limit_of_nothing_returns_at_once() {
    let all = [PathBuf::from("a"), PathBuf::from("b")];
    let start = Instant::now();
    let found = find_folders(all.iter().map(PathBuf::as_path), Duration::ZERO, |p| {
        Some(p.to_path_buf())
    });
    assert!(start.elapsed() < SOON);
    assert!(found.iter().all(|(k, v)| k == v && all.contains(k)));
}

#[test]
fn one_folder_in_several_spellings_is_looked_up_once() {
    let all = ["x/y", "x/y/", "x/./y", "x//y", "x/y/."].map(PathBuf::from);
    let calls = Arc::new(Mutex::new(0));
    let count = Arc::clone(&calls);
    let found = find_folders(all.iter().map(PathBuf::as_path), SOON, move |p| {
        *count.lock().expect("lock") += 1;
        Some(p.to_path_buf())
    });
    assert_eq!(*calls.lock().expect("lock"), 1);
    assert!(all.iter().all(|p| found.contains_key(p)));
}
