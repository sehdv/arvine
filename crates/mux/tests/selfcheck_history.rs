use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use arvine_mux::git::FileDiffStat;
use arvine_mux::history::{commit_changes, recent_commits, CommitChanges};

/// Git in \`cwd\`, fed \`input\`; its output without the last newline.
fn git_in(cwd: &Path, args: &[&str], input: &[u8]) -> String {
    let mut child = Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.protectNTFS=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", "@1000000000 +0000")
        .env("GIT_COMMITTER_DATE", "@1100000000 +0000")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git");
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string()
}

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Repo(tempfile::tempdir().unwrap());
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
    fn git(&self, args: &[&str]) -> String {
        git_in(self.path(), args, b"")
    }
    fn blob(&self, bytes: &[u8]) -> String {
        git_in(self.path(), &["hash-object", "-w", "--stdin"], bytes)
    }
    /// Only the index is used, so any name works on any system.
    fn put(&self, name: &str, bytes: &[u8]) {
        let info = format!("100644,{},{name}", self.blob(bytes));
        self.git(&["update-index", "--add", "--cacheinfo", &info]);
    }
    fn remove(&self, name: &str) {
        self.git(&["update-index", "--force-remove", name]);
    }
    fn commit(&self, message: &str) -> String {
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }
    fn changes(&self, id: &str) -> CommitChanges {
        commit_changes(self.path(), id).unwrap()
    }
    /// A commit written byte for byte, made HEAD.
    fn raw(&self, author: &[u8], headers: &str, message: &[u8]) -> String {
        let tree = self.git(&["write-tree"]);
        let mut text = format!("tree {tree}\nauthor ").into_bytes();
        text.extend(author);
        text.extend(b" <a@b> 5 +0000\ncommitter c <c@d> 7 +0000\n");
        text.extend(headers.as_bytes());
        text.push(b'\n');
        text.extend(message);
        let args = ["hash-object", "-t", "commit", "-w", "--stdin"];
        let id = git_in(self.path(), &args, &text);
        self.git(&["update-ref", "HEAD", &id]);
        id
    }
}

fn subjects(cwd: &Path, limit: usize) -> Vec<String> {
    let commits = recent_commits(cwd, limit).unwrap();
    commits.into_iter().map(|c| c.subject).collect()
}

fn stats(changes: &CommitChanges) -> Vec<(&str, usize, usize)> {
    let of = |f: &FileDiffStat| (f.insertions, f.deletions);
    let files = changes.files.iter();
    files.map(|f| (f.path.as_str(), of(f).0, of(f).1)).collect()
}

fn diff(changes: &CommitChanges) -> &str {
    changes.diff.as_deref().unwrap()
}

fn url(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    format!("file:///{}", path.trim_start_matches('/'))
}

/// A root, a commit on a side branch, one on main, and their merge.
fn merged() -> (Repo, [String; 4]) {
    let repo = Repo::new();
    repo.put("a", b"one\n");
    let root = repo.commit("root\n\nbody one\n\nbody two");
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.put("s", b"side\n");
    let side = repo.commit("on side");
    repo.git(&["checkout", "-q", "-f", "main"]);
    repo.put("m", b"main\n");
    let main = repo.commit("on main");
    repo.git(&["merge", "-q", "--no-ff", "-m", "the merge", "side"]);
    let merge = repo.git(&["rev-parse", "HEAD"]);
    (repo, [root, side, main, merge])
}

#[test]
fn list_gives_every_field_of_a_merge_history() {
    let (repo, ids) = merged();
    let [root, _, _, merge] = &ids;
    let got = recent_commits(repo.path(), 10).unwrap();
    assert_eq!(got.len(), 4);
    assert_eq!((&got[0].id, got[0].subject.as_str()), (merge, "the merge"));
    assert_eq!((&got[3].id, got[3].subject.as_str()), (root, "root"));
    for commit in &got {
        assert!(commit.id.starts_with(&commit.short_id) && commit.short_id.len() >= 4);
        assert!(commit.short_id.len() < 40);
        assert_eq!((commit.author.as_str(), commit.time), ("t", 1_100_000_000));
        assert_eq!(commit.merge, commit.id == *merge);
    }
}

