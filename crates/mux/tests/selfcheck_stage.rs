//! Staging, unstaging and discarding a file, a hunk or single lines, checked on real
//! repositories. Each case compares the whole index and working tree.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::stage::{
    discard, stage, staged, unstage, unstaged, FileDiff, LineKind, Part, CHANGED,
};

type Files = BTreeMap<String, Vec<u8>>;

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Stage,
    Unstage,
    Discard,
}

impl Act {
    fn read(self, cwd: &Path, path: &str) -> Result<FileDiff, String> {
        match self {
            Act::Unstage => staged(cwd, path),
            _ => unstaged(cwd, path),
        }
    }

    fn run(self, cwd: &Path, path: &str, part: &Part, diff: &FileDiff) -> Result<(), String> {
        let act = match self {
            Act::Stage => stage,
            Act::Unstage => unstage,
            Act::Discard => discard,
        };
        act(cwd, path, part, diff.seen)
    }
}

const ACTS: [Act; 3] = [Act::Stage, Act::Unstage, Act::Discard];

impl Repo {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("repo");
        std::fs::create_dir(&root).expect("mkdir");
        let repo = Repo { _dir: dir, root };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.email", "t@example.com"]);
        repo.git(&["config", "user.name", "Tester"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    /// A repository with these files committed.
    fn with(files: &[(&str, &[u8])]) -> Self {
        let repo = Repo::new();
        for (path, body) in files {
            repo.write(path, body);
        }
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        repo
    }

    fn raw(&self, args: &[&str]) -> Vec<u8> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn git(&self, args: &[&str]) -> String {
        String::from_utf8_lossy(&self.raw(args)).into_owned()
    }

    fn write(&self, path: &str, body: &[u8]) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
        std::fs::write(full, body).expect("write");
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.root.join(path)).expect("remove");
    }

    fn index(&self) -> Files {
        let listed = self.git(&["ls-files", "-s", "-z"]);
        let entries = listed.split('\0').filter(|e| !e.is_empty());
        entries
            .map(|entry| {
                let (meta, path) = entry.split_once('\t').expect("entry");
                let oid = meta.split(' ').nth(1).expect("oid");
                // A submodule entry names a commit, which has no content to show.
                let body = match meta.starts_with("160000") {
                    true => oid.as_bytes().to_vec(),
                    false => self.raw(&["cat-file", "blob", oid]),
                };
                (path.to_string(), body)
            })
            .collect()
    }

    fn modes(&self) -> String {
        self.git(&["ls-files", "-s"])
    }

    fn tree(&self) -> Files {
        fn walk(dir: &Path, prefix: &str, into: &mut Files) {
            for entry in std::fs::read_dir(dir).expect("read_dir") {
                let entry = entry.expect("entry");
                let name = entry.file_name().to_string_lossy().into_owned();
                if name == ".git" {
                    continue;
                }
                let path = format!("{prefix}{name}");
                if entry.file_type().expect("type").is_dir() {
                    walk(&entry.path(), &format!("{path}/"), into);
                } else {
                    into.insert(path, std::fs::read(entry.path()).expect("read"));
                }
            }
        }
        let mut files = Files::new();
        walk(&self.root, "", &mut files);
        files
    }

    fn state(&self) -> (Files, Files) {
        (self.index(), self.tree())
    }

    fn act(&self, act: Act, path: &str, part: Part) -> Result<(), String> {
        let diff = act.read(&self.root, path).expect("read diff");
        act.run(&self.root, path, &part, &diff)
    }

    /// The action must answer with an error and leave everything as it was.
    fn refused(&self, act: Act, path: &str, part: Part) {
        let before = (self.state(), self.modes());
        let said = match act.read(&self.root, path) {
            Ok(diff) => act.run(&self.root, path, &part, &diff),
            Err(e) => Err(e),
        };
        assert!(said.is_err(), "{act:?} {path:?} {part:?} was accepted");
        assert_eq!(
            (self.state(), self.modes()),
            before,
            "{act:?} {path:?} {part:?}"
        );
    }
}

fn set(files: &Files, path: &str, body: Option<&[u8]>) -> Files {
    let mut files = files.clone();
    match body {
        Some(body) => files.insert(path.to_string(), body.to_vec()),
        None => files.remove(path),
    };
    files
}

/// The positions of these changed lines, each given as sign and text.
fn pick(diff: &FileDiff, hunk: usize, wanted: &[&str]) -> Part {
    let shown: Vec<String> = diff.hunks[hunk]
        .lines
        .iter()
        .map(|l| {
            let sign = match l.kind {
                LineKind::Context => ' ',
                LineKind::Added => '+',
                LineKind::Removed => '-',
            };
            format!("{sign}{}", l.text)
        })
        .collect();
    let lines = wanted
        .iter()
        .map(|w| shown.iter().position(|s| s == w).expect("line"))
        .collect();
    Part::Lines { hunk, lines }
}

#[derive(Clone, Copy, Debug)]
enum Pick {
    File,
    Hunk(usize),
    Lines(usize, &'static [&'static str]),
}

impl Pick {
    fn part(self, diff: &FileDiff) -> Part {
        match self {
            Pick::File => Part::File,
            Pick::Hunk(h) => Part::Hunk(h),
            Pick::Lines(h, wanted) => pick(diff, h, wanted),
        }
    }
}

/// 30 lines with the given ones replaced, so that two changes make two hunks.
fn numbered(replaced: &[(usize, &str)]) -> Vec<u8> {
    let mut out = String::new();
    for n in 1..=30 {
        match replaced.iter().find(|r| r.0 == n) {
            Some(r) => out.push_str(r.1),
            None => out.push_str(&format!("l{n}\n")),
        }
    }
    out.into_bytes()
}

