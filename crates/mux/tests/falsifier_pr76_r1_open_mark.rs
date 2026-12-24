#![allow(warnings, clippy::all)]
//! The "open" mark of a worktree row is `pane_worktree` naming that row. A shell reports its
//! folder the way the user typed it (letter case on Windows, a link), git lists the real path.
//! Both name one folder, so the row must be marked, and `open_folder` must find the pane.

use arvine_mux::git::parse_worktree_porcelain;
use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};
use std::path::{Path, PathBuf};

const WT: &str = "Wt \u{fc}n\u{ef}";
const INNER: &str = "Wt \u{fc}n\u{ef}/Inner";
const ROWS: [&str; 3] = ["Repo", WT, INNER];
const WAYS: usize = if cfg!(windows) { 7 } else { 3 };

struct Tree {
    _tmp: tempfile::TempDir,
    /// The real path of the folder that holds everything, without `\\?\`.
    root: PathBuf,
    /// Another way to the same folder: a symlink, on Windows a junction.
    link: PathBuf,
}

#[cfg(windows)]
fn make_link(target: &Path, link: &Path) {
    let out = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("run mklink");
    assert!(out.status.success(), "mklink: {out:?}");
}

#[cfg(unix)]
fn make_link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).expect("symlink");
}

fn tree() -> Tree {
    let tmp = tempfile::tempdir().expect("tmp");
    let real = std::fs::canonicalize(tmp.path()).expect("real");
    let real = real.to_str().expect("utf-8 temp folder");
    let base = PathBuf::from(real.strip_prefix(r"\\?\").unwrap_or(real));
    let root = base.join("Real");
    for dir in ["Repo/.git", "Repo/src"] {
        std::fs::create_dir_all(root.join(dir)).expect("mkdir");
    }
    for dir in [
        format!("{WT}/Sub"),
        format!("{INNER}/Deep"),
        format!("{WT}-2"),
    ] {
        std::fs::create_dir_all(root.join(dir)).expect("mkdir");
    }
    for wt in [WT, INNER] {
        std::fs::write(root.join(wt).join(".git"), "gitdir: x").expect("git file");
    }
    let link = base.join("Link");
    make_link(&root, &link);
    Tree {
        _tmp: tmp,
        root,
        link,
    }
}

/// The path as git prints it: real, with forward slashes.
fn row(t: &Tree, name: &str) -> PathBuf {
    let path = t.root.join(name);
    let text = path.to_str().expect("utf-8");
    if cfg!(windows) {
        PathBuf::from(text.replace('\\', "/"))
    } else {
        path
    }
}

/// Every way to write `root/rel` that names the same folder on this system.
fn spellings(t: &Tree, rel: &str) -> Vec<(&'static str, PathBuf)> {
    let real = t.root.join(rel);
    let text = real.to_str().expect("utf-8").to_string();
    let mut all = vec![
        ("as is", real.clone()),
        ("trailing separator", real.join("")),
        ("through a link", t.link.join(rel)),
    ];
    if cfg!(windows) {
        let back = text.replace('/', "\\");
        all.push(("forward slashes", PathBuf::from(text.replace('\\', "/"))));
        all.push(("lower case", PathBuf::from(text.to_lowercase())));
        all.push(("upper case", PathBuf::from(text.to_uppercase())));
        all.push(("verbatim", PathBuf::from(format!(r"\\?\{back}"))));
    }
    all
}

/// A pane whose folder is `cwd`, reported by the shell or given when it was made.
fn pane_at(t: &Tree, cwd: &Path, reported: bool) -> (WorkspaceManager, WorkspaceId, PaneId) {
    let mut mgr = WorkspaceManager::new();
    let start = if reported {
        t.root.join("Repo")
    } else {
        cwd.to_path_buf()
    };
    let (ws, pane) = mgr.create_workspace("w", start);
    if reported {
        mgr.set_pane_cwd(ws, pane, cwd.to_path_buf());
    }
    let list: String = ROWS
        .iter()
        .map(|r| format!("worktree {}\n\n", row(t, r).display()))
        .collect();
    let at = mgr.workspace(ws).expect("ws").cwd.clone();
    assert!(mgr.set_workspace_worktrees(ws, &at, parse_worktree_porcelain(&list)));
    (mgr, ws, pane)
}

fn marked(mgr: &WorkspaceManager, ws: WorkspaceId, pane: PaneId) -> Option<PathBuf> {
    mgr.pane_worktree(ws, pane).map(|w| w.path.clone())
}

#[test]
fn a_folder_typed_another_way_still_marks_its_worktree() {
    let t = tree();
    let real = t.root.join(WT);
    let typed = if cfg!(windows) {
        PathBuf::from(real.to_str().expect("utf-8").to_lowercase())
    } else {
        t.link.join(WT)
    };
    assert!(typed.is_dir(), "{typed:?}");
    let (mgr, ws, pane) = pane_at(&t, &typed, true);
    assert_eq!(
        marked(&mgr, ws, pane),
        Some(row(&t, WT)),
        "pane in {typed:?}"
    );
}

#[test]
fn every_spelling_marks_the_deepest_worktree_and_no_other() {
    let t = tree();
    let cases: [(String, Option<&str>); 8] = [
        ("Repo".into(), Some("Repo")),
        ("Repo/src".into(), Some("Repo")),
        (WT.into(), Some(WT)),
        (format!("{WT}/Sub"), Some(WT)),
        (INNER.into(), Some(INNER)),
        (format!("{INNER}/Deep"), Some(INNER)),
        (format!("{WT}-2"), None),
        (String::new(), None),
    ];
    let mut wrong = Vec::new();
    let mut ran = 0;
    for (rel, want) in &cases {
        for (how, cwd) in spellings(&t, rel) {
            assert!(cwd.is_dir(), "{how}: {cwd:?}");
            for reported in [true, false] {
                ran += 1;
                let (mgr, ws, pane) = pane_at(&t, &cwd, reported);
                let got = marked(&mgr, ws, pane);
                let want = want.map(|w| row(&t, w));
                if got != want {
                    wrong.push(format!("{how}, reported {reported}: {cwd:?} marks {got:?}"));
                }
            }
        }
    }
    assert_eq!(ran, 8 * 2 * WAYS);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn keeps_open_folder_finding_the_pane_in_every_spelling() {
    let t = tree();
    let mut ran = 0;
    for (rel, there) in [
        (WT.to_string(), true),
        (format!("{WT}/Sub"), true),
        (INNER.to_string(), false),
        (format!("{INNER}/Deep"), false),
        (format!("{WT}-2"), false),
        ("Repo".to_string(), false),
    ] {
        for (how, cwd) in spellings(&t, &rel) {
            for (asked, folder) in spellings(&t, WT) {
                ran += 1;
                let (mut mgr, ws, pane) = pane_at(&t, &cwd, true);
                let got = mgr.open_folder(&folder).expect("open");
                assert_eq!(
                    got == (ws, pane),
                    there,
                    "pane {how} {cwd:?}, asked {asked} {folder:?}"
                );
                let panes = mgr.workspace(ws).expect("ws").panes.len();
                assert_eq!(panes, 1 + usize::from(!there), "{cwd:?} {folder:?}");
                assert_eq!(mgr.workspaces().len(), 1);
            }
        }
    }
    assert_eq!(ran, 6 * WAYS * WAYS);
}

/// Some programs cannot start in a `\\?\` folder, so a pane must not be given one.
#[test]
fn keeps_the_folder_of_a_pane_free_of_a_verbatim_prefix() {
    let t = tree();
    let mut ran = 0;
    for (how, cwd) in spellings(&t, "Repo/src") {
        if how == "verbatim" {
            continue;
        }
        for reported in [true, false] {
            ran += 1;
            let (mgr, ws, pane) = pane_at(&t, &cwd, reported);
            let kept = &mgr.workspace(ws).expect("ws").panes[&pane].cwd;
            assert!(kept.is_dir(), "{how}: {kept:?}");
            assert!(
                !kept.to_string_lossy().starts_with(r"\\?\"),
                "{how}: {kept:?}"
            );
        }
    }
    assert_eq!(ran, if cfg!(windows) { 12 } else { 6 });
}

/// On Linux another letter case is another folder.
#[cfg(target_os = "linux")]
#[test]
fn keeps_letter_case_apart_on_linux() {
    let t = tree();
    let other = t.root.join("repo");
    std::fs::create_dir(&other).expect("mkdir");
    for reported in [true, false] {
        let (mgr, ws, pane) = pane_at(&t, &other, reported);
        assert_eq!(marked(&mgr, ws, pane), None);
    }
}
