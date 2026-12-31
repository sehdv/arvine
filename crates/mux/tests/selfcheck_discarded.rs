//! A discard taken back, checked on real repositories.

use std::collections::BTreeMap;
use std::fs;
#[cfg(windows)]
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::discarded::{discard, Discarded, LIMIT};
use arvine_mux::stage::{self, unstaged, LineKind, Part, Seen};

/// Contents and whether it is protected; links by their target. Folders are left out.
type Snapshot = BTreeMap<PathBuf, (Vec<u8>, u32)>;

fn walk(dir: &Path, found: &mut Snapshot) {
    for entry in fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        let meta = path.symlink_metadata().expect("metadata");
        if meta.is_dir() {
            walk(&path, found);
            continue;
        }
        #[cfg(unix)]
        let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions());
        #[cfg(not(unix))]
        let mode = u32::from(meta.permissions().readonly());
        let body = if meta.is_symlink() {
            let target = fs::read_link(&path).expect("read_link");
            format!("link to {}", target.display()).into_bytes()
        } else {
            fs::read(&path).expect("read")
        };
        found.insert(path, (body, mode));
    }
}

struct Repo {
    dir: tempfile::TempDir,
    root: PathBuf,
}

impl Repo {
    fn new(config: &[(&str, &str)], files: &[(&str, &[u8])]) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("repo");
        fs::create_dir(&root).expect("mkdir");
        let repo = Repo { dir, root };
        repo.git(&["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.email", "t@example.com"),
            ("user.name", "Tester"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ]
        .iter()
        .chain(config)
        {
            repo.git(&["config", key, value]);
        }
        for (path, body) in files {
            repo.write(path, body);
        }
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        let done = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()
            .expect("git");
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(done.status.success(), "git {args:?}: {said}");
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    fn write(&self, path: &str, body: &[u8]) {
        let full = self.at(path);
        fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
        fs::write(full, body).expect("write");
    }

    fn remove(&self, path: &str) {
        fs::remove_file(self.at(path)).expect("remove");
    }

    /// Everything on disk, the repository's own files and the index among them.
    fn snapshot(&self) -> Snapshot {
        let mut found = Snapshot::new();
        walk(self.dir.path(), &mut found);
        found
    }

    fn seen(&self, path: &str) -> Seen {
        unstaged(&self.root, path).expect("diff").seen
    }

    fn discard(&self, path: &str, part: &Part) -> Option<Discarded> {
        discard(&self.root, path, part, self.seen(path)).expect("discard")
    }

    fn kept(&self, path: &str) -> Discarded {
        self.discard(path, &Part::File).expect("kept")
    }
}

/// Discards, takes it back and compares everything with what was there before.
fn round(repo: &Repo, cwd: &Path, path: &str, part: &Part, name: &str) {
    let seen = unstaged(cwd, path).expect("diff").seen;
    let before = repo.snapshot();
    let kept = discard(cwd, path, part, seen).expect(name).expect(name);
    assert_eq!(kept.path(), path, "{name}");
    assert_ne!(repo.snapshot(), before, "{name}: nothing was discarded");
    assert_eq!(kept.undo(), Ok(()), "{name}");
    assert_eq!(repo.snapshot(), before, "{name}");
    assert!(kept.undo().is_err(), "{name}: taken back twice");
    assert_eq!(repo.snapshot(), before, "{name}");
}

fn numbered(changed: &[usize]) -> Vec<u8> {
    (0..30)
        .map(|i| match changed.contains(&i) {
            true => format!("changed {i}\n"),
            false => format!("line {i}\n"),
        })
        .collect::<String>()
        .into_bytes()
}

/// The first removed and the first added line of the first hunk.
fn first_change(repo: &Repo, path: &str) -> Part {
    let diff = unstaged(&repo.root, path).expect("diff");
    let lines = &diff.hunks[0].lines;
    let first = |kind| lines.iter().position(|l| l.kind == kind).expect("changed");
    Part::Lines {
        hunk: 0,
        lines: vec![first(LineKind::Removed), first(LineKind::Added)],
    }
}

#[test]
fn a_discard_is_taken_back_exactly() {
    type Body<'a> = Option<&'a [u8]>;
    let (plain, twice) = (numbered(&[]), numbered(&[2, 3, 25]));
    let cases: [(&str, &str, Body, Body); 13] = [
        ("whole file", "a.txt", Some(b"one\n"), Some(b"two\n")),
        ("untracked", "new.txt", None, Some(b"new\n")),
        ("untracked in folders", "x/y/new.txt", None, Some(b"new\n")),
        ("untracked and empty", "new.txt", None, Some(b"")),
        ("deleted", "a.txt", Some(b"one\n"), None),
        ("emptied", "a.txt", Some(b"one\n"), Some(b"")),
        ("filled", "a.txt", Some(b""), Some(b"one\n")),
        (
            "binary",
            "a.bin",
            Some(b"\0\x01\x02"),
            Some(b"\0\xff\r\n\0"),
        ),
        ("untracked binary", "a.bin", None, Some(b"\0\xfe")),
        ("no final newline", "a.txt", Some(b"a\nb"), Some(b"a\nc")),
        (
            "non-ascii name",
            "\u{e9}t\u{e9} \u{4e2d}.txt",
            Some(b"a\n"),
            Some(b"b\n"),
        ),
        ("kept CRLF", "a.txt", Some(b"a\r\nb\r\n"), Some(b"a\r\nc\n")),
        ("many lines", "a.txt", Some(&plain), Some(&twice)),
    ];
    for (name, path, committed, now) in cases {
        let files: Vec<(&str, &[u8])> = committed.map(|body| (path, body)).into_iter().collect();
        let repo = Repo::new(&[], &files);
        match now {
            Some(body) => repo.write(path, body),
            None => repo.remove(path),
        }
        round(&repo, &repo.root, path, &Part::File, name);
    }
}

#[test]
fn hunks_and_lines_are_taken_back() {
    for autocrlf in ["false", "true"] {
        let ending = |body: Vec<u8>| match autocrlf {
            "true" => String::from_utf8(body)
                .expect("text")
                .replace('\n', "\r\n")
                .into_bytes(),
            _ => body,
        };
        let config = [("core.autocrlf", autocrlf)];
        for name in ["hunk", "lines", "whole"] {
            let repo = Repo::new(&config, &[("a.txt", &numbered(&[]))]);
            repo.write("a.txt", &ending(numbered(&[2, 3, 25])));
            let part = match name {
                "hunk" => Part::Hunk(1),
                "lines" => first_change(&repo, "a.txt"),
                _ => Part::File,
            };
            round(&repo, &repo.root, "a.txt", &part, name);
        }
        // Line endings unlike the ones a checkout writes come back too.
        let repo = Repo::new(&config, &[("a.txt", b"a\nb\n")]);
        repo.write("a.txt", b"a\nc\n");
        round(&repo, &repo.root, "a.txt", &Part::File, "LF");
    }
}

#[test]
fn a_protected_file_is_protected_again() {
    let repo = Repo::new(&[], &[("a.txt", b"one\n")]);
    repo.write("a.txt", b"two\n");
    let mut permissions = fs::metadata(repo.at("a.txt")).expect("meta").permissions();
    permissions.set_readonly(true);
    fs::set_permissions(repo.at("a.txt"), permissions).expect("protect");
    round(&repo, &repo.root, "a.txt", &Part::File, "read only");
}

#[test]
fn a_subfolder_and_a_linked_worktree_work() {
    let repo = Repo::new(&[], &[("sub/a.txt", b"one\n")]);
    repo.write("sub/a.txt", b"two\n");
    let sub = repo.at("sub");
    round(&repo, &sub, "sub/a.txt", &Part::File, "subfolder");
    repo.git(&["worktree", "add", "-q", "../linked", "-b", "other"]);
    let linked = repo.dir.path().join("linked");
    fs::write(linked.join("sub/a.txt"), b"three\n").expect("write");
    fs::write(linked.join("new.txt"), b"new\n").expect("write");
    round(&repo, &linked, "sub/a.txt", &Part::File, "worktree");
    round(
        &repo,
        &linked.join("sub"),
        "new.txt",
        &Part::File,
        "worktree untracked",
    );
}

/// Makes a link to a file, if this system allows it.
fn link(target: &str, at: &Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, at);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, at);
    made.is_ok()
}