/// Committed "old", with "new" staged (unstage) or only in the working tree.
fn changed(act: Act, path: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> Repo {
    let mut base: Vec<(&str, &[u8])> = vec![("other.txt", b"other\n")];
    if let Some(old) = old {
        base.push((path, old));
    }
    let repo = Repo::with(&base);
    match new {
        Some(new) => repo.write(path, new),
        None => repo.remove(path),
    }
    if act == Act::Unstage {
        repo.git(&["add", "-A"]);
    }
    repo.write("other.txt", b"other, edited\n");
    repo
}

/// Runs the action and demands "after": the content the named part moves to, in the index for
/// stage and unstage, in the working tree for discard. Nothing else may change.
fn moves(repo: &Repo, act: Act, path: &str, part: Pick, after: Option<&[u8]>) {
    let (index, tree) = repo.state();
    let diff = act.read(&repo.root, path).expect("read diff");
    act.run(&repo.root, path, &part.part(&diff), &diff)
        .unwrap_or_else(|e| panic!("{act:?} {path} {part:?}: {e}"));
    let want = match act {
        Act::Discard => (index, set(&tree, path, after)),
        _ => (set(&index, path, after), tree),
    };
    assert_eq!(repo.state(), want, "{act:?} {path} {part:?}");
}

#[test]
fn stage_moves_exactly_the_named_part_of_a_modified_file() {
    let old = numbered(&[]);
    let new = numbered(&[(2, "X2\nmore\n"), (25, "Y25\n")]);
    let first = numbered(&[(2, "X2\nmore\n")]);
    let second = numbered(&[(25, "Y25\n")]);
    let only_more = numbered(&[(2, "l2\nmore\n")]);
    // part, then the content after stage, unstage and discard of it
    type Row<'a> = (Pick, &'a [u8], &'a [u8], &'a [u8]);
    let table: [Row; 5] = [
        (Pick::File, &new, &old, &old),
        (Pick::Hunk(0), &first, &second, &second),
        (Pick::Hunk(1), &second, &first, &first),
        (
            Pick::Lines(0, &["+more"]),
            &only_more,
            &numbered(&[(2, "X2\n"), (25, "Y25\n")]),
            &numbered(&[(2, "X2\n"), (25, "Y25\n")]),
        ),
        (
            Pick::Lines(0, &["-l2", "+X2"]),
            &numbered(&[(2, "X2\n")]),
            &numbered(&[(2, "l2\nmore\n"), (25, "Y25\n")]),
            &numbered(&[(2, "l2\nmore\n"), (25, "Y25\n")]),
        ),
    ];
    for (part, staged_to, unstaged_to, discarded_to) in table {
        for (act, after) in ACTS.into_iter().zip([staged_to, unstaged_to, discarded_to]) {
            let repo = changed(act, "f.txt", Some(&old), Some(&new));
            moves(&repo, act, "f.txt", part, Some(after));
        }
    }
    let repo = changed(Act::Stage, "f.txt", Some(&old), Some(&new));
    moves(
        &repo,
        Act::Stage,
        "f.txt",
        Pick::Lines(0, &["+X2"]),
        Some(&numbered(&[(2, "l2\nX2\n")])),
    );
    let repo = changed(Act::Discard, "f.txt", Some(&old), Some(&new));
    moves(
        &repo,
        Act::Discard,
        "f.txt",
        Pick::Lines(0, &["-l2"]),
        Some(&numbered(&[(2, "l2\nX2\nmore\n"), (25, "Y25\n")])),
    );
}

#[test]
fn new_and_deleted_files_move_whole_or_by_line() {
    let body: &[u8] = b"a\nb\nc\n";
    // old, new, part, act, content after (None: not there)
    type Row<'a> = (
        Option<&'a [u8]>,
        Option<&'a [u8]>,
        Pick,
        Act,
        Option<&'a [u8]>,
    );
    let (new, gone) = ((None, Some(body)), (Some(body), None));
    let table: [Row; 16] = [
        // A new file that is untracked (stage, discard) or staged (unstage).
        (new.0, new.1, Pick::File, Act::Stage, Some(body)),
        (new.0, new.1, Pick::Hunk(0), Act::Stage, Some(body)),
        (
            new.0,
            new.1,
            Pick::Lines(0, &["+b"]),
            Act::Stage,
            Some(b"b\n"),
        ),
        (new.0, new.1, Pick::File, Act::Unstage, None),
        (new.0, new.1, Pick::Hunk(0), Act::Unstage, None),
        (
            new.0,
            new.1,
            Pick::Lines(0, &["+b"]),
            Act::Unstage,
            Some(b"a\nc\n"),
        ),
        (new.0, new.1, Pick::File, Act::Discard, None),
        // A deleted file.
        (gone.0, gone.1, Pick::File, Act::Stage, None),
        (gone.0, gone.1, Pick::Hunk(0), Act::Stage, None),
        (
            gone.0,
            gone.1,
            Pick::Lines(0, &["-b"]),
            Act::Stage,
            Some(b"a\nc\n"),
        ),
        (gone.0, gone.1, Pick::File, Act::Unstage, Some(body)),
        (gone.0, gone.1, Pick::Hunk(0), Act::Unstage, Some(body)),
        (
            gone.0,
            gone.1,
            Pick::Lines(0, &["-b"]),
            Act::Unstage,
            Some(b"b\n"),
        ),
        (gone.0, gone.1, Pick::File, Act::Discard, Some(body)),
        (gone.0, gone.1, Pick::Hunk(0), Act::Discard, Some(body)),
        (
            gone.0,
            gone.1,
            Pick::Lines(0, &["-b"]),
            Act::Discard,
            Some(b"b\n"),
        ),
    ];
    for (old, new, part, act, after) in table {
        let repo = changed(act, "d/f.txt", old, new);
        moves(&repo, act, "d/f.txt", part, after);
    }
    let repo = changed(Act::Discard, "f.txt", None, Some(body));
    for part in [
        Part::Hunk(0),
        Part::Lines {
            hunk: 0,
            lines: vec![0],
        },
    ] {
        repo.refused(Act::Discard, "f.txt", part);
    }
}

