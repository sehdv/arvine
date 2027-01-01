//! Where a discard changed the permissions, undo asks for the ones it left too.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::discarded::{discard, Discarded};
use arvine_mux::stage::{unstaged, Part};

fn run(program: &str, args: &[&str], dir: &Path) {
    let done = Command::new(program).args(args).current_dir(dir).output();
    let done = done.expect(program);
    let said = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{program} {args:?}: {said}");
}

/// A repository with "a.txt" staged; a discard brings that back.
fn repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("a.txt");
    fs::write(&file, b"one\n").expect("write");
    for args in [
        &["init", "-q"][..],
        &["config", "core.autocrlf", "false"],
        &[
            "config",
            "core.filemode",
            if cfg!(unix) { "true" } else { "false" },
        ],
        &["add", "a.txt"],
    ] {
        run("git", args, dir.path());
    }
    (dir, file)
}

fn kept(dir: &Path) -> Discarded {
    let seen = unstaged(dir, "a.txt").expect("diff").seen;
    discard(dir, "a.txt", &Part::File, seen)
        .expect("discard")
        .expect("kept")
}

#[cfg(windows)]
#[test]
fn an_attribute_set_after_the_discard_is_not_written_over() {
    use std::os::windows::fs::MetadataExt;

    let attributes = |file: &Path| fs::metadata(file).expect("meta").file_attributes();
    // Set before the discard, which drops it; then set by the user afterwards.
    for (before, after) in [("h", "h"), ("r", "h")] {
        let (dir, file) = repo();
        let name = format!("+{before}, then +{after}");
        let attrib = |flag: String| run("attrib", &[&flag, "a.txt"], dir.path());
        fs::write(&file, b"mine\n").expect("write");
        attrib(format!("+{before}"));
        let was = attributes(&file);

        let kept = kept(dir.path());
        let left = attributes(&file);
        assert_ne!(left, was, "{name}: the discard changed nothing");

        attrib(format!("+{after}"));
        let changed = attributes(&file);
        assert!(kept.undo().is_err(), "{name}");
        assert_eq!(attributes(&file), changed, "{name}");
        assert_eq!(fs::read(&file).expect("read"), b"one\n", "{name}");

        attrib(format!("-{after}"));
        assert_eq!(kept.undo(), Ok(()), "{name}");
        assert_eq!(attributes(&file), was, "{name}");
        assert_eq!(fs::read(&file).expect("read"), b"mine\n", "{name}");
        assert!(kept.undo().is_err(), "{name}: taken back twice");
        attrib("-r".into());
    }
}

#[cfg(unix)]
#[test]
fn a_mode_set_after_the_discard_is_not_written_over() {
    use std::os::unix::fs::PermissionsExt;

    let mode = |file: &Path| fs::metadata(file).expect("meta").permissions().mode() & 0o7777;
    let chmod = |file: &Path, mode| {
        fs::set_permissions(file, fs::Permissions::from_mode(mode)).expect("chmod");
    };
    // The mode alone, and the mode with the contents.
    for mine in [&b"one\n"[..], b"mine\n"] {
        let (dir, file) = repo();
        fs::write(&file, mine).expect("write");
        chmod(&file, 0o755);

        let kept = kept(dir.path());
        let left = mode(&file);
        assert_ne!(left, 0o755, "the discard changed nothing");

        chmod(&file, 0o604);
        assert!(kept.undo().is_err());
        assert_eq!(mode(&file), 0o604);
        assert_eq!(fs::read(&file).expect("read"), b"one\n");

        chmod(&file, left);
        assert_eq!(kept.undo(), Ok(()));
        assert_eq!(mode(&file), 0o755);
        assert_eq!(fs::read(&file).expect("read"), mine);
        assert!(kept.undo().is_err(), "taken back twice");
        assert_eq!(mode(&file), 0o755);
    }
}