/// A link to a folder that needs no rights: a junction on Windows.
fn folder_link(target: &Path, at: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).expect("link");
    #[cfg(windows)]
    {
        let done = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([at, target])
            .output()
            .expect("mklink");
        assert!(done.status.success(), "mklink");
    }
}

#[test]
fn links_come_back() {
    let repo = Repo::new(&[("core.symlinks", "true")], &[("a.txt", b"a\n")]);
    if !link("a.txt", &repo.at("new")) {
        eprintln!("no links here: not checked");
        return;
    }
    round(&repo, &repo.root, "new", &Part::File, "untracked link");
    repo.git(&["add", "new"]);
    repo.git(&["commit", "-q", "-m", "link"]);
    repo.remove("new");
    assert!(link("gone", &repo.at("new")));
    round(&repo, &repo.root, "new", &Part::File, "retargeted link");
    repo.remove("new");
    repo.write("new", b"now a file\n");
    round(&repo, &repo.root, "new", &Part::File, "link made a file");
    repo.remove("a.txt");
    assert!(link("new", &repo.at("a.txt")));
    round(&repo, &repo.root, "a.txt", &Part::File, "file made a link");
}

#[cfg(unix)]
#[test]
fn modes_come_back_only_where_the_discard_changed_them() {
    use std::os::unix::fs::PermissionsExt;
    let chmod = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
    };
    for mode in [0o755, 0o600, 0o700] {
        let repo = Repo::new(&[("core.filemode", "true")], &[("a.txt", b"one\n")]);
        repo.write("a.txt", b"two\n");
        chmod(&repo.at("a.txt"), mode);
        round(&repo, &repo.root, "a.txt", &Part::File, "mode and text");
        repo.write("a.txt", b"one\n");
        chmod(&repo.at("a.txt"), 0o755);
        round(&repo, &repo.root, "a.txt", &Part::File, "mode alone");
    }
}