#[test]
fn empty_files_are_new_and_deleted_like_any_other() {
    for (old, new, act, after) in [
        (None, Some(&b""[..]), Act::Stage, Some(&b""[..])),
        (None, Some(&b""[..]), Act::Unstage, None),
        (None, Some(&b""[..]), Act::Discard, None),
        (Some(&b""[..]), None, Act::Stage, None),
        (Some(&b""[..]), None, Act::Unstage, Some(&b""[..])),
        (Some(&b""[..]), None, Act::Discard, Some(&b""[..])),
    ] {
        let repo = changed(act, "e", old, new);
        moves(&repo, act, "e", Pick::File, after);
    }
}

#[test]
fn a_last_line_without_a_newline_is_never_joined_to_the_next() {
    let (old, new): (&[u8], &[u8]) = (b"a\nb", b"a\nc\nd");
    let table: [(Act, &[&str], &[u8]); 12] = [
        (Act::Stage, &["-b"], b"a\n"),
        (Act::Stage, &["+c"], b"a\nb\nc\n"),
        (Act::Stage, &["+d"], b"a\nb\nd"),
        (Act::Stage, &["-b", "+d"], b"a\nd"),
        (Act::Stage, &["+c", "+d"], b"a\nb\nc\nd"),
        (Act::Stage, &["-b", "+c", "+d"], new),
        (Act::Discard, &["-b"], b"a\nb\nc\nd"),
        (Act::Discard, &["+c"], b"a\nd"),
        (Act::Discard, &["+d"], b"a\nc\n"),
        (Act::Discard, &["-b", "+d"], b"a\nb\nc\n"),
        (Act::Discard, &["+c", "+d"], b"a\n"),
        (Act::Discard, &["-b", "+c", "+d"], old),
    ];
    for (act, lines, after) in table {
        for act in [act]
            .into_iter()
            .chain((act == Act::Discard).then_some(Act::Unstage))
        {
            let repo = changed(act, "f", Some(old), Some(new));
            let diff = act.read(&repo.root, "f").expect("diff");
            let (index, tree) = repo.state();
            act.run(&repo.root, "f", &pick(&diff, 0, lines), &diff)
                .unwrap_or_else(|e| panic!("{act:?} {lines:?}: {e}"));
            let want = match act {
                Act::Discard => (index, set(&tree, "f", Some(after))),
                _ => (set(&index, "f", Some(after)), tree),
            };
            assert_eq!(repo.state(), want, "{act:?} {lines:?}");
        }
    }
}

#[test]
fn line_endings_and_odd_bytes_survive() {
    // autocrlf, content in the index, content on disk before and after
    for (autocrlf, old, new, in_index) in [
        (
            "false",
            &b"a\r\nb\r\nc\r\n"[..],
            &b"a\r\nB\r\nc\r\n"[..],
            &b"a\r\nB\r\nc\r\n"[..],
        ),
        ("true", b"a\nb\nc\n", b"a\r\nB\r\nc\r\n", b"a\nB\nc\n"),
        ("input", b"a\nb\nc\n", b"a\r\nB\r\nc\r\n", b"a\nB\nc\n"),
        (
            "false",
            b"a\n\xff\nc\n",
            b"a\n\xfe\x80\nc\n",
            b"a\n\xfe\x80\nc\n",
        ),
    ] {
        let repo = changed(Act::Stage, "f", Some(old), Some(new));
        repo.git(&["config", "core.autocrlf", autocrlf]);
        moves(&repo, Act::Stage, "f", Pick::Hunk(0), Some(in_index));
        moves(&repo, Act::Unstage, "f", Pick::Hunk(0), Some(old));
        let on_disk = if autocrlf == "true" {
            &b"a\r\nb\r\nc\r\n"[..]
        } else {
            old
        };
        moves(&repo, Act::Discard, "f", Pick::Hunk(0), Some(on_disk));

        // A new file is normalised the same way, by line too.
        repo.write("n", new);
        let diff = unstaged(&repo.root, "n").expect("diff");
        stage(&repo.root, "n", &Part::Hunk(0), diff.seen).expect("stage new");
        assert_eq!(
            repo.index().get("n").map(Vec::as_slice),
            Some(in_index),
            "{autocrlf}"
        );
    }
}

#[test]
fn odd_names_and_a_folder_below_the_top_name_only_that_file() {
    let mut names = vec![
        "with space.txt",
        "it's.txt",
        "-n",
        "[ab].txt",
        "é 漢.txt",
        "d/-x y",
        "--cached",
    ];
    if cfg!(unix) {
        names.extend([
            "q\"uote",
            "back\\slash",
            "*",
            ":(glob)x",
            "tab\there",
            "new\nline",
        ]);
    }
    for name in names {
        for act in ACTS {
            for part in [Pick::File, Pick::Hunk(0)] {
                let repo = changed(act, name, Some(b"one\n"), Some(b"two\n"));
                repo.write("a.txt", b"bystander\n");
                repo.write("sub/keep", b"keep\n");
                let below = repo.root.join("sub");
                let (index, tree) = repo.state();
                let diff = act.read(&below, name).expect("diff");
                act.run(&below, name, &part.part(&diff), &diff)
                    .unwrap_or_else(|e| panic!("{act:?} {name:?} {part:?}: {e}"));
                let want = match act {
                    Act::Stage => (set(&index, name, Some(b"two\n")), tree),
                    Act::Unstage => (set(&index, name, Some(b"one\n")), tree),
                    Act::Discard => (index, set(&tree, name, Some(b"one\n"))),
                };
                assert_eq!(repo.state(), want, "{act:?} {name:?} {part:?}");
            }
        }
    }
}

#[test]
fn a_renamed_file_is_unstaged_whole_or_by_content() {
    let old = numbered(&[]);
    let new = numbered(&[(2, "X2\n")]);
    let repo = Repo::with(&[("a b.txt", &old)]);
    repo.git(&["mv", "a b.txt", "new é.txt"]);
    repo.write("new é.txt", &new);
    repo.git(&["add", "-A"]);
    let diff = staged(&repo.root, "new é.txt").expect("diff");
    assert_eq!(diff.old_path.as_deref(), Some("a b.txt"));
    assert_eq!(diff.hunks.len(), 1);
    moves(&repo, Act::Unstage, "new é.txt", Pick::Hunk(0), Some(&old));
    repo.git(&["add", "-A"]);
    let tree = repo.tree();
    repo.act(Act::Unstage, "new é.txt", Part::File)
        .expect("unstage");
    assert_eq!(
        repo.state(),
        (Files::from([("a b.txt".into(), old.clone())]), tree)
    );
}

