//! The parents that come with the newest commits.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::slice;

use arvine_mux::history::{find_commits, recent_commits, recent_with_parents, Commit};

/// Git in `cwd` with a commit date of `time`; its output without the last newline.
fn git_at(cwd: &Path, time: u32, args: &[&str]) -> String {
    let date = format!("@{} +0000", 1_000_000_000 + time);
    let out = Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .expect("git");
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
        git_at(self.path(), 0, args)
    }
    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }
    fn commit(&self, time: u32, message: &str) -> String {
        let args = ["commit", "-q", "--allow-empty", "-m", message];
        git_at(self.path(), time, &args);
        self.head()
    }
    /// A new branch at `from` with one commit; its name is the message.
    fn branch(&self, name: &str, from: &str, time: u32) -> String {
        self.git(&["checkout", "-q", "-b", name, from]);
        self.commit(time, name)
    }
    /// `others` merged into main, in this order.
    fn merge(&self, time: u32, others: &[&str]) -> String {
        self.git(&["checkout", "-q", "main"]);
        let args = ["merge", "-q", "--no-ff", "-m", "merge"];
        git_at(self.path(), time, &[&args[..], others].concat());
        self.head()
    }
}

/// Each listed commit with its parents, by id. The commits have to be those of
/// `recent_commits`, and a merge is one with several parents.
fn listed(cwd: &Path, limit: usize) -> Vec<(String, Vec<String>)> {
    let got = recent_with_parents(cwd, limit).unwrap();
    let commits: Vec<_> = got.iter().map(|(commit, _)| commit.clone()).collect();
    assert_eq!(Ok(commits), recent_commits(cwd, limit), "limit {limit}");
    let pairs = got.into_iter().map(|(commit, parents)| {
        assert_eq!(commit.merge, parents.len() > 1, "{}", commit.subject);
        (commit.id, parents)
    });
    pairs.collect()
}

fn entry(id: &str, parents: &[&String]) -> (String, Vec<String>) {
    let parents = parents.iter().map(|p| p.to_string()).collect();
    (id.to_string(), parents)
}

fn parents_of(cwd: &Path, id: &str) -> Vec<String> {
    let found = listed(cwd, 100).into_iter().find(|(got, _)| got == id);
    found.expect("listed").1
}

#[test]
fn a_line_gives_one_parent_each_and_the_root_none() {
    let repo = Repo::new();
    let a = repo.commit(1, "a");
    let b = repo.commit(2, "b");
    let c = repo.commit(3, "c");
    let all = [entry(&c, &[&b]), entry(&b, &[&a]), entry(&a, &[])];
    // A parent is named also when the limit leaves it out.
    for limit in [0, 1, 2, 3, 4, usize::MAX] {
        assert_eq!(listed(repo.path(), limit), all[..limit.min(3)], "{limit}");
    }
}

#[test]
fn a_merge_and_an_octopus_keep_the_order_of_their_parents() {
    let repo = Repo::new();
    let root = repo.commit(1, "root");
    // The dates rise against the order of the merge.
    let one = repo.branch("one", &root, 2);
    let two = repo.branch("two", &root, 3);
    let three = repo.branch("three", &root, 4);
    repo.git(&["checkout", "-q", "main"]);
    let main = repo.commit(5, "main");
    let octopus = repo.merge(6, &["three", "one", "two"]);
    assert_eq!(
        parents_of(repo.path(), &octopus),
        [&main, &three, &one, &two].map(String::clone)
    );
    let side = repo.branch("side", &root, 7);
    let merge = repo.merge(8, &["side"]);
    assert_eq!(listed(repo.path(), 1), [entry(&merge, &[&octopus, &side])]);
    assert_eq!(parents_of(repo.path(), &side), slice::from_ref(&root));
    for limit in [0, 2, 5, 100] {
        listed(repo.path(), limit);
    }
}

#[test]
fn dates_that_run_backwards_change_nothing() {
    let repo = Repo::new();
    let root = repo.commit(90, "root");
    let old = repo.commit(50, "old");
    let side = repo.branch("side", &root, 10);
    let merge = repo.merge(30, &["side"]);
    for limit in 0..=5 {
        listed(repo.path(), limit);
    }
    assert_eq!(parents_of(repo.path(), &merge), [old.clone(), side.clone()]);
    assert_eq!(parents_of(repo.path(), &old), slice::from_ref(&root));
    assert_eq!(parents_of(repo.path(), &side), [root]);
}