#[test]
fn only_what_fits_in_the_limit_is_kept() {
    let size = usize::try_from(LIMIT).expect("size");
    let big = vec![b'x'; size + 1];
    for (length, fits) in [(size, true), (size + 1, false)] {
        let repo = Repo::new(&[], &[]);
        repo.write("new.bin", &big[..length]);
        let kept = repo.discard("new.bin", &Part::File);
        assert_eq!(kept.is_some(), fits);
        assert!(!repo.at("new.bin").exists(), "discarded either way");
        if let Some(kept) = kept {
            assert_eq!(kept.undo(), Ok(()));
            assert!(fs::read(repo.at("new.bin")).expect("read") == big[..length]);
        }
    }
    // What the discard leaves may be larger than the limit: it is not what gets written back.
    let repo = Repo::new(&[], &[("big.bin", &big)]);
    repo.write("big.bin", b"small\n");
    let kept = repo.kept("big.bin");
    assert_eq!(kept.undo(), Ok(()));
    assert_eq!(fs::read(repo.at("big.bin")).expect("read"), b"small\n");
}

#[test]
fn a_folder_in_the_place_of_the_file_is_not_kept() {
    // A folder of empty folders: discarded as before.
    let repo = Repo::new(&[], &[("a.txt", b"one\n")]);
    repo.remove("a.txt");
    fs::create_dir_all(repo.at("a.txt/empty")).expect("mkdir");
    assert!(repo.discard("a.txt", &Part::File).is_none());
    assert_eq!(fs::read(repo.at("a.txt")).expect("read"), b"one\n");
}

/// Something done to "sub/a.txt" after the discard.
type Tamper = fn(&Repo);

fn clear(repo: &Repo) {
    let full = repo.at("sub/a.txt");
    if full.is_dir() {
        fs::remove_dir_all(full).expect("remove");
    } else if full.symlink_metadata().is_ok() {
        fs::remove_file(full).expect("remove");
    }
}