#[test]
fn list_honours_the_limit_over_300_commits() {
    let repo = Repo::new();
    let mut stream = String::new();
    for n in 1..=300 {
        let message = format!("commit {n}");
        stream += &format!(
            "commit refs/heads/main\ncommitter t <t@t> {n} +0000\ndata {}\n{message}\n",
            message.len()
        );
    }
    git_in(repo.path(), &["fast-import", "--quiet"], stream.as_bytes());
    for (limit, count) in [(0, 0), (1, 1), (3, 3), (300, 300), (usize::MAX, 300)] {
        let got = recent_commits(repo.path(), limit).unwrap();
        assert_eq!(got.len(), count, "{limit}");
        for (i, commit) in got.iter().enumerate() {
            assert_eq!(commit.subject, format!("commit {}", 300 - i));
            assert_eq!(commit.time, 300 - i as i64);
        }
    }
}

#[test]
fn list_works_detached_linked_shallow_and_from_a_subfolder() {
    let (repo, [_, _, main, _]) = merged();
    let other = tempfile::tempdir().unwrap();
    let linked = other.path().join("linked");
    let shallow = other.path().join("shallow");
    let at = |p: &PathBuf| p.to_string_lossy().into_owned();
    repo.git(&["worktree", "add", "-q", "-b", "w", &at(&linked), &main]);
    assert_eq!(subjects(&linked, 9), ["on main", "root"]);
    let source = url(repo.path());
    repo.git(&["clone", "-q", "--depth", "1", &source, &at(&shallow)]);
    assert_eq!(subjects(&shallow, 9), ["the merge"]);
    let only = &recent_commits(&shallow, 9).unwrap()[0];
    assert!(!only.merge);
    // The boundary of a shallow history is compared with nothing.
    let changes = commit_changes(&shallow, &only.id).unwrap();
    assert_eq!(stats(&changes), [("a", 1, 0), ("m", 1, 0), ("s", 1, 0)]);
    let sub = repo.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    repo.git(&["checkout", "-q", "-f", "--detach", &main]);
    assert_eq!(subjects(&sub, 9), ["on main", "root"]);
}

#[test]
fn list_tells_empty_missing_and_broken_apart() {
    let repo = Repo::new();
    assert_eq!(recent_commits(repo.path(), 9), Ok(Vec::new()));
    let plain = tempfile::tempdir().unwrap();
    let id = "1".repeat(40);
    for folder in [plain.path().to_path_buf(), plain.path().join("gone")] {
        for error in [
            recent_commits(&folder, 9).unwrap_err(),
            commit_changes(&folder, &id).unwrap_err(),
        ] {
            assert!(error.starts_with("fatal:"), "{error}");
            assert!(!error.contains('\n'), "{error}");
        }
    }
    let head = repo.path().join(".git/refs/heads/main");
    std::fs::write(head, format!("{id}\n")).unwrap();
    assert!(recent_commits(repo.path(), 9).is_err());
}

#[test]
fn list_and_message_keep_any_subject_and_author_whole() {
    let repo = Repo::new();
    type Case<'a> = (&'a [u8], &'a str, &'a [u8], &'a str, &'a str);
    let cases: [Case; 6] = [
        (b"a", "", b"", "a", ""),
        (b"a", "", b"\"q\" %x00 %s\ttab\n", "a", "\"q\" %x00 %s\ttab"),
        (
            "Zo\u{eb} O'x".as_bytes(),
            "",
            "\u{2603} --x\n".as_bytes(),
            "Zo\u{eb} O'x",
            "\u{2603} --x",
        ),
        (
            b"b\xff",
            "",
            b"bad \xfe byte\n",
            "b\u{fffd}",
            "bad \u{fffd} byte",
        ),
        (
            b"Jos\xe9",
            "encoding ISO-8859-1\n",
            b"caf\xe9\n",
            "Jos\u{e9}",
            "caf\u{e9}",
        ),
        (b"a", "", b"two\nlines\n\nbody\n", "a", "two lines"),
    ];
    for (author, headers, message, name, subject) in cases {
        let id = repo.raw(author, headers, message);
        let got = &recent_commits(repo.path(), 1).unwrap()[0];
        assert_eq!((&got.id, got.time, got.merge), (&id, 7, false));
        assert_eq!((got.author.as_str(), got.subject.as_str()), (name, subject));
        let full = repo.changes(&id).message;
        if headers.is_empty() {
            assert_eq!(full, String::from_utf8_lossy(message));
        } else {
            assert_eq!(full, "caf\u{e9}\n");
        }
    }
}