#[test]
fn a_shallow_history_ends_in_a_commit_without_parents() {
    let repo = Repo::new();
    let root = repo.commit(1, "root");
    let side = repo.branch("side", &root, 2);
    repo.git(&["checkout", "-q", "main"]);
    let main = repo.commit(3, "main");
    let merge = repo.merge(4, &["side"]);
    let top = repo.commit(5, "top");
    let source = repo.path().to_string_lossy().replace('\\', "/");
    let source = format!("file:///{}", source.trim_start_matches('/'));
    let other = tempfile::tempdir().unwrap();
    let clone = |depth: &str| -> PathBuf {
        let at = other.path().join(depth);
        let into = at.to_string_lossy().into_owned();
        repo.git(&["clone", "-q", "--depth", depth, &source, &into]);
        at
    };
    assert_eq!(listed(&clone("1"), 9), [entry(&top, &[])]);
    // Here the end is a merge.
    let two = [entry(&top, &[&merge]), entry(&merge, &[])];
    assert_eq!(listed(&clone("2"), 9), two);
    let three = clone("3");
    assert_eq!(parents_of(&three, &merge), [main.clone(), side.clone()]);
    assert_eq!(parents_of(&three, &main), Vec::<String>::new());
    assert_eq!(parents_of(&three, &side), Vec::<String>::new());
}

#[test]
fn a_replaced_commit_has_the_parents_that_git_shows() {
    let repo = Repo::new();
    let a = repo.commit(1, "a");
    let b = repo.commit(2, "b");
    let c = repo.commit(3, "c");
    let other = repo.branch("other", &a, 4);
    repo.git(&["checkout", "-q", "main"]);
    // Fewer parents, other parents, more parents.
    let cases: [&[&String]; 3] = [&[], &[&a], &[&b, &other]];
    for parents in cases {
        let mut args = vec!["replace", "-f", "--graft", c.as_str()];
        args.extend(parents.iter().map(|p| p.as_str()));
        repo.git(&args);
        assert_eq!(listed(repo.path(), 1), [entry(&c, parents)]);
    }
}

#[test]
fn empty_is_an_empty_list_and_failures_are_those_of_the_commit_list() {
    let repo = Repo::new();
    assert_eq!(recent_with_parents(repo.path(), 9), Ok(Vec::new()));
    let plain = tempfile::tempdir().unwrap();
    let head = repo.path().join(".git/refs/heads/main");
    std::fs::write(head, format!("{}\n", "1".repeat(40))).unwrap();
    for folder in [
        repo.path().to_path_buf(),
        plain.path().to_path_buf(),
        plain.path().join("gone"),
    ] {
        let error = recent_commits(&folder, 9).unwrap_err();
        assert_eq!(recent_with_parents(&folder, 9), Err(error));
    }
}