#[test]
fn undo_is_refused_once_the_path_has_changed_and_works_when_it_is_back() {
    let tampers: [(&str, Tamper); 6] = [
        ("same length", |r| r.write("sub/a.txt", b"ONE\n")),
        ("longer", |r| r.write("sub/a.txt", b"one\nmore\n")),
        ("empty", |r| r.write("sub/a.txt", b"")),
        ("gone", clear),
        ("a folder", |r| {
            clear(r);
            fs::create_dir_all(r.at("sub/a.txt")).expect("mkdir");
        }),
        ("a link", |r| {
            clear(r);
            r.write("sub/twin", b"one\n");
            if !link("twin", &r.at("sub/a.txt")) {
                fs::create_dir(r.at("sub/a.txt")).expect("mkdir");
            }
        }),
    ];
    // The discard leaves the committed file, or nothing for an untracked one.
    for tracked in [true, false] {
        for (name, tamper) in tampers {
            // With nothing left behind, "gone" is no change.
            if !tracked && name == "gone" {
                continue;
            }
            let files: &[(&str, &[u8])] = match tracked {
                true => &[("sub/a.txt", b"one\n")],
                false => &[("sub/other", b"x\n")],
            };
            let repo = Repo::new(&[], files);
            repo.write("sub/a.txt", b"mine\n");
            let kept = repo.kept("sub/a.txt");
            tamper(&repo);
            let tampered = repo.snapshot();
            assert!(kept.undo().is_err(), "{name}, tracked {tracked}");
            assert_eq!(repo.snapshot(), tampered, "{name}, tracked {tracked}");
            clear(&repo);
            if tracked {
                repo.write("sub/a.txt", b"one\n");
            }
            assert_eq!(kept.undo(), Ok(()), "{name}, tracked {tracked}");
            assert_eq!(fs::read(repo.at("sub/a.txt")).expect("read"), b"mine\n");
        }
    }
}

#[test]
fn undo_never_goes_through_a_link_or_a_file_on_the_way() {
    for tracked in [true, false] {
        let files: &[(&str, &[u8])] = match tracked {
            true => &[("sub/deep/a.txt", b"one\n")],
            false => &[],
        };
        let repo = Repo::new(&[], files);
        repo.write("sub/deep/a.txt", b"mine\n");
        let kept = repo.kept("sub/deep/a.txt");
        // The same content outside, so that only the way there gives it away.
        let outside = repo.dir.path().join("outside");
        fs::create_dir_all(outside.join("deep")).expect("mkdir");
        if tracked {
            fs::write(outside.join("deep/a.txt"), b"one\n").expect("write");
        }
        let _ = fs::create_dir(repo.at("sub"));
        fs::rename(repo.at("sub"), repo.at("aside")).expect("rename");

        folder_link(&outside, &repo.at("sub"));
        let there = || fs::read(outside.join("deep/a.txt")).ok();
        let before = there();
        assert!(kept.undo().is_err(), "link, tracked {tracked}");
        assert_eq!(there(), before);
        fs::remove_dir(repo.at("sub"))
            .or_else(|_| fs::remove_file(repo.at("sub")))
            .expect("unlink");

        repo.write("sub", b"a file\n");
        let before = repo.snapshot();
        assert!(kept.undo().is_err(), "file, tracked {tracked}");
        assert_eq!(repo.snapshot(), before);
        repo.remove("sub");

        fs::rename(repo.at("aside"), repo.at("sub")).expect("rename");
        assert_eq!(kept.undo(), Ok(()), "tracked {tracked}");
        assert_eq!(
            fs::read(repo.at("sub/deep/a.txt")).expect("read"),
            b"mine\n"
        );
    }
}

#[test]
fn a_missing_folder_is_made_again() {
    let repo = Repo::new(&[], &[]);
    repo.write("x/y/new.txt", b"new\n");
    let kept = repo.kept("x/y/new.txt");
    let _ = fs::remove_dir(repo.at("x/y"));
    let _ = fs::remove_dir(repo.at("x"));
    assert!(!repo.at("x").exists());
    assert_eq!(kept.undo(), Ok(()));
    assert_eq!(fs::read(repo.at("x/y/new.txt")).expect("read"), b"new\n");
}