#[test]
fn changes_of_added_edited_renamed_deleted_mode_and_binary_files() {
    let repo = Repo::new();
    let long: String = (0..30).map(|n| format!("line {n}\n")).collect();
    repo.put("edit", long.as_bytes());
    repo.put("old", b"moved 1\nmoved 2\nmoved 3\n");
    repo.put("gone", b"x\ny\n");
    repo.put("run", b"#!/bin/sh\n");
    let root = repo.commit("first");
    let changes = repo.changes(&root);
    assert_eq!(changes.message, "first\n");
    assert_eq!(
        stats(&changes),
        [
            ("edit", 30, 0),
            ("gone", 2, 0),
            ("old", 3, 0),
            ("run", 1, 0)
        ]
    );
    assert!(diff(&changes).contains("--- /dev/null\n+++ b/gone\n@@ -0,0 +1,2 @@\n+x\n+y\n"));

    repo.put("edit", long.replace("line 15\n", "changed\n\n").as_bytes());
    repo.remove("old");
    repo.put("new", b"moved 1\nmoved 2\nmoved 3\n");
    repo.remove("gone");
    let run = repo.blob(b"#!/bin/sh\n");
    repo.git(&["update-index", "--cacheinfo", &format!("100755,{run},run")]);
    repo.put("bin", b"\0\x01\x02");
    let second = repo.commit("second");
    let changes = repo.changes(&second);
    assert_eq!(
        stats(&changes),
        [
            ("bin", 0, 0),
            ("edit", 2, 1),
            ("gone", 0, 2),
            ("new", 0, 0),
            ("run", 0, 0)
        ]
    );
    let text = diff(&changes);
    for part in [
        "Binary files /dev/null and b/bin differ\n",
        "diff --git a/edit b/edit\n",
        "@@ -13,7 +13,8 @@",
        " line 14\n-line 15\n+changed\n+\n line 16\n",
        "--- a/gone\n+++ /dev/null\n",
        "rename from old\nrename to new\n",
        "diff --git a/run b/run\nold mode 100644\nnew mode 100755\n",
    ] {
        assert!(text.contains(part), "{part:?} in {text}");
    }
    assert!(!text.contains('\u{1b}') && text.ends_with('\n'));
}

#[test]
fn changes_of_a_merge_are_against_its_first_parent() {
    let (repo, [root, _, _, merge]) = merged();
    let changes = repo.changes(&merge);
    assert_eq!(stats(&changes), [("s", 1, 0)]);
    assert!(diff(&changes).starts_with("diff --git a/s b/s\n"));
    assert_eq!(changes.message, "the merge\n");
    assert_eq!(
        repo.changes(&root).message,
        "root\n\nbody one\n\nbody two\n"
    );
    let upper = repo.changes(&merge.to_uppercase());
    assert_eq!(upper, changes);
    let empty = repo.commit("nothing");
    let changes = repo.changes(&empty);
    assert_eq!((changes.files.len(), diff(&changes)), (0, ""));
}