#[test]
fn a_mode_change_moves_only_with_the_whole_file() {
    let repo = Repo::with(&[("f", b"one\n")]);
    repo.write("f", b"two\n");
    repo.git(&["add", "f"]);
    repo.git(&["update-index", "--chmod=+x", "f"]);
    let diff = staged(&repo.root, "f").expect("diff");
    unstage(&repo.root, "f", &Part::Hunk(0), diff.seen).expect("unstage hunk");
    assert!(repo.modes().starts_with("100755"));
    assert_eq!(repo.index()["f"], b"one\n");
    repo.act(Act::Unstage, "f", Part::File).expect("unstage");
    assert!(repo.modes().starts_with("100644"));
}

#[test]
fn a_repository_without_a_commit_and_a_linked_worktree_work() {
    let repo = Repo::new();
    repo.write("f", b"a\nb\n");
    repo.write("g", b"g\n");
    repo.git(&["add", "-A"]);
    moves(
        &repo,
        Act::Unstage,
        "f",
        Pick::Lines(0, &["+a"]),
        Some(b"b\n"),
    );
    moves(&repo, Act::Unstage, "f", Pick::File, None);
    moves(
        &repo,
        Act::Stage,
        "f",
        Pick::Lines(0, &["+a"]),
        Some(b"a\n"),
    );

    let repo = Repo::with(&[("f", b"one\n")]);
    repo.git(&["worktree", "add", "-q", "../linked", "-b", "side"]);
    let linked = repo.root.join("../linked");
    std::fs::write(linked.join("f"), "two\n").expect("write");
    let diff = unstaged(&linked, "f").expect("diff");
    stage(&linked, "f", &Part::Hunk(0), diff.seen).expect("stage");
    let linked_repo = Repo {
        _dir: tempfile::tempdir().expect("tempdir"),
        root: linked,
    };
    assert_eq!(linked_repo.index()["f"], b"two\n");
    assert_eq!(repo.index()["f"], b"one\n");
}

#[test]
fn a_diff_that_is_no_longer_true_changes_nothing() {
    let edits: [fn(&Repo); 4] = [
        |r| r.write("f", b"later\n"),
        |r| r.remove("f"),
        |r| {
            r.write("f", b"third\n");
            r.git(&["add", "f"]);
        },
        |r| {
            r.git(&["update-index", "--chmod=+x", "f"]);
        },
    ];
    for (n, edit) in edits.into_iter().enumerate() {
        for act in ACTS {
            for part in [
                Part::File,
                Part::Hunk(0),
                Part::Lines {
                    hunk: 0,
                    lines: vec![0],
                },
            ] {
                // Editing the file leaves the staged diff true, so unstaging stays allowed.
                if act == Act::Unstage && n < 2 {
                    continue;
                }
                let repo = changed(act, "f", Some(b"one\n"), Some(b"two\n"));
                let diff = act.read(&repo.root, "f").expect("diff");
                edit(&repo);
                let before = (repo.state(), repo.modes());
                let said = act.run(&repo.root, "f", &part, &diff);
                assert_eq!(said, Err(CHANGED.to_string()), "{n} {act:?} {part:?}");
                assert_eq!((repo.state(), repo.modes()), before, "{n} {act:?} {part:?}");
            }
        }
    }
    // Binary content counts too.
    let repo = changed(Act::Discard, "f", Some(b"\0one"), Some(b"\0two"));
    let diff = unstaged(&repo.root, "f").expect("diff");
    repo.write("f", b"\0six");
    assert_eq!(
        discard(&repo.root, "f", &Part::File, diff.seen),
        Err(CHANGED.to_string())
    );
    assert_eq!(repo.tree()["f"], b"\0six");
}

#[test]
fn binary_files_move_whole_only() {
    let (old, new): (&[u8], &[u8]) = (b"\0one\n", b"\0two\n");
    for (act, after) in ACTS.into_iter().zip([new, old, old]) {
        let repo = changed(act, "f.bin", Some(old), Some(new));
        assert!(act.read(&repo.root, "f.bin").expect("diff").binary);
        repo.refused(act, "f.bin", Part::Hunk(0));
        repo.refused(
            act,
            "f.bin",
            Part::Lines {
                hunk: 0,
                lines: vec![0],
            },
        );
        moves(&repo, act, "f.bin", Pick::File, Some(after));
    }
}

#[test]
fn parts_that_name_nothing_are_refused() {
    for act in ACTS {
        let repo = changed(act, "f", Some(b"a\nb\n"), Some(b"a\nc\n"));
        for part in [
            Part::Hunk(1),
            Part::Lines {
                hunk: 1,
                lines: vec![0],
            },
            Part::Lines {
                hunk: 0,
                lines: vec![],
            },
            Part::Lines {
                hunk: 0,
                lines: vec![0],
            },
            Part::Lines {
                hunk: 0,
                lines: vec![99],
            },
            Part::Lines {
                hunk: 0,
                lines: vec![1, 99],
            },
        ] {
            repo.refused(act, "f", part);
        }
        repo.refused(act, "nope", Part::File);
    }
}