#[test]
fn a_refused_discard_is_the_same_as_before() {
    let repo = Repo::new(&[], &[("a.txt", b"one\n"), ("sub/b.txt", b"b\n")]);
    repo.write("a.txt", b"two\n");
    let seen = repo.seen("a.txt");
    repo.write("a.txt", b"three\n");
    let before = repo.snapshot();
    for path in ["a.txt", "../a.txt", ".git/config", "sub", "gone"] {
        let was = stage::discard(&repo.root, path, &Part::File, seen).expect_err(path);
        let got = discard(&repo.root, path, &Part::File, seen).expect_err(path);
        assert_eq!(got, was, "{path}");
        assert_eq!(repo.snapshot(), before, "{path}");
    }
}

#[test]
fn contents_are_not_printed() {
    let repo = Repo::new(&[], &[]);
    repo.write("key.txt", b"SECRET");
    let kept = repo.kept("key.txt");
    let printed = format!("{kept:?} {kept:#?}");
    assert!(printed.contains("key.txt"));
    for leak in ["SECRET", "83, 69, 67"] {
        assert!(!printed.contains(leak), "{printed}");
    }
}

// Attacks on the unit's own claims.

#[test]
fn every_shape_of_change_comes_back() {
    let base: Vec<String> = (0..12).map(|i| format!("line {i}")).collect();
    let edit = |name: &str| {
        let mut lines = base.clone();
        match name {
            "last" => lines[11] = "new".into(),
            "appended" => lines.push("new".into()),
            "cut" => lines.truncate(6),
            "apart" => {
                lines.remove(1);
                lines.insert(9, "new \u{e9}".into());
            }
            _ => lines = vec!["new".into()],
        }
        lines
    };
    let body = |lines: &[String], end: &str, last: bool| {
        let mut text = lines.join(end);
        if last {
            text.push_str(end);
        }
        text.into_bytes()
    };
    let (mut tried, mut taken_back) = (0, 0);
    for (autocrlf, committed_last) in [("false", true), ("false", false), ("true", true)] {
        let committed = body(&base, "\n", committed_last);
        let repo = Repo::new(&[("core.autocrlf", autocrlf)], &[("a.txt", &committed)]);
        for change in ["last", "appended", "cut", "apart", "all"] {
            for (end, last) in [("\n", true), ("\n", false), ("\r\n", true)] {
                let now = body(&edit(change), end, last);
                for which in 0..3 {
                    let name = format!(
                        "{change} {end:?} last {last} autocrlf {autocrlf}/{committed_last} part {which}"
                    );
                    repo.write("a.txt", &now);
                    let diff = unstaged(&repo.root, "a.txt").expect(&name);
                    let changed: Vec<usize> = diff.hunks.first().map_or_else(Vec::new, |h| {
                        let kinds = h.lines.iter().enumerate();
                        kinds
                            .filter(|(_, l)| l.kind != LineKind::Context)
                            .map(|(i, _)| i)
                            .collect()
                    });
                    let part = match (which, changed.last()) {
                        (0, _) => Part::File,
                        (1, _) => Part::Hunk(0),
                        (_, Some(&line)) => Part::Lines {
                            hunk: 0,
                            lines: vec![line],
                        },
                        _ => continue,
                    };
                    tried += 1;
                    let before = repo.snapshot();
                    match discard(&repo.root, "a.txt", &part, diff.seen) {
                        Ok(kept) => {
                            let kept = kept.expect(&name);
                            assert_eq!(kept.undo(), Ok(()), "{name}");
                            taken_back += 1;
                        }
                        Err(e) => assert!(!e.is_empty(), "{name}"),
                    }
                    assert_eq!(repo.snapshot(), before, "{name}");
                }
            }
        }
    }
    assert!(tried >= 125, "{tried}");
    assert!(taken_back * 10 >= tried * 9, "{taken_back} of {tried}");
}