#[test]
fn changes_keep_odd_file_names() {
    let repo = Repo::new();
    let names = [
        "a b",
        "q\"uote",
        "t\tab",
        "\u{fc}ml\u{e4}ut \u{2603}",
        "-x",
        "x b/y",
    ];
    for name in names {
        repo.put(name, b"1\n");
    }
    let id = repo.commit("odd");
    let changes = repo.changes(&id);
    let mut got: Vec<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
    let mut want = names;
    got.sort_unstable();
    want.sort_unstable();
    assert_eq!(got, want);
    let text = diff(&changes);
    assert!(text.contains("+++ b/\u{fc}ml\u{e4}ut \u{2603}"), "{text}");
    assert_eq!(text.matches("diff --git ").count(), names.len());
}

#[test]
fn changes_over_two_mib_still_list_every_file() {
    let repo = Repo::new();
    let line = format!("{}\n", "x".repeat(99));
    for (name, lines) in [("big", 22_000), ("huge", 90_000), ("small", 1)] {
        repo.put(name, line.repeat(lines).as_bytes());
    }
    let id = repo.commit("large");
    let changes = repo.changes(&id);
    assert_eq!(
        stats(&changes),
        [("big", 22_000, 0), ("huge", 90_000, 0), ("small", 1, 0)]
    );
    assert_eq!(
        changes.diff,
        Err("Diff too large to preview (over 2 MiB)".to_string())
    );
}

#[test]
fn list_over_the_output_cap_is_an_error() {
    let repo = Repo::new();
    repo.raw(b"a", "", "s".repeat(9 * 1024 * 1024).as_bytes());
    assert!(recent_commits(repo.path(), 1).is_err());
    let id = repo.git(&["rev-parse", "HEAD"]);
    assert!(commit_changes(repo.path(), &id).is_err());
}

#[test]
fn bad_ids_are_refused_and_write_nothing() {
    let repo = Repo::new();
    repo.put("a", b"1\n");
    let id = repo.commit("one");
    repo.git(&["tag", "-a", "-m", "t", "v1"]);
    let named = "a".repeat(40);
    repo.git(&["update-ref", &format!("refs/heads/{named}"), &id]);
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let blob = repo.git(&["rev-parse", "HEAD:a"]);
    let tag = repo.git(&["rev-parse", "v1"]);
    let out = repo.path().join("out");
    let option = format!("--output={}", out.display());
    let malformed = [
        String::new(),
        id[..7].to_string(),
        id[..39].to_string(),
        format!("{id}0"),
        "0".repeat(63),
        "0".repeat(65),
        "g".repeat(40),
        "HEAD".into(),
        "main".into(),
        option,
        format!("--output={}", "a".repeat(31)),
        format!("{id}..{id}"),
        format!("^{}", &id[1..]),
        format!("{id}\n"),
        "\u{e9}".repeat(20),
    ];
    // Refused before git runs: a folder without a repository gets the same answer.
    let outside = tempfile::tempdir().unwrap();
    for bad in &malformed {
        let got = commit_changes(repo.path(), bad);
        assert!(got.is_err(), "{bad:?}");
        assert_eq!(commit_changes(outside.path(), bad), got, "{bad:?}");
    }
    // Well formed, and not the name of a commit.
    for bad in ["0".repeat(40), "0".repeat(64), named, tree, blob, tag] {
        assert!(commit_changes(repo.path(), &bad).is_err(), "{bad:?}");
    }
    assert!(!out.exists());
}

fn snapshot(dir: &Path, into: &mut Vec<(PathBuf, SystemTime, Vec<u8>)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let changed = entry.metadata().unwrap().modified().unwrap();
        if path.is_dir() {
            // NTFS reports a folder's time late, so only its presence counts.
            into.push((path.clone(), SystemTime::UNIX_EPOCH, Vec::new()));
            snapshot(&path, into);
        } else {
            let bytes = std::fs::read(&path).unwrap();
            into.push((path, changed, bytes));
        }
    }
    into.sort();
}

