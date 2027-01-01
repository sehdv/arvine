//! Discarding an untracked link to a folder is refused, as for a folder.

use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::stage::{discard, unstaged, Part};

/// A repository with "e/f" committed, and a folder beside it.
fn repo() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let (root, outside) = (dir.path().join("repo"), dir.path().join("outside"));
    for folder in [&root.join("e"), &outside] {
        std::fs::create_dir_all(folder).expect("mkdir");
        std::fs::write(folder.join("f"), "keep\n").expect("write");
    }
    git(&root, &["init", "-q"]);
    git(&root, &["add", "-A"]);
    let who = ["-c", "user.email=t@example.com", "-c", "user.name=Tester"];
    git(&root, &[&who[..], &["commit", "-q", "-m", "base"]].concat());
    (dir, root, outside)
}

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("git");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Every discard that can be asked for is refused, and the link and both files stay.
fn keeps(root: &Path, outside: &Path, path: &str) {
    for part in [
        Part::File,
        Part::Hunk(0),
        Part::Lines {
            hunk: 0,
            lines: vec![0],
        },
    ] {
        if let Ok(diff) = unstaged(root, path) {
            let said = discard(root, path, &part, diff.seen);
            assert!(said.is_err(), "{path} {part:?}");
        }
        assert!(root.join(path).symlink_metadata().is_ok(), "{path}");
        for kept in [root.join("e/f"), outside.join("f")] {
            assert_eq!(std::fs::read(kept).expect(path), b"keep\n");
        }
    }
}

#[cfg(windows)]
#[test]
fn a_junction_is_never_discarded() {
    let (_dir, root, outside) = repo();
    for (name, to) in [("in", root.join("e")), ("out", outside.clone())] {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(root.join(name))
            .arg(to.components().collect::<PathBuf>())
            .output()
            .expect("mklink");
        assert!(made.status.success());
        keeps(&root, &outside, name);
    }
}

#[cfg(unix)]
#[test]
fn an_untracked_link_is_discarded_only_when_it_leads_to_no_folder() {
    use arvine_mux::stage::stage;
    use std::os::unix::fs::symlink;

    let (_dir, root, outside) = repo();
    let link = |to: &Path, name: &str| symlink(to, root.join(name)).expect(name);
    link(Path::new("e"), "near");
    link(&root.join("e"), "full");
    link(&outside, "out");
    link(Path::new("near"), "chain");
    for name in ["near", "full", "out", "chain"] {
        // It is still read as the link it is, and can still be staged.
        let diff = unstaged(&root, name).expect(name);
        assert_eq!(diff.hunks.len(), 1, "{name}");
        keeps(&root, &outside, name);
        stage(&root, name, &Part::File, diff.seen).expect(name);
        assert!(git(&root, &["ls-files", "-s", name]).starts_with("120000"));
    }

    link(Path::new("e/f"), "file");
    link(Path::new("nowhere"), "dangling");
    for name in ["file", "dangling"] {
        let diff = unstaged(&root, name).expect(name);
        discard(&root, name, &Part::File, diff.seen).expect(name);
        assert!(root.join(name).symlink_metadata().is_err(), "{name}");
    }
    assert_eq!(std::fs::read(root.join("e/f")).expect("read"), b"keep\n");
}