#[test]
fn what_is_staged_stays_staged() {
    // The repository's own folder has a space and letters outside ASCII.
    let outer = Repo::new(&[], &[("a.txt", b"one\n"), ("b.txt", b"b\n")]);
    outer.git(&[
        "worktree",
        "add",
        "-q",
        "../w \u{e9}\u{4e2d}",
        "-b",
        "other",
    ]);
    let repo = Repo {
        root: outer.dir.path().join("w \u{e9}\u{4e2d}"),
        dir: outer.dir,
    };
    repo.write("a.txt", b"staged\n");
    repo.write("new.txt", b"staged new\n");
    repo.git(&["add", "a.txt", "new.txt"]);
    repo.git(&["rm", "-q", "--cached", "b.txt"]);
    repo.write("a.txt", b"then changed\n");
    repo.write("new.txt", b"then changed\n");
    for path in ["a.txt", "new.txt", "b.txt"] {
        round(&repo, &repo.root, path, &Part::File, path);
    }
    repo.remove("new.txt");
    round(
        &repo,
        &repo.root,
        "new.txt",
        &Part::File,
        "staged, then deleted",
    );
}

#[test]
fn a_link_that_git_keeps_as_a_file_comes_back() {
    let repo = Repo::new(&[("core.symlinks", "false")], &[]);
    repo.write("to", b"target");
    repo.git(&["add", "to"]);
    let done = Command::new("git")
        .arg("-C")
        .arg(&repo.root)
        .args(["ls-files", "-s", "to"])
        .output()
        .expect("git");
    let listed = String::from_utf8_lossy(&done.stdout);
    let oid = listed.split(' ').nth(1).expect("oid");
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("120000,{oid},l"),
    ]);
    repo.write("l", b"elsewhere");
    round(&repo, &repo.root, "l", &Part::File, "link as a file");
}

#[test]
fn discards_of_one_file_are_taken_back_last_first() {
    let repo = Repo::new(&[], &[("a.txt", &numbered(&[]))]);
    repo.write("a.txt", &numbered(&[2, 25]));
    let first = repo.discard("a.txt", &Part::Hunk(0)).expect("kept");
    let second = repo.discard("a.txt", &Part::Hunk(0)).expect("kept");
    let both = repo.snapshot();
    assert!(first.undo().is_err());
    assert_eq!(repo.snapshot(), both);
    assert_eq!(second.undo(), Ok(()));
    assert_eq!(first.undo(), Ok(()));
    assert_eq!(
        fs::read(repo.at("a.txt")).expect("read"),
        numbered(&[2, 25])
    );
}