#[test]
fn never_writes_to_the_repository_or_fetches() {
    let (repo, [_, _, _, merge]) = merged();
    let other = tempfile::tempdir().unwrap();
    let partial = other.path().join("partial");
    repo.git(&["config", "uploadpack.allowFilter", "true"]);
    let (source, to) = (url(repo.path()), partial.to_string_lossy().into_owned());
    let clone = ["clone", "-q", "--no-checkout", "--filter=blob:none"];
    repo.git(&[&clone[..], &[&source, &to]].concat());
    // A stale index, which \`git status\` would rewrite.
    std::fs::write(repo.path().join("a"), "one\n").unwrap();
    for (folder, readable) in [(repo.path(), true), (partial.as_path(), false)] {
        let mut before = Vec::new();
        snapshot(folder, &mut before);
        assert_eq!(recent_commits(folder, 9).unwrap().len(), 4);
        assert_eq!(commit_changes(folder, &merge).is_ok(), readable);
        let mut after = Vec::new();
        snapshot(folder, &mut after);
        let names = |s: &[(PathBuf, SystemTime, Vec<u8>)]| {
            let of = s
                .iter()
                .filter(|e| !before.contains(e) || !after.contains(e));
            of.map(|e| e.0.clone()).collect::<Vec<_>>()
        };
        assert!(before == after, "{:?} {:?}", names(&before), names(&after));
    }
}

/// A tree built byte for byte, so that no name is out of reach, made a commit on HEAD.
fn commit_tree_of(repo: &Repo, entries: &[(&str, &[u8], String)]) -> String {
    let mut listing = Vec::new();
    for (mode, name, id) in entries {
        let kind = if *mode == "160000" { "commit" } else { "blob" };
        listing.extend(format!("{mode} {kind} {id}\t").into_bytes());
        listing.extend(*name);
        listing.push(0);
    }
    let tree = git_in(repo.path(), &["mktree", "-z", "--missing"], &listing);
    let head = std::fs::read(repo.path().join(".git/refs/heads/main")).ok();
    let mut args = vec!["commit-tree", "-m", "m", &tree];
    if head.is_some() {
        args.extend(["-p", "HEAD"]);
    }
    let id = repo.git(&args);
    repo.git(&["update-ref", "HEAD", &id]);
    id
}

#[test]
fn many_subjects_and_endings_come_through_whole() {
    let long = "long ".repeat(2000) + "end";
    let fragments = [
        "x",
        "%",
        "%H%x00%s",
        "\"",
        "'",
        "\\",
        "\\0",
        "--all",
        "a..b",
        "\u{1}\u{2}\u{1f}\u{7f}",
        "a\rb",
        "a\tb",
        "\u{1b}[31mred",
        "\u{feff}bom",
        "\u{202e}rtl",
        "\u{1f600}",
        "a  b",
        "fatal: no",
        long.as_str(),
    ];
    let endings = [
        "",
        "\n",
        "\n\nbody\n",
        "\r\n\r\nbody\r\n",
        "\n\n\n\nlate\n\n",
    ];
    let repo = Repo::new();
    let mut ran = 0;
    for subject in fragments {
        for ending in endings {
            let message = format!("{subject}{ending}");
            let id = repo.raw(subject.replace('\r', "").as_bytes(), "", message.as_bytes());
            let got = recent_commits(repo.path(), 1).unwrap();
            assert_eq!(got[0].subject, subject, "{message:?}");
            assert_eq!(got[0].author, subject.replace('\r', ""), "{message:?}");
            assert_eq!(repo.changes(&id).message, message, "{message:?}");
            ran += 1;
        }
    }
    assert_eq!(ran, 95);
}

#[test]
fn list_survives_broken_author_and_date_lines() {
    let idents = [
        "a <a@b> 5 +0000",
        "a <a@b>",
        "a <a@b> nonsense",
        "a <a@b> -5 +0000",
        "a <a@b> 99999999999999999999999 +0000",
        "a <a@b> 5 +999999",
        "no email 5 +0000",
        "<> 5 +0000",
        "",
    ];
    let repo = Repo::new();
    let tree = repo.git(&["write-tree"]);
    for (i, ident) in idents.iter().enumerate() {
        let text = format!("tree {tree}\nauthor {ident}\ncommitter {ident}\n\ns{i}\n");
        let args = [
            "hash-object",
            "--literally",
            "-t",
            "commit",
            "-w",
            "--stdin",
        ];
        let id = git_in(repo.path(), &args, text.as_bytes());
        repo.git(&["update-ref", "HEAD", &id]);
        let got = recent_commits(repo.path(), 1);
        let got = got.unwrap_or_else(|e| panic!("{ident:?}: {e}"));
        assert_eq!(got[0].subject, format!("s{i}"), "{ident:?}");
        let said = repo.git(&[
            "log",
            "-1",
            "--no-show-signature",
            "--encoding=UTF-8",
            "--format=%ct",
        ]);
        assert_eq!(got[0].time, said.parse().unwrap_or(0), "{ident:?}");
        assert_eq!(repo.changes(&id).message, format!("s{i}\n"), "{ident:?}");
    }
}