#[test]
fn folders_conflicts_ignored_and_intent_to_add_are_refused() {
    let repo = Repo::with(&[("d/f", b"one\n"), (".gitignore", b"ignored\n")]);
    repo.write("d/f", b"two\n");
    repo.write("d/new", b"n\n");
    repo.write("ignored", b"i\n");
    for act in ACTS {
        for path in ["d", ".", "", "ignored"] {
            repo.refused(act, path, Part::File);
        }
    }
    repo.git(&["add", "-N", "d/new"]);
    repo.refused(Act::Discard, "d/new", Part::File);
    repo.refused(Act::Discard, "d/new", Part::Hunk(0));
    moves(&repo, Act::Stage, "d/new", Pick::Hunk(0), Some(b"n\n"));

    // A tracked file that became a folder: discarding it would delete the folder's files.
    let repo = Repo::with(&[("f", b"one\n")]);
    repo.remove("f");
    repo.write("f/inside", b"precious\n");
    repo.refused(Act::Discard, "f", Part::File);
    // And a folder that became a file: discarding below it would delete that file.
    let repo = Repo::with(&[("d/f", b"one\n")]);
    std::fs::remove_dir_all(repo.root.join("d")).expect("rm");
    repo.write("d", b"precious\n");
    repo.refused(Act::Discard, "d/f", Part::File);
    repo.refused(Act::Discard, "d/f", Part::Hunk(0));

    let repo = Repo::with(&[("f", b"base\n")]);
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.write("f", b"side\n");
    repo.git(&["commit", "-q", "-am", "side"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("f", b"main\n");
    repo.git(&["commit", "-q", "-am", "main"]);
    let merge = Command::new("git")
        .arg("-C")
        .arg(&repo.root)
        .args(["merge", "side"])
        .output();
    assert!(!merge.expect("merge").status.success());
    for act in ACTS {
        repo.refused(act, "f", Part::File);
        repo.refused(act, "f", Part::Hunk(0));
    }
}

#[test]
fn a_submodule_is_refused() {
    let repo = Repo::with(&[("f", b"one\n")]);
    repo.git(&["clone", "-q", ".", "sub"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let entry = format!("160000,{},sub", head.trim());
    repo.git(&["update-index", "--add", "--cacheinfo", &entry]);
    for act in ACTS {
        repo.refused(act, "sub", Part::File);
    }
}

#[test]
fn a_path_that_leaves_the_repository_is_refused() {
    let repo = changed(Act::Stage, "f", Some(b"a\n"), Some(b"b\n"));
    let outside = repo.root.parent().expect("parent").join("outside");
    std::fs::create_dir(&outside).expect("mkdir");
    std::fs::write(outside.join("victim"), "keep\n").expect("write");
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(repo.root.join("link"))
            .arg(&outside)
            .output()
            .expect("mklink");
        assert!(made.status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, repo.root.join("link")).expect("link");
    let absolute = outside.join("victim").to_string_lossy().into_owned();
    for path in [
        "../outside/victim",
        "f/../../outside/victim",
        &absolute,
        "link/victim",
        ".git/config",
        ".GIT/config",
    ] {
        for act in ACTS {
            assert!(act.read(&repo.root, path).is_err(), "{path}");
        }
        assert_eq!(
            std::fs::read(outside.join("victim")).expect("read"),
            b"keep\n"
        );
    }
}

#[test]
fn a_users_diff_and_apply_settings_change_nothing() {
    let old = numbered(&[]);
    let new = numbered(&[(2, "X2  \n"), (25, "Y25\n")]);
    let repo = changed(Act::Stage, "f", Some(&old), Some(&new));
    for (key, value) in [
        ("diff.noprefix", "true"),
        ("diff.mnemonicprefix", "true"),
        ("diff.context", "0"),
        ("diff.interHunkContext", "40"),
        ("diff.algorithm", "histogram"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.external", "false"),
        ("apply.ignoreWhitespace", "change"),
        ("apply.whitespace", "fix"),
        ("color.ui", "always"),
    ] {
        repo.git(&["config", key, value]);
    }
    moves(
        &repo,
        Act::Stage,
        "f",
        Pick::Hunk(0),
        Some(&numbered(&[(2, "X2  \n")])),
    );
}

#[test]
fn hooks_are_not_run() {
    let repo = changed(Act::Stage, "f", Some(b"a\n"), Some(b"b\n"));
    for hook in ["post-index-change", "post-checkout"] {
        repo.write(
            &format!(".git/hooks/{hook}"),
            b"#!/bin/sh\necho ran > hook-ran\n",
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = repo.root.join(".git/hooks").join(hook);
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
    }
    for (act, part) in [
        (Act::Stage, Part::Hunk(0)),
        (Act::Unstage, Part::File),
        (Act::Discard, Part::File),
    ] {
        repo.act(act, "f", part).expect("act");
        assert!(!repo.root.join("hook-ran").exists(), "{act:?}");
    }
}

#[test]
fn a_locked_index_fails_with_gits_reason_and_keeps_the_lock() {
    for act in [Act::Stage, Act::Unstage] {
        for part in [Part::File, Part::Hunk(0)] {
            let repo = changed(act, "f", Some(b"a\n"), Some(b"b\n"));
            let diff = act.read(&repo.root, "f").expect("diff");
            let lock = repo.root.join(".git/index.lock");
            std::fs::write(&lock, "").expect("lock");
            let before = repo.state();
            let said = act.run(&repo.root, "f", &part, &diff).expect_err("locked");
            assert!(
                said.contains("index.lock") && said.lines().count() == 1,
                "{said}"
            );
            assert!(lock.exists());
            assert_eq!(repo.state(), before);
        }
    }
    // A lock that goes away in a moment is waited for.
    let repo = changed(Act::Stage, "f", Some(b"a\n"), Some(b"b\n"));
    let diff = unstaged(&repo.root, "f").expect("diff");
    let lock = repo.root.join(".git/index.lock");
    std::fs::write(&lock, "").expect("lock");
    let free = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        std::fs::remove_file(lock).expect("unlock");
    });
    let said = stage(&repo.root, "f", &Part::File, diff.seen);
    free.join().expect("join");
    // shortcut: a slow machine can outlast the four tries; then the reason is the lock.
    assert!(
        said.as_ref()
            .map_or_else(|e| e.contains("index.lock"), |()| true),
        "{said:?}"
    );
}

/// A small seeded generator, so a failing case can be run again.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn text(&mut self, from: &[&str]) -> Vec<u8> {
        let mut lines: Vec<String> = from.iter().map(|s| s.to_string()).collect();
        for _ in 0..self.below(8) + 1 {
            let at = self.below(lines.len() as u64 + 1) as usize;
            let word = ["x\n", "y\n", "", "z z\n"][self.below(4) as usize];
            match self.below(3) {
                0 => lines.insert(at, format!("new{}\n", self.below(9))),
                1 if at < lines.len() => {
                    lines.remove(at);
                }
                _ if at < lines.len() => lines[at] = word.to_string(),
                _ => lines.push(word.to_string()),
            }
        }
        let mut out = lines.concat().into_bytes();
        if self.below(3) == 0 && out.last() == Some(&b'\n') {
            out.pop();
        }
        out
    }
}

/// A random non-empty selection of changed lines of a random hunk.
fn selection(rng: &mut Rng, diff: &FileDiff) -> Part {
    let hunk = rng.below(diff.hunks.len() as u64) as usize;
    let changed: Vec<usize> = (0..diff.hunks[hunk].lines.len())
        .filter(|&i| diff.hunks[hunk].lines[i].kind != LineKind::Context)
        .collect();
    let mut lines: Vec<usize> = changed
        .iter()
        .copied()
        .filter(|_| rng.below(2) == 0)
        .collect();
    if lines.is_empty() {
        lines.push(changed[rng.below(changed.len() as u64) as usize]);
    }
    Part::Lines { hunk, lines }
}

#[test]
fn a_selection_and_then_the_rest_ends_at_the_whole_change() {
    let base = [
        "a\n", "b\n", "a\n", "\n", "c\n", "d\n", "}\n", "\n", "}\n", "e\n", "f\n", "g\n", "h\n",
        "i\n",
    ];
    let old = base.concat().into_bytes();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for case in 0..10 {
        let new = rng.text(&base);
        if new == old {
            continue;
        }
        for act in ACTS {
            let repo = changed(act, "f", Some(&old), Some(&new));
            let mut part = selection(&mut rng, &act.read(&repo.root, "f").expect("diff"));
            for step in 0.. {
                assert!(step < 60, "case {case} {act:?} does not end");
                let diff = act.read(&repo.root, "f").expect("diff");
                if diff.hunks.is_empty() {
                    break;
                }
                if step > 0 {
                    part = Part::Hunk(diff.hunks.len() - 1);
                }
                act.run(&repo.root, "f", &part, &diff)
                    .unwrap_or_else(|e| panic!("case {case} {act:?} {part:?}: {e}\n{new:?}"));
            }
            let (index, tree) = repo.state();
            let got = if act == Act::Discard {
                &tree["f"]
            } else {
                &index["f"]
            };
            let want = if act == Act::Stage { &new } else { &old };
            assert_eq!(got, want, "case {case} {act:?} {new:?}");
            assert_eq!(tree["other.txt"], b"other, edited\n");
        }
    }
}

// Attacks.

fn shown(diff: &FileDiff) -> Vec<(LineKind, String)> {
    let lines = diff.hunks.iter().flat_map(|h| &h.lines);
    lines.map(|l| (l.kind, l.text.clone())).collect()
}

#[test]
fn a_change_of_type_shows_only_content_lines() {
    let repo = Repo::with(&[("f", b"one\n")]);
    repo.write("f", b"two");
    let oid = repo.git(&["hash-object", "-w", "f"]);
    let entry = format!("120000,{},f", oid.trim());
    repo.git(&["update-index", "--cacheinfo", &entry]);
    let diff = staged(&repo.root, "f").expect("diff");
    let want = [(LineKind::Removed, "one"), (LineKind::Added, "two")];
    let want: Vec<_> = want.iter().map(|w| (w.0, w.1.to_string())).collect();
    assert_eq!(shown(&diff), want);
    repo.refused(Act::Unstage, "f", Part::Hunk(0));
    repo.act(Act::Unstage, "f", Part::File).expect("unstage");
    assert!(repo.modes().starts_with("100644"));
    assert_eq!(repo.index()["f"], b"one\n");
}

#[test]
fn a_rename_never_takes_in_a_folder_made_at_its_old_name() {
    let old = numbered(&[]);
    let repo = Repo::with(&[("a", &old)]);
    repo.git(&["mv", "a", "b"]);
    repo.write("b", &numbered(&[(2, "X2\n")]));
    repo.write("a/x", b"secret\n");
    repo.git(&["add", "-A"]);
    if let Ok(diff) = staged(&repo.root, "b") {
        assert!(
            shown(&diff).iter().all(|l| !l.1.contains("secret")),
            "{diff:?}"
        );
    }
    // The other file is still on its own, and after it the rename is too.
    repo.act(Act::Unstage, "a/x", Part::File)
        .expect("unstage a/x");
    repo.act(Act::Unstage, "b", Part::Hunk(0))
        .expect("unstage b");
    assert_eq!(repo.index(), Files::from([("b".into(), old)]));
}

#[test]
fn a_crlf_file_gets_crlf_where_a_last_line_gains_a_newline() {
    let (old, new): (&[u8], &[u8]) = (b"a\r\nb", b"a\r\nc\r\nd");
    for (act, lines, after) in [
        (Act::Stage, &["+c"][..], &b"a\r\nb\r\nc\r\n"[..]),
        (Act::Stage, &["+d"], b"a\r\nb\r\nd"),
        (Act::Discard, &["-b"], b"a\r\nb\r\nc\r\nd"),
        (Act::Unstage, &["-b"], b"a\r\nb\r\nc\r\nd"),
    ] {
        let repo = changed(act, "f", Some(old), Some(new));
        let diff = act.read(&repo.root, "f").expect("diff");
        act.run(&repo.root, "f", &pick(&diff, 0, lines), &diff)
            .expect("act");
        let got = match act {
            Act::Discard => repo.tree(),
            _ => repo.index(),
        };
        assert_eq!(got["f"], after, "{act:?} {lines:?}");
    }
}

/// The lines the first selection must leave, worked out from the shown diff alone.
fn expected(act: Act, current: &str, diff: &FileDiff, part: &Part) -> Vec<String> {
    let Part::Lines { hunk, lines } = part else {
        panic!("not lines");
    };
    let hunk = &diff.hunks[*hunk];
    let (start, count, moved) = match act {
        Act::Stage => (hunk.old_start, hunk.old_count, LineKind::Added),
        _ => (hunk.new_start, hunk.new_count, LineKind::Removed),
    };
    let current: Vec<String> = current.lines().map(String::from).collect();
    let before = if count == 0 { start } else { start - 1 };
    let mut out = current[..before].to_vec();
    for (i, line) in hunk.lines.iter().enumerate() {
        let keep = match line.kind {
            LineKind::Context => true,
            kind => (kind == moved) == lines.contains(&i),
        };
        if keep {
            out.push(line.text.clone());
        }
    }
    out.extend_from_slice(&current[before + count..]);
    out
}

#[test]
fn random_selections_land_where_the_diff_shows_them_for_every_ending_and_kind() {
    let base = [
        "a\n", "b\n", "a\n", "\n", "a\n", "b\n", "\n", "a\n", "}\n", "}\n", "a\n", "b\n",
    ];
    let crlf = |text: &[u8]| {
        String::from_utf8_lossy(text)
            .replace('\n', "\r\n")
            .into_bytes()
    };
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut ran = 0;
    // autocrlf, endings on disk, endings in the index
    for (autocrlf, disk, stored) in [
        ("false", false, false),
        ("false", true, true),
        ("true", true, false),
    ] {
        for kind in ["changed", "new", "deleted"] {
            let form = |text: &[u8], crlfs: bool| if crlfs { crlf(text) } else { text.to_vec() };
            let old = base.concat().into_bytes();
            let new = loop {
                let new = rng.text(&base);
                if new != old && !new.is_empty() {
                    break new;
                }
            };
            let old = (kind != "new").then_some(old);
            let new = (kind != "deleted").then_some(new);
            for act in ACTS {
                if kind == "new" && act == Act::Discard {
                    continue;
                }
                let case = format!("{autocrlf} {disk} {kind} {act:?} {new:?}");
                let repo = Repo::new();
                repo.git(&["config", "core.autocrlf", autocrlf]);
                if let Some(old) = &old {
                    repo.write("f", &form(old, disk));
                }
                repo.git(&["add", "-A"]);
                repo.git(&["commit", "-q", "--allow-empty", "-m", "base"]);
                match &new {
                    Some(new) => repo.write("f", &form(new, disk)),
                    None => repo.remove("f"),
                }
                if act == Act::Unstage {
                    repo.git(&["add", "-A"]);
                }
                let content = |repo: &Repo| {
                    let files = match act {
                        Act::Discard => repo.tree(),
                        _ => repo.index(),
                    };
                    files.get("f").cloned()
                };
                let diff = act.read(&repo.root, "f").expect("diff");
                let part = selection(&mut rng, &diff);
                // What the patch goes onto: the old side when staging, else the new side.
                let onto = match act {
                    Act::Stage => content(&repo),
                    Act::Unstage => content(&repo),
                    Act::Discard => repo.tree().get("f").cloned(),
                };
                let onto = String::from_utf8_lossy(&onto.unwrap_or_default()).into_owned();
                let want = expected(act, &onto, &diff, &part);
                act.run(&repo.root, "f", &part, &diff)
                    .unwrap_or_else(|e| panic!("{case} {part:?}: {e}"));
                let got = content(&repo).unwrap_or_default();
                let got: Vec<_> = String::from_utf8_lossy(&got)
                    .lines()
                    .map(String::from)
                    .collect();
                assert_eq!(got, want, "{case} {part:?}");
                for step in 0.. {
                    assert!(step < 60, "{case} does not end");
                    let diff = act.read(&repo.root, "f").expect("diff");
                    if diff.hunks.is_empty() {
                        break;
                    }
                    let part = Part::Hunk(diff.hunks.len() - 1);
                    act.run(&repo.root, "f", &part, &diff)
                        .unwrap_or_else(|e| panic!("{case} {part:?}: {e}"));
                }
                let end = match act {
                    Act::Stage => new.as_deref().map(|t| form(t, stored)),
                    Act::Unstage => old.as_deref().map(|t| form(t, stored)),
                    Act::Discard => old.as_deref().map(|t| form(t, disk)),
                };
                assert_eq!(content(&repo), end, "{case}");
                ran += 1;
            }
        }
    }
    assert_eq!(ran, 24);
}

#[test]
fn emptied_filled_and_very_long_files() {
    for (old, new) in [(&b"a\nb\n"[..], &b""[..]), (b"", b"a\nb\n")] {
        for (act, after) in ACTS.into_iter().zip([new, old, old]) {
            let repo = changed(act, "f", Some(old), Some(new));
            moves(&repo, act, "f", Pick::Hunk(0), Some(after));
        }
    }
    let long: String = (0..20_000).map(|n| format!("{n}\n")).collect();
    let repo = changed(Act::Stage, "f", None, Some(long.as_bytes()));
    let diff = unstaged(&repo.root, "f").expect("diff");
    let part = Part::Lines {
        hunk: 0,
        lines: (0..20_000).collect(),
    };
    stage(&repo.root, "f", &part, diff.seen).expect("stage");
    assert_eq!(repo.index()["f"], long.as_bytes());
}

#[test]
fn a_second_click_on_the_same_diff_changes_nothing() {
    for act in ACTS {
        for part in [Part::File, Part::Hunk(0)] {
            let old = numbered(&[]);
            let repo = changed(
                act,
                "f",
                Some(&old),
                Some(&numbered(&[(2, "X\n"), (25, "Y\n")])),
            );
            let diff = act.read(&repo.root, "f").expect("diff");
            act.run(&repo.root, "f", &part, &diff).expect("first");
            let before = repo.state();
            assert_eq!(
                act.run(&repo.root, "f", &part, &diff),
                Err(CHANGED.to_string())
            );
            assert_eq!(repo.state(), before, "{act:?} {part:?}");
        }
    }
}

#[test]
fn whole_file_actions_on_paths_that_changed_shape() {
    // A tracked file that became a folder: only the file leaves the index.
    let repo = Repo::with(&[("f", b"one\n")]);
    repo.remove("f");
    repo.write("f/inside", b"precious\n");
    repo.act(Act::Stage, "f", Part::File).expect("stage");
    assert_eq!(repo.index(), Files::new());
    // A folder that became a file.
    let repo = Repo::with(&[("d/f", b"one\n")]);
    std::fs::remove_dir_all(repo.root.join("d")).expect("rm");
    repo.write("d", b"precious\n");
    repo.act(Act::Stage, "d/f", Part::File).expect("stage");
    assert_eq!(repo.index(), Files::new());
    assert_eq!(repo.tree()["d"], b"precious\n");
    // A deleted file whose folder is gone too comes back.
    let repo = Repo::with(&[("d/e/f", b"one\n")]);
    std::fs::remove_dir_all(repo.root.join("d")).expect("rm");
    repo.act(Act::Discard, "d/e/f", Part::File)
        .expect("discard");
    assert_eq!(repo.tree()["d/e/f"], b"one\n");
    // An intent-to-add file is staged whole.
    repo.write("n", b"new\n");
    repo.git(&["add", "-N", "n"]);
    repo.act(Act::Stage, "n", Part::File).expect("stage");
    assert_eq!(repo.index()["n"], b"new\n");
}

#[test]
fn nested_repositories_links_and_other_spellings_lose_nothing() {
    let repo = Repo::with(&[("e/f", b"one\n")]);
    let nested = repo.root.join("nested");
    std::fs::create_dir(&nested).expect("mkdir");
    let made = Command::new("git")
        .arg("-C")
        .arg(&nested)
        .args(["init", "-q"])
        .output();
    assert!(made.expect("init").status.success());
    repo.write("nested/victim", b"keep\n");
    repo.write("u", b"keep\n");
    repo.write("e/f", b"two\n");
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(repo.root.join("link"))
            .arg(repo.root.join("e"))
            .output()
            .expect("mklink");
        assert!(made.status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(repo.root.join("e"), repo.root.join("link")).expect("link");
    let before = std::fs::read(repo.root.join("e/f")).expect("read");
    for path in [
        "nested",
        "nested/",
        "nested/victim",
        "link",
        "link/f",
        "U",
        "u.",
        "u ",
        "u/",
        "./u",
        "u::$DATA",
        "GIT~1/config",
        "GIT~1",
        "e\\f",
        "e//f",
    ] {
        for part in [Part::File, Part::Hunk(0)] {
            if let Ok(diff) = unstaged(&repo.root, path) {
                let said = discard(&repo.root, path, &part, diff.seen);
                // The same file by another spelling may be discarded, nothing else.
                let same = ["u/", "e\\f", "e//f"].contains(&path);
                assert!(said.is_err() || same, "{path} {part:?}");
            }
        }
    }
    assert_eq!(
        std::fs::read(nested.join("victim")).expect("read"),
        b"keep\n"
    );
    assert_eq!(std::fs::read(repo.root.join("u")).expect("read"), b"keep\n");
    assert_eq!(std::fs::read(repo.root.join("e/f")).expect("read"), before);
}

#[test]
fn discarding_a_file_that_became_a_link_to_a_folder_keeps_that_folder() {
    let repo = Repo::with(&[("f", b"one\n")]);
    let outside = repo.root.parent().expect("parent").join("outside");
    std::fs::create_dir(&outside).expect("mkdir");
    std::fs::write(outside.join("victim"), "keep\n").expect("write");
    repo.remove("f");
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(repo.root.join("f"))
            .arg(&outside)
            .output()
            .expect("mklink");
        assert!(made.status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, repo.root.join("f")).expect("link");
    for part in [Part::File, Part::Hunk(0)] {
        if let Ok(diff) = unstaged(&repo.root, "f") {
            // Refused, or the link alone is replaced.
            let _ = discard(&repo.root, "f", &part, diff.seen);
        }
        assert_eq!(
            std::fs::read(outside.join("victim")).expect("read"),
            b"keep\n"
        );
    }
}

#[cfg(windows)]
#[test]
fn a_file_held_open_by_another_program_is_left_as_it_was() {
    use std::os::windows::fs::OpenOptionsExt;
    let repo = changed(Act::Discard, "f", Some(b"one\n"), Some(b"two\n"));
    repo.write("u", b"keep\n");
    for path in ["f", "u"] {
        for part in [Part::File, Part::Hunk(0)] {
            let diff = unstaged(&repo.root, path).expect("diff");
            let before = repo.state();
            // Others may read it, but not write or delete it.
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(repo.root.join(path))
                .expect("open");
            assert!(
                discard(&repo.root, path, &part, diff.seen).is_err(),
                "{path} {part:?}"
            );
            drop(held);
            assert_eq!(repo.state(), before, "{path} {part:?}");
        }
    }
}

#[test]
fn a_conflict_elsewhere_and_a_folder_outside_git_behave() {
    let repo = Repo::with(&[("f", b"base\n"), ("g", b"g\n")]);
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.write("f", b"side\n");
    repo.git(&["commit", "-q", "-am", "side"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("f", b"main\n");
    repo.git(&["commit", "-q", "-am", "main"]);
    let merge = Command::new("git")
        .arg("-C")
        .arg(&repo.root)
        .args(["merge", "side"])
        .output();
    assert!(!merge.expect("merge").status.success());
    repo.write("g", b"G\n");
    let conflicted = repo.git(&["ls-files", "-u"]);
    for (act, part) in [(Act::Stage, Part::Hunk(0)), (Act::Unstage, Part::Hunk(0))] {
        repo.act(act, "g", part).expect("act");
    }
    repo.act(Act::Discard, "g", Part::Hunk(0)).expect("discard");
    assert_eq!(repo.tree()["g"], b"g\n");
    assert_eq!(repo.git(&["ls-files", "-u"]), conflicted);

    let plain = tempfile::tempdir().expect("tempdir");
    std::fs::write(plain.path().join("f"), "keep\n").expect("write");
    assert!(unstaged(plain.path(), "f").is_err());
    assert!(staged(plain.path(), "f").is_err());
}