#[test]
fn nothing_is_made_once_the_worktree_is_gone() {
    for path in ["new.txt", "x/y/new.txt"] {
        let repo = Repo::new(&[], &[("a.txt", b"one\n")]);
        repo.git(&["worktree", "add", "-q", "../linked", "-b", "other"]);
        let linked = repo.dir.path().join("linked");
        fs::create_dir_all(linked.join("x/y")).expect("mkdir");
        fs::write(linked.join(path), b"new\n").expect("write");
        let seen = unstaged(&linked, path).expect("diff").seen;
        let kept = discard(&linked, path, &Part::File, seen)
            .expect("discard")
            .expect("kept");
        fs::remove_dir_all(&linked).expect("remove");
        assert!(kept.undo().is_err(), "{path}");
        assert!(!linked.exists(), "{path}");
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

    const HIDDEN: u32 = 2;

    fn attrib(flag: &str, path: &Path) {
        let done = Command::new("attrib").arg(flag).arg(path).output();
        assert!(done.expect("attrib").status.success(), "attrib {flag}");
    }

    fn hidden(path: &Path) -> bool {
        fs::metadata(path).expect("meta").file_attributes() & HIDDEN != 0
    }

    /// Tracked and changed: undo writes over a file. Untracked: undo makes one. Deleted:
    /// undo removes one.
    fn shaped(shape: &str) -> (Repo, &'static str) {
        let repo = Repo::new(&[], &[("a.txt", b"one\n")]);
        match shape {
            "changed" => repo.write("a.txt", b"mine\n"),
            "deleted" => repo.remove("a.txt"),
            _ => {
                repo.write("new.txt", b"mine\n");
                return (repo, "new.txt");
            }
        }
        (repo, "a.txt")
    }

    #[test]
    fn a_hidden_or_protected_file_comes_back_as_it_was() {
        for flag in ["+h", "+r"] {
            for shape in ["changed", "untracked"] {
                let (repo, path) = shaped(shape);
                attrib(flag, &repo.at(path));
                let was = fs::metadata(repo.at(path)).expect("meta").file_attributes();
                // Reading a diff may write git's empty blob: read one before the snapshot.
                repo.seen(path);
                let before = repo.snapshot();
                let kept = repo.kept(path);
                assert_eq!(kept.undo(), Ok(()), "{flag} {shape}");
                assert_eq!(repo.snapshot(), before, "{flag} {shape}");
                let is = fs::metadata(repo.at(path)).expect("meta").file_attributes();
                assert_eq!(is, was, "{flag} {shape}");
                attrib("-r", &repo.at(path));
            }
        }
    }

    #[test]
    fn a_file_hidden_after_the_discard_is_still_taken_back() {
        let (repo, path) = shaped("changed");
        let kept = repo.kept(path);
        attrib("+h", &repo.at(path));
        assert_eq!(kept.undo(), Ok(()));
        assert_eq!(fs::read(repo.at(path)).expect("read"), b"mine\n");
        assert!(hidden(&repo.at(path)));
    }

    #[test]
    fn a_write_that_is_refused_changes_nothing_and_can_be_tried_again() {
        // Sharing: none, read only, read and write; then the read-only mark.
        for share in [Some(0), Some(1), Some(3), None] {
            for shape in ["changed", "deleted"] {
                // Over a file, reading is enough to stop it; a removal needs no more
                // than "no delete".
                if shape == "deleted" && share.is_none() {
                    continue;
                }
                if shape == "changed" && share == Some(3) {
                    continue;
                }
                let (repo, path) = shaped(shape);
                let kept = repo.kept(path);
                let before = repo.snapshot();
                let name = format!("{share:?} {shape}");
                let held = share.map(|share| {
                    let mut options = File::options();
                    options.read(true).share_mode(share);
                    options.open(repo.at(path)).expect("hold")
                });
                if held.is_none() {
                    attrib("+r", &repo.at(path));
                }
                assert!(kept.undo().is_err(), "{name}");
                drop(held);
                attrib("-r", &repo.at(path));
                assert_eq!(repo.snapshot(), before, "{name}");
                assert_eq!(kept.undo(), Ok(()), "{name}");
            }
        }
    }

    #[test]
    fn a_junction_is_never_replaced_by_something_else() {
        for tracked in [true, false] {
            for part in [Part::File, Part::Hunk(0)] {
                let files: &[(&str, &[u8])] = match tracked {
                    true => &[("a.txt", b"one\n")],
                    false => &[],
                };
                let repo = Repo::new(&[], files);
                if tracked {
                    repo.remove("a.txt");
                }
                let target = repo.dir.path().join("target");
                fs::create_dir(&target).expect("mkdir");
                folder_link(&target, &repo.at("a.txt"));
                fs::remove_dir(&target).expect("rmdir");
                let name = format!("tracked {tracked} {part:?}");
                let link = || fs::read_link(repo.at("a.txt")).ok();
                let was = link();
                assert!(was.is_some(), "{name}");
                let Ok(diff) = unstaged(&repo.root, "a.txt") else {
                    continue;
                };
                let got = discard(&repo.root, "a.txt", &part, diff.seen);
                if let Ok(Some(kept)) = got {
                    let left = fs::read(repo.at("a.txt")).ok();
                    if kept.undo().is_ok() {
                        assert_eq!(link(), was, "{name}");
                    } else {
                        assert_eq!(fs::read(repo.at("a.txt")).ok(), left, "{name}");
                    }
                } else {
                    assert_eq!(link(), was, "{name}");
                }
            }
        }
    }
}