#[test]
fn list_of_a_broken_head_is_an_error_and_an_unborn_one_is_empty() {
    let (repo, _) = merged();
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let blob = repo.git(&["rev-parse", "HEAD:a"]);
    let head = repo.path().join(".git/refs/heads/main");
    let good = std::fs::read_to_string(&head).unwrap();
    let mut wrong = Vec::new();
    for broken in [
        "garbage\n".to_string(),
        String::new(),
        good[..20].to_string(),
        format!("{}\n", "2".repeat(40)),
        format!("{tree}\n"),
        format!("{blob}\n"),
    ] {
        std::fs::write(&head, &broken).unwrap();
        let got = recent_commits(repo.path(), 9);
        if got.is_ok() {
            wrong.push((broken, got));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    std::fs::write(&head, &good).unwrap();
    // A packed branch has no file of its own.
    repo.git(&["pack-refs", "--all"]);
    let packed = repo.path().join(".git/packed-refs");
    let refs = std::fs::read_to_string(&packed).unwrap();
    std::fs::write(&packed, refs.replace(good.trim_end(), &"2".repeat(40))).unwrap();
    assert!(!head.exists());
    let got = recent_commits(repo.path(), 9);
    assert!(got.is_err(), "{got:?}");
    std::fs::write(&packed, refs).unwrap();
    repo.git(&["symbolic-ref", "HEAD", "refs/heads/unborn"]);
    assert_eq!(recent_commits(repo.path(), 9), Ok(Vec::new()));
}

#[test]
fn changes_keep_names_built_from_any_bytes() {
    let names: [&[u8]; 14] = [
        b" lead",
        b"trail ",
        b"new\nline",
        b"cr\rname",
        b"ta\tb",
        b"q\"u'o",
        b"back\\slash",
        b"a => b",
        b"{x => y}",
        b":colon",
        b"--stat",
        b"bad\xff",
        b"1\t2\tthree",
        b"\x01",
    ];
    let repo = Repo::new();
    let id = repo.blob(b"l1\nl2\nl3\n");
    let mut entries: Vec<_> = names.iter().map(|n| ("100644", *n, id.clone())).collect();
    let root = commit_tree_of(&repo, &entries);
    let lossy = |n: &[u8]| String::from_utf8_lossy(n).into_owned();
    let check = |id: &str, want: Vec<(String, usize, usize)>| {
        let changes = repo.changes(id);
        let mut got: Vec<_> = stats(&changes)
            .into_iter()
            .map(|(p, a, d)| (p.to_string(), a, d))
            .collect();
        got.sort();
        let mut want = want;
        want.sort();
        assert_eq!(got, want);
        assert_eq!(diff(&changes).matches("diff --git ").count(), want.len());
    };
    check(&root, names.iter().map(|n| (lossy(n), 3, 0)).collect());
    // Every file gets another name; each one is a rename of equal content.
    let renamed: Vec<Vec<u8>> = names
        .iter()
        .map(|n| [b"r\t\n".as_slice(), n].concat())
        .collect();
    for (entry, name) in entries.iter_mut().zip(&renamed) {
        entry.1 = name;
    }
    let second = commit_tree_of(&repo, &entries);
    check(&second, renamed.iter().map(|n| (lossy(n), 0, 0)).collect());
}

#[test]
fn changes_of_links_submodules_and_shifted_blocks() {
    let repo = Repo::new();
    let old = repo.blob(b"def a():\n    x\n\ndef c():\n    x\n");
    let new = repo.blob(b"def a():\n    x\n\ndef b():\n    x\n\ndef c():\n    x\n");
    let (one, two) = ("1".repeat(40), "2".repeat(40));
    let target = repo.blob(b"elsewhere");
    commit_tree_of(
        &repo,
        &[
            ("100644", b"f.py", old),
            ("100644", b"link", target.clone()),
            ("160000", b"sub", one),
        ],
    );
    let id = commit_tree_of(
        &repo,
        &[
            ("100644", b"f.py", new),
            ("120000", b"link", target),
            ("160000", b"sub", two.clone()),
        ],
    );
    let changes = repo.changes(&id);
    assert_eq!(
        stats(&changes),
        [("f.py", 3, 0), ("link", 0, 0), ("sub", 1, 1)]
    );
    let text = diff(&changes);
    assert!(text.contains("+def b():\n+    x\n+\n"), "{text}");
    assert!(
        text.contains(&format!("+Subproject commit {two}\n")),
        "{text}"
    );
    assert!(text.contains("deleted file mode 100644\n"), "{text}");
    assert!(text.contains("new file mode 120000\n"), "{text}");
}

#[test]
fn changes_follow_replacements_and_wider_merges() {
    let (repo, [root, side, main, merge]) = merged();
    repo.git(&["checkout", "-q", "-b", "third", &root]);
    repo.put("t", b"third\n");
    repo.commit("on third");
    repo.git(&["checkout", "-q", "-f", "main"]);
    repo.git(&[
        "merge", "-q", "--no-ff", "-s", "ours", "-m", "ours", "third",
    ]);
    let ours = repo.git(&["rev-parse", "HEAD"]);
    let changes = repo.changes(&ours);
    assert_eq!((changes.files.len(), diff(&changes)), (0, ""));
    assert!(recent_commits(repo.path(), 1).unwrap()[0].merge);

    let tree = repo.git(&["rev-parse", &format!("{merge}^{{tree}}")]);
    let parents = ["-p", &main, "-p", &side, "-p", &root];
    let args = [&["commit-tree", "-m", "octopus", &tree][..], &parents].concat();
    let octopus = repo.git(&args);
    assert_eq!(stats(&repo.changes(&octopus)), [("s", 1, 0)]);

    repo.git(&["replace", &merge, &side]);
    let got = repo.changes(&merge);
    assert_eq!(got.message, "on side\n");
    assert_eq!(stats(&got), [("s", 1, 0)]);
    repo.git(&["reset", "-q", "--hard", &merge]);
    let first = &recent_commits(repo.path(), 1).unwrap()[0];
    assert_eq!((&first.id, first.subject.as_str()), (&merge, "on side"));
    assert!(!first.merge);
}

#[test]
fn changes_work_in_sha256_bare_and_odd_folders() {
    let outer = tempfile::tempdir().unwrap();
    let folder = outer.path().join("r \u{e9} \u{2603} %s -x");
    std::fs::create_dir_all(folder.join("deep/er")).unwrap();
    git_in(&folder, &["init", "-q", "--object-format=sha256"], b"");
    std::fs::write(folder.join("a"), "1\n").unwrap();
    git_in(&folder, &["add", "a"], b"");
    git_in(&folder, &["commit", "-qm", "one"], b"");
    let bare = outer.path().join("bare");
    let to = bare.to_string_lossy().into_owned();
    git_in(&folder, &["clone", "-q", "--bare", ".", &to], b"");
    for at in [folder.join("deep/er"), folder.join(".git"), bare] {
        let got = &recent_commits(&at, 5).unwrap()[0];
        assert_eq!((got.id.len(), got.subject.as_str()), (64, "one"));
        let changes = commit_changes(&at, &got.id).unwrap();
        assert_eq!(stats(&changes), [("a", 1, 0)]);
        assert!(commit_changes(&at, &got.id[..40]).is_err());
    }
}

#[test]
fn changes_show_a_diff_of_exactly_two_mib_and_no_more() {
    const MAX: usize = 2 * 1024 * 1024;
    let repo = Repo::new();
    let one = |len: usize| {
        let id = repo.blob(("x".repeat(len) + "\n").as_bytes());
        commit_tree_of(&repo, &[("100644", b"f", id)]);
        repo.git(&["rev-parse", "HEAD"])
    };
    let root = one(1);
    let base = diff(&repo.changes(&root)).len() - 1;
    for (size, shown) in [(MAX - 1, true), (MAX, true), (MAX + 1, false)] {
        std::fs::remove_file(repo.path().join(".git/refs/heads/main")).unwrap();
        let changes = repo.changes(&one(size - base));
        assert_eq!(
            changes.diff.as_ref().ok().map(String::len),
            shown.then_some(size)
        );
        assert_eq!(changes.files.len(), 1);
    }
}

#[test]
fn list_of_exactly_the_cap_is_whole_and_one_more_byte_is_an_error() {
    const CAP: usize = 8 * 1024 * 1024;
    let repo = Repo::new();
    repo.raw(b"a", "", b"s");
    // What git prints for the one-byte subject, under the options the list pins.
    let printed = repo.git(&[
        "-c",
        "core.abbrev=auto",
        "log",
        "-z",
        "-n1",
        "--no-show-signature",
        "--no-decorate",
        "--encoding=UTF-8",
        "--format=%H%x00%h%x00%an%x00%ct%x00%P%x00%s",
    ]);
    let base = printed.len() - 1;
    for (len, whole) in [(CAP - base, true), (CAP - base + 1, false)] {
        repo.raw(b"a", "", "s".repeat(len).as_bytes());
        let got = recent_commits(repo.path(), 1);
        assert_eq!(got.ok().map(|c| c[0].subject.len()), whole.then_some(len));
    }
}

/// Runs the list and changes tests again under settings that reshape git's output.
#[test]
fn hostile_settings_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, text).unwrap();
        path.to_string_lossy().replace('\\', "/")
    };
    let attributes = file("attributes", "* diff=odd\nbin -diff\nedit -diff\n");
    let order = file("order", "run\nnew\n");
    let mailmap = file("mailmap", "Mapped <t@t>\nMapped <a@b>\n");
    let settings = [
        ("color.ui", "always"),
        ("color.diff", "always"),
        ("diff.external", "false"),
        ("diff.odd.textconv", "false"),
        ("diff.odd.command", "false"),
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.srcPrefix", "x/"),
        ("diff.renames", "false"),
        ("diff.renameLimit", "1"),
        ("diff.context", "0"),
        ("diff.interHunkContext", "20"),
        ("diff.algorithm", "histogram"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.orderFile", &order),
        ("diff.submodule", "log"),
        ("log.showSignature", "true"),
        ("log.mailmap", "true"),
        ("log.date", "relative"),
        ("log.decorate", "full"),
        ("mailmap.file", &mailmap),
        ("format.pretty", "oneline"),
        ("core.abbrev", "40"),
        ("core.quotepath", "true"),
        ("core.bigFileThreshold", "10"),
        ("core.attributesFile", &attributes),
        ("core.pager", "false"),
        ("i18n.logOutputEncoding", "UTF-16"),
        ("notes.displayRef", "refs/notes/*"),
        ("diff.default.binary", "true"),
        ("diff.indentHeuristic", "false"),
        ("diff.relative", "true"),
        ("diff.ignoreSubmodules", "all"),
    ];
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args(["list_", "changes_"])
        .env("GIT_CONFIG_COUNT", settings.len().to_string())
        .env("GIT_DIFF_OPTS", "--unified=0")
        .env("GIT_EXTERNAL_DIFF", "false")
        .env("GIT_PAGER", "false");
    for (i, (key, value)) in settings.iter().enumerate() {
        child.env(format!("GIT_CONFIG_KEY_{i}"), key);
        child.env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    let out = child.output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("running 18 tests"), "{said}");
}