/// Writes a commit with exactly these parents and returns its id.
fn write_commit(cwd: &Path, tree: &str, parents: &[String], time: u32, subject: &str) -> String {
    let mut text = format!("tree {tree}\n");
    for parent in parents {
        text += &format!("parent {parent}\n");
    }
    let who = format!("t <t@t> {} +0000", 1_000_000_000 + time);
    text += &format!("author {who}\ncommitter {who}\n\n{subject}\n");
    let mut child = Command::new("git")
        .current_dir(cwd)
        .args(["hash-object", "-t", "commit", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "hash-object");
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

/// A tangled history of `size` commits, all part of HEAD, with dates in no order.
/// It gives the parents written into each.
fn tangle(format: &str, size: usize, mut seed: u64) -> (Repo, HashMap<String, Vec<String>>) {
    let repo = Repo(tempfile::tempdir().unwrap());
    let format = format!("--object-format={format}");
    repo.git(&["init", "-q", "-b", "main", &format]);
    let tree = repo.git(&["write-tree"]);
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let mut ids: Vec<String> = Vec::new();
    let mut written = HashMap::new();
    let mut childless: Vec<String> = Vec::new();
    for n in 0..size {
        // Roots, plain commits, merges and wide octopuses; a parent can repeat.
        let count = match next(10) {
            _ if n == 0 => 0,
            0 => 0,
            1..=5 => 1,
            6 | 7 => 2,
            8 => 3 + next(3),
            _ => 8 + next(9),
        };
        let parents: Vec<String> = if n + 1 == size {
            childless.clone()
        } else {
            (0..count).map(|_| ids[next(n)].clone()).collect()
        };
        let id = write_commit(
            repo.path(),
            &tree,
            &parents,
            next(50) as u32,
            &format!("n{n}"),
        );
        childless.retain(|c| !parents.contains(c));
        childless.push(id.clone());
        written.insert(id.clone(), parents);
        ids.push(id);
    }
    repo.git(&["update-ref", "HEAD", ids.last().unwrap()]);
    (repo, written)
}

#[test]
fn any_shape_of_history_gives_the_parents_written_into_each_commit() {
    let mut checked = 0;
    for (format, digits, seed) in [("sha1", 40, 7), ("sha1", 40, 1234), ("sha256", 64, 99)] {
        let (repo, written) = tangle(format, 60, seed);
        let widest = written.values().map(Vec::len).max().unwrap();
        assert!(widest >= 8, "{format} {seed}: {widest}");
        for limit in [1, 2, 7, 31, 59, 60, 61] {
            let got = listed(repo.path(), limit);
            assert_eq!(got.len(), limit.min(60), "{format} {seed} {limit}");
            for (id, parents) in got {
                assert_eq!(id.len(), digits);
                assert_eq!(parents, written[&id], "{format} {seed} {limit} {id}");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 3 * (1 + 2 + 7 + 31 + 59 + 60 + 60));
}

#[test]
fn a_search_still_marks_the_merges() {
    let (repo, written) = tangle("sha1", 40, 5);
    let all = recent_commits(repo.path(), 100).unwrap();
    let check = |found: Vec<Commit>, text: &str| {
        assert!(!found.is_empty(), "{text}");
        for commit in found {
            assert_eq!(commit.merge, written[&commit.id].len() > 1, "{text}");
            assert!(all.contains(&commit), "{text}");
        }
    };
    check(find_commits(repo.path(), "n", 100).unwrap(), "n");
    // By the start of an id.
    for commit in &all {
        let start = &commit.id[..12];
        check(find_commits(repo.path(), start, 9).unwrap(), start);
    }
    assert_eq!(all.len(), 40);
    assert!(all.iter().any(|c| c.merge) && all.iter().any(|c| !c.merge));
}

#[test]
fn settings_and_a_commit_graph_file_change_no_parent() {
    let (repo, written) = tangle("sha1", 30, 11);
    let before = listed(repo.path(), 100);
    let settings = [
        ("log.abbrevCommit", "true"),
        ("core.abbrev", "4"),
        ("log.decorate", "full"),
        ("log.showSignature", "true"),
        ("log.showRoot", "false"),
        ("log.date", "relative"),
        ("log.follow", "true"),
        ("log.diffMerges", "on"),
        ("format.pretty", "oneline"),
        ("i18n.logOutputEncoding", "ISO-8859-1"),
    ];
    for (name, value) in settings {
        repo.git(&["config", name, value]);
        let now = listed(repo.path(), 100);
        assert_eq!(now, before, "{name}");
    }
    repo.git(&["commit-graph", "write", "--reachable"]);
    assert_eq!(listed(repo.path(), 100), before);
    assert_eq!(before.len(), written.len());
}

#[test]
fn grafts_replaced_parents_and_an_orphan_branch() {
    let repo = Repo::new();
    let a = repo.commit(1, "a");
    let b = repo.commit(2, "b");
    let c = repo.commit(3, "c");
    let grafts = repo.path().join(".git/info/grafts");
    std::fs::create_dir_all(grafts.parent().unwrap()).unwrap();
    std::fs::write(&grafts, format!("{c} {a}\n")).unwrap();
    assert_eq!(listed(repo.path(), 9), [entry(&c, &[&a]), entry(&a, &[])]);
    std::fs::remove_file(&grafts).unwrap();

    // A replaced parent keeps its id, so its child still leads to it.
    repo.git(&["replace", "--graft", &b]);
    assert_eq!(listed(repo.path(), 9), [entry(&c, &[&b]), entry(&b, &[])]);
    repo.git(&["config", "core.useReplaceRefs", "false"]);
    assert_eq!(parents_of(repo.path(), &b), slice::from_ref(&a));

    repo.git(&["checkout", "-q", "--orphan", "new"]);
    assert_eq!(recent_with_parents(repo.path(), 9), Ok(Vec::new()));
}

#[test]
fn a_missing_parent_fails_as_the_commit_list_does() {
    let repo = Repo::new();
    let tree = repo.git(&["write-tree"]);
    let gone = ["1".repeat(40)];
    let cut = write_commit(repo.path(), &tree, &gone, 1, "cut");
    let top = write_commit(repo.path(), &tree, std::slice::from_ref(&cut), 2, "top");
    repo.git(&["update-ref", "HEAD", &top]);
    for limit in [0, 1, 2, 9] {
        let got = recent_with_parents(repo.path(), limit);
        let commits = got.map(|list| list.into_iter().map(|(c, _)| c).collect::<Vec<_>>());
        assert_eq!(commits, recent_commits(repo.path(), limit), "{limit}");
    }
    assert!(recent_with_parents(repo.path(), 9).is_err());
}
