//! The list of staged, unstaged and untracked files, checked on real repositories.

use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::stage::{staged, unstaged, FileDiff, LineKind};
use arvine_mux::stage_list::{changed_files, Changed, ChangedFile, Kind};

use Kind::{Added, Conflicted, Deleted, Modified, Renamed, TypeChanged, Untracked};

/// Path, name before a rename, kind.
type Row = (String, Option<String>, Kind);

struct Repo {
    dir: tempfile::TempDir,
    root: PathBuf,
}

impl Repo {
    /// A repository without a commit.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("repo");
        std::fs::create_dir(&root).expect("mkdir");
        let repo = Repo { dir, root };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.email", "t@example.com"]);
        repo.git(&["config", "user.name", "Tester"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    /// A repository with these files committed, each with its own content.
    fn with(files: &[&str]) -> Self {
        let repo = Repo::new();
        for path in files {
            repo.write(path, &body(path));
        }
        repo.commit("base");
        repo
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        let mut git = Command::new("git");
        git.arg("-C").arg(&self.root).args(args);
        git.output().expect("git")
    }

    fn git(&self, args: &[&str]) -> String {
        let out = self.run(args);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "git {args:?}: {said}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    fn write(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
        std::fs::write(full, text).expect("write");
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.root.join(path)).expect("remove");
    }

    fn list(&self) -> Changed {
        changed_files(&self.root).expect("list")
    }
}

fn body(name: &str) -> String {
    (1..=8).map(|n| format!("{name} line {n}\n")).collect()
}

fn rows(files: &[ChangedFile]) -> Vec<Row> {
    let row = |f: &ChangedFile| (f.path.clone(), f.old_path.clone(), f.kind);
    files.iter().map(row).collect()
}

fn want(files: &[(&str, Option<&str>, Kind)]) -> Vec<Row> {
    let row = |f: &(&str, Option<&str>, Kind)| (f.0.to_string(), f.1.map(String::from), f.2);
    files.iter().map(row).collect()
}

#[track_caller]
fn check(
    changed: &Changed,
    in_index: &[(&str, Option<&str>, Kind)],
    in_tree: &[(&str, Option<&str>, Kind)],
) {
    assert_eq!(rows(&changed.staged), want(in_index), "staged");
    assert_eq!(rows(&changed.unstaged), want(in_tree), "unstaged");
    let totals = (changed.staged_total, changed.unstaged_total);
    assert_eq!(totals, (in_index.len(), in_tree.len()), "totals");
}

/// The diff stage.rs gives for an entry has to show the change the entry names.
fn accepted(root: &Path, file: &ChangedFile, diff: Result<FileDiff, String>) {
    let path = &file.path;
    if file.kind == Conflicted {
        let said = diff.expect_err("a conflicted file has no diff");
        assert_eq!(said, format!("has conflicts: {path}"));
        return;
    }
    let diff = diff.unwrap_or_else(|e| panic!("{path} in {}: {e}", root.display()));
    assert_eq!(diff.old_path, file.old_path, "{path}");
    let lines = || diff.hunks.iter().flat_map(|h| &h.lines);
    let has = |kind| lines().any(|l| l.kind == kind);
    let (added, removed) = (has(LineKind::Added), has(LineKind::Removed));
    match file.kind {
        Added | Untracked => assert!(added && !removed, "{path}: {diff:?}"),
        Deleted => assert!(removed && !added, "{path}: {diff:?}"),
        Modified | TypeChanged => assert!(added || removed, "{path}: {diff:?}"),
        Renamed => assert!(diff.old_path.is_some(), "{path}: {diff:?}"),
        Conflicted => unreachable!(),
    }
}

fn all_accepted(cwd: &Path, changed: &Changed) {
    for file in &changed.staged {
        accepted(cwd, file, staged(cwd, &file.path));
    }
    for file in &changed.unstaged {
        accepted(cwd, file, unstaged(cwd, &file.path));
    }
}

/// Every kind on both sides, under names that are easy to get wrong.
fn every_kind() -> Repo {
    let repo = Repo::with(&[
        "gone",
        "gone too",
        "edit é.txt",
        "-dash",
        "sub/both",
        "old name",
        "kind",
        "same",
    ]);
    repo.git(&["rm", "-q", "gone"]);
    repo.remove("gone too");
    repo.write("edit é.txt", "new\n");
    repo.write("-dash", "new\n");
    repo.git(&["add", "--", "-dash"]);
    repo.write("sub/both", "one\n");
    repo.git(&["add", "sub/both"]);
    repo.write("sub/both", "two\n");
    repo.git(&["mv", "old name", "sub/new 'name'"]);
    repo.write("added", "added\n");
    repo.git(&["add", "added"]);
    repo.write("intent", "intent\n");
    repo.git(&["add", "-N", "intent"]);
    repo.write("sub/un tracked", "u\n");
    repo.write("sub/deeper/too", "u\n");
    repo.write(".gitignore", "*.log\n");
    repo.write("never.log", "ignored\n");
    // The index says link while HEAD and the working tree have a plain file.
    let oid = repo.git(&["rev-parse", "HEAD:kind"]);
    repo.git(&["update-index", "--cacheinfo", &format!("120000,{oid},kind")]);
    repo.git(&["config", "core.symlinks", "true"]);
    repo
}

const STAGED: &[(&str, Option<&str>, Kind)] = &[
    ("-dash", None, Modified),
    ("added", None, Added),
    ("gone", None, Deleted),
    ("kind", None, TypeChanged),
    ("sub/both", None, Modified),
    ("sub/new 'name'", Some("old name"), Renamed),
];

const UNSTAGED: &[(&str, Option<&str>, Kind)] = &[
    (".gitignore", None, Untracked),
    ("edit é.txt", None, Modified),
    ("gone too", None, Deleted),
    ("intent", None, Added),
    ("kind", None, TypeChanged),
    ("sub/both", None, Modified),
    ("sub/deeper/too", None, Untracked),
    ("sub/un tracked", None, Untracked),
];

#[test]
fn every_kind_is_listed_and_accepted_whatever_the_folder_and_settings() {
    let repo = every_kind();
    let changed = repo.list();
    check(&changed, STAGED, UNSTAGED);
    all_accepted(&repo.root, &changed);
    let config = repo.root.join(".git/config");
    let mut text = std::fs::read_to_string(&config).expect("config");
    text += "[status]\nrenames = copies\nrenameLimit = 1\nshowUntrackedFiles = no\n\
             relativePaths = true\nshort = true\nbranch = true\nshowStash = true\n\
             [diff]\nrenames = copies\nignoreSubmodules = all\nrelative = true\n\
             noprefix = true\norderFile = sub/both\n\
             [core]\nquotepath = true\nuntrackedCache = true\nsplitIndex = true\n\
             [feature]\nmanyFiles = true\n";
    std::fs::write(&config, text).expect("config");
    let sub = repo.root.join("sub");
    check(&changed_files(&sub).expect("copies"), STAGED, UNSTAGED);
    repo.git(&["config", "status.renames", "false"]);
    check(&changed_files(&sub).expect("no renames"), STAGED, UNSTAGED);
}

#[test]
fn a_linked_worktree_lists_its_own_changes() {
    let repo = Repo::with(&["a"]);
    let linked = repo.dir.path().join("linked");
    let name = linked.to_str().expect("path");
    repo.git(&["worktree", "add", "-q", name]);
    std::fs::write(linked.join("a"), "new\n").expect("write");
    std::fs::write(linked.join("u"), "u\n").expect("write");
    let changed = changed_files(&linked).expect("list");
    check(
        &changed,
        &[],
        &[("a", None, Modified), ("u", None, Untracked)],
    );
    all_accepted(&linked, &changed);
    check(&repo.list(), &[], &[]);
}

#[test]
fn a_repository_without_a_commit_lists_its_files() {
    let repo = Repo::new();
    check(&repo.list(), &[], &[]);
    repo.write("a", "a\n");
    repo.git(&["add", "a"]);
    repo.write("a", "b\n");
    repo.write("u", "u\n");
    let changed = repo.list();
    check(
        &changed,
        &[("a", None, Added)],
        &[("a", None, Modified), ("u", None, Untracked)],
    );
    all_accepted(&repo.root, &changed);
}

// stage.rs refuses some of these, so only the list is checked.
#[test]
fn a_file_and_a_folder_that_change_places_are_listed() {
    let repo = Repo::with(&["f", "d/x"]);
    repo.remove("f");
    repo.write("f/g", "g\n");
    repo.git(&["add", "-A", "f"]);
    repo.remove("d/x");
    std::fs::remove_dir(repo.root.join("d")).expect("rmdir");
    repo.write("d", "d\n");
    check(
        &repo.list(),
        &[("f", None, Deleted), ("f/g", None, Added)],
        &[("d", None, Untracked), ("d/x", None, Deleted)],
    );
}

#[test]
fn a_nested_repository_is_left_out() {
    let repo = Repo::with(&["a"]);
    repo.write("nested/inside", "x\n");
    repo.git(&["init", "-q", "nested"]);
    repo.write("plain/inside", "x\n");
    check(&repo.list(), &[], &[("plain/inside", None, Untracked)]);
}

#[test]
fn outside_a_working_tree_the_answer_is_one_line_from_git() {
    let repo = Repo::new();
    let bare = repo.dir.path().join("bare");
    repo.git(&["init", "-q", "--bare", bare.to_str().expect("path")]);
    // A broken .git file stops git from finding a repository further up.
    let broken = repo.dir.path().join("broken");
    std::fs::create_dir(&broken).expect("mkdir");
    std::fs::write(broken.join(".git"), "gitdir: nowhere\n").expect("write");
    for folder in [
        bare,
        broken,
        repo.root.join(".git"),
        repo.root.join("missing"),
    ] {
        let said = changed_files(&folder).expect_err("no list");
        assert!(said.starts_with("fatal: "), "{said}");
        assert_eq!(said.lines().count(), 1, "{said}");
    }
}

/// The lists as git's own diff and ls-files commands give them.
fn oracle(repo: &Repo) -> (Vec<Row>, Vec<Row>) {
    let fields = |args: &[&str]| -> Vec<String> {
        let out = repo.run(args);
        assert!(out.status.success(), "git {args:?}");
        let text = String::from_utf8(out.stdout).expect("utf-8");
        text.split_terminator('\0').map(String::from).collect()
    };
    let named = |args: &[&str]| -> Vec<Row> {
        let mut fields = fields(args).into_iter();
        let mut rows = Vec::new();
        while let Some(status) = fields.next() {
            let first = fields.next().expect("path");
            let kind = match status.chars().next() {
                Some('A') => Added,
                Some('D') => Deleted,
                Some('M') => Modified,
                Some('T') => TypeChanged,
                Some('U') => Conflicted,
                Some('R') => Renamed,
                _ => panic!("status {status}"),
            };
            rows.push(match kind {
                Renamed => (fields.next().expect("new"), Some(first), kind),
                _ => (first, None, kind),
            });
        }
        rows
    };
    let flags = ["--name-status", "-z", "--ignore-submodules=none"];
    let mut in_tree = named(&[&["diff", "--no-renames"][..], &flags].concat());
    let mut in_index = named(&[&["diff", "--cached", "-M", "-l1000"][..], &flags].concat());
    for path in fields(&["ls-files", "--others", "--exclude-standard", "-z"]) {
        if !path.ends_with('/') {
            in_tree.push((path, None, Untracked));
        }
    }
    in_index.sort_by(|a, b| a.0.cmp(&b.0));
    in_tree.sort_by(|a, b| a.0.cmp(&b.0));
    (in_index, in_tree)
}

#[test]
fn every_pair_of_index_and_tree_changes_matches_git() {
    const IN_INDEX: [&str; 11] = [
        "keep", "modify", "uncache", "remove", "rename", "edited", "link", "chmod", "add",
        "intent", "new",
    ];
    const IN_TREE: [&str; 6] = ["keep", "modify", "delete", "moveita", "move", "folder"];
    let cases: Vec<(&str, &str, String)> = IN_INDEX
        .iter()
        .flat_map(|i| IN_TREE.iter().map(move |t| (*i, *t, format!("{i}-{t}"))))
        .collect();
    assert_eq!(cases.len(), 66);
    let repo = Repo::new();
    for (in_index, _, name) in &cases {
        if !["add", "intent", "new"].contains(in_index) {
            repo.write(name, &body(name));
        }
    }
    repo.commit("base");
    let listed = repo.git(&["ls-files", "-s"]);
    let oid = |name: &str| {
        let line = listed.lines().find(|l| l.ends_with(&format!("\t{name}")));
        line.and_then(|l| l.split(' ').nth(1))
            .expect("oid")
            .to_string()
    };
    // The index changes are collected and made with one git call per sort.
    let mut entries = String::new();
    let (mut add, mut uncache) = (vec!["add", "-A", "--"], vec!["rm", "-q", "--cached", "--"]);
    let (mut remove, mut intent) = (vec!["rm", "-q", "--"], vec!["add", "-N", "--"]);
    let moved: Vec<String> = cases.iter().map(|c| format!("{}.to", c.2)).collect();
    for ((in_index, _, name), to) in cases.iter().zip(&moved) {
        let more = body(name) + "staged\n";
        match *in_index {
            "modify" => {
                repo.write(name, &more);
                add.push(name);
            }
            "uncache" => uncache.push(name),
            "remove" => remove.push(name),
            "rename" | "edited" => {
                std::fs::rename(repo.root.join(name), repo.root.join(to)).expect("rename");
                if *in_index == "edited" {
                    repo.write(to, &more);
                }
                add.extend([name.as_str(), to.as_str()]);
            }
            "link" => entries += &format!("120000 {} 0\t{name}\n", oid(name)),
            "chmod" => entries += &format!("100755 {} 0\t{name}\n", oid(name)),
            "add" | "intent" | "new" => {
                repo.write(name, &body(name));
                match *in_index {
                    "add" => add.push(name),
                    "intent" => intent.push(name),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    for args in [&add, &uncache, &remove, &intent] {
        repo.git(args);
    }
    feed(&repo, &["update-index", "--index-info"], &entries);
    let mut moved_to = Vec::new();
    for ((in_index, in_tree, name), to) in cases.iter().zip(&moved) {
        let at = if ["rename", "edited"].contains(in_index) {
            to
        } else {
            name
        };
        let full = repo.root.join(at);
        match *in_tree {
            "modify" => repo.write(at, &(body(name) + "tree\n")),
            "delete" if full.exists() => repo.remove(at),
            "moveita" | "move" if full.exists() => {
                let to = format!("{at}.wt");
                std::fs::rename(&full, repo.root.join(&to)).expect("rename");
                if *in_tree == "moveita" {
                    moved_to.push(to);
                }
            }
            "folder" => {
                let _ = std::fs::remove_file(&full);
                repo.write(&format!("{at}/inside"), "inside\n");
            }
            _ => {}
        }
    }
    let mut intent = vec!["add", "-N", "--"];
    intent.extend(moved_to.iter().map(String::as_str));
    repo.git(&intent);
    repo.git(&["config", "core.symlinks", "true"]);
    let changed = repo.list();
    let (in_index, in_tree) = oracle(&repo);
    assert!(in_index.len() > 40 && in_tree.len() > 50, "too few cases");
    assert_eq!(rows(&changed.staged), in_index, "staged");
    assert_eq!(rows(&changed.unstaged), in_tree, "unstaged");

    // One entry of each kind and side goes to stage.rs.
    let sides = [
        (&changed.staged, staged as fn(&Path, &str) -> _),
        (&changed.unstaged, unstaged),
    ];
    for (files, read) in sides {
        let mut seen = Vec::new();
        for file in files.iter().filter(|f| !f.path.contains("-folder")) {
            if !seen.contains(&file.kind) {
                seen.push(file.kind);
                let diff = read(&repo.root, &file.path).expect(&file.path);
                assert_eq!(diff.old_path, file.old_path, "{}", file.path);
            }
        }
        assert!(seen.len() > 3, "{seen:?}");
    }
}

#[test]
fn every_odd_name_is_listed_in_every_state_and_accepted() {
    const NAMES: [&str; 13] = [
        " lead",
        "two  spaces",
        "-n",
        "--",
        "1 M. N... x",
        "2 R. x",
        "u UU",
        "# branch.oid",
        "[ab]",
        "!bang",
        "~tilde",
        "日本 é",
        "🙂 'q'",
    ];
    let states = ["add", "modify", "delete", "rename", "edit", "gone", "new"];
    let repo = Repo::new();
    let path = |state: &str, name: &str| format!("{state}/{name}");
    for state in ["modify", "delete", "rename", "edit", "gone"] {
        for name in NAMES {
            repo.write(&path(state, name), &body(&path(state, name)));
        }
    }
    repo.commit("base");
    let (mut in_index, mut in_tree) = (Vec::new(), Vec::new());
    for state in states {
        for name in NAMES {
            let at = path(state, name);
            let to = format!("{at}.to");
            match state {
                "add" | "new" => repo.write(&at, "one\n"),
                "modify" | "edit" => repo.write(&at, &(body(&at) + "more\n")),
                "delete" | "gone" => repo.remove(&at),
                _ => std::fs::rename(repo.root.join(&at), repo.root.join(&to)).expect("rename"),
            }
            match state {
                "add" => in_index.push((at, None, Added)),
                "modify" => in_index.push((at, None, Modified)),
                "delete" => in_index.push((at, None, Deleted)),
                "rename" => in_index.push((to, Some(at), Renamed)),
                "edit" => in_tree.push((at, None, Modified)),
                "gone" => in_tree.push((at, None, Deleted)),
                _ => in_tree.push((at, None, Untracked)),
            }
        }
    }
    repo.git(&["add", "-A", "--", "add", "modify", "delete", "rename"]);
    in_index.sort_by(|a, b| a.0.cmp(&b.0));
    in_tree.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!((in_index.len(), in_tree.len()), (52, 39));
    let changed = repo.list();
    assert_eq!(rows(&changed.staged), in_index);
    assert_eq!(rows(&changed.unstaged), in_tree);
    // Each name goes to stage.rs once, and the names go through all the states.
    for (n, name) in NAMES.iter().enumerate() {
        let state = states[n % states.len()];
        let mut at = path(state, name);
        if state == "rename" {
            at += ".to";
        }
        let (files, read) = match changed.staged.iter().any(|f| f.path == at) {
            true => (&changed.staged, staged as fn(&Path, &str) -> _),
            false => (&changed.unstaged, unstaged as fn(&Path, &str) -> _),
        };
        let file = files.iter().find(|f| f.path == at).expect("entry");
        accepted(&repo.root, file, read(&repo.root, &at));
    }
}

/// Runs git with this text as its input.
fn feed(repo: &Repo, args: &[&str], input: &str) {
    use std::io::Write as _;
    let mut git = Command::new("git");
    git.arg("-C").arg(&repo.root).args(args);
    let mut child = git
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("git");
    let mut to = child.stdin.take().expect("stdin");
    to.write_all(input.as_bytes()).expect("write");
    drop(to);
    assert!(child.wait().expect("wait").success());
}

#[test]
fn every_shape_of_conflict_is_listed_once_and_refused() {
    let repo = Repo::with(&["seed"]);
    let oid = repo.git(&["rev-parse", "HEAD:seed"]);
    let (mut lines, mut expected) = (String::new(), Vec::new());
    // Every set of the three merge stages, with and without a file in the working tree.
    for stages in 1..8 {
        for present in [false, true] {
            let path = format!("c{stages}-{present}");
            for stage in 1..4 {
                if stages & (1 << (stage - 1)) != 0 {
                    lines += &format!("100644 {oid} {stage}\t{path}\n");
                }
            }
            if present {
                repo.write(&path, "mine\n");
            }
            expected.push((path, None, Conflicted));
        }
    }
    assert_eq!(expected.len(), 14);
    feed(&repo, &["update-index", "--index-info"], &lines);
    let changed = repo.list();
    assert_eq!(rows(&changed.staged), vec![]);
    assert_eq!(rows(&changed.unstaged), expected);
    // Each set of stages goes to stage.rs once, with and without a file in turn.
    for (n, pair) in changed.unstaged.chunks(2).enumerate() {
        let file = &pair[n % 2];
        accepted(&repo.root, file, unstaged(&repo.root, &file.path));
    }
}

#[test]
fn line_ending_settings_match_git() {
    let repo = Repo::new();
    let ends = [("lf", "a\nb\n"), ("crlf", "a\r\nb\r\n")];
    // One folder for each set of attributes.
    let folders = ["none", "text", "binary", "eol"];
    let mut files = Vec::new();
    for folder in folders {
        for (from, committed) in ends {
            for (to, later) in ends {
                let path = format!("{folder}/{from}-{to}");
                repo.write(&path, committed);
                files.push((path, later));
            }
        }
    }
    assert_eq!(files.len(), 16);
    repo.commit("base");
    let attributes = "text/* text\nbinary/* -text\neol/* text eol=crlf\n";
    repo.write(".git/info/attributes", attributes);
    for (path, later) in &files {
        repo.write(path, later);
    }
    let index = repo.root.join(".git/index");
    let committed = std::fs::read(&index).expect("index");
    for autocrlf in ["true", "false", "input"] {
        // "git diff" in the oracle writes the index; every setting starts from the same one.
        std::fs::write(&index, &committed).expect("index");
        repo.git(&["config", "core.autocrlf", autocrlf]);
        let changed = repo.list();
        let (in_index, in_tree) = oracle(&repo);
        assert_eq!(rows(&changed.staged), in_index, "{autocrlf}");
        assert_eq!(rows(&changed.unstaged), in_tree, "{autocrlf}");
    }
}

#[test]
fn renames_pair_names_as_stage_does_also_under_low_limits() {
    let repo = Repo::new();
    for name in ["one", "two", "three"] {
        repo.write(name, "same\nsame\n");
        repo.write(&format!("empty {name}"), "");
    }
    for name in ["a", "b", "c"] {
        repo.write(name, &body(name));
    }
    repo.commit("base");
    let rename = |from: &str, to: &str| {
        std::fs::rename(repo.root.join(from), repo.root.join(to)).expect("rename");
    };
    for (from, to) in [("one", "z"), ("two", "y"), ("three", "x")] {
        rename(from, to);
        rename(&format!("empty {from}"), &format!("empty {to}"));
    }
    // Renamed and edited, which the rename limits count.
    for name in ["a", "b", "c"] {
        rename(name, &format!("{name}2"));
        repo.write(&format!("{name}2"), &(body(name) + "more\n"));
    }
    repo.git(&["add", "-A"]);
    for name in [
        "status.renameLimit",
        "diff.renameLimit",
        "merge.renameLimit",
    ] {
        repo.git(&["config", name, "1"]);
    }
    repo.git(&["config", "status.renames", "false"]);
    repo.git(&["config", "diff.renames", "false"]);
    let changed = repo.list();
    let expected = oracle(&repo).0;
    assert_eq!(rows(&changed.staged), expected);
    assert_eq!(expected.iter().filter(|r| r.2 == Renamed).count(), 9);
    for path in ["a2", "empty x", "z"] {
        let file = changed.staged.iter().find(|f| f.path == path).expect(path);
        let diff = staged(&repo.root, path).expect("diff");
        assert_eq!(diff.old_path, file.old_path, "{path}");
    }
}

/// Past the rename limit, and past 2000 entries on both sides, in one repository.
#[test]
fn both_sides_are_cut_at_2000_and_renames_past_the_limit_agree_with_stage() {
    let repo = Repo::new();
    // Two unrelated commits without writing a file: the old names, then the new ones.
    let mut stream = String::new();
    for (branch, prefix, extra) in [("main", "old", ""), ("next", "new", "more\n")] {
        stream += &format!("commit refs/heads/{branch}\ncommitter t <t@e> 0 +0000\ndata 0\n");
        let mut file = |path: &str, text: &str| {
            let size = text.len();
            stream += &format!("M 100644 inline {path}\ndata {size}\n{text}\n");
        };
        for n in 0..1001 {
            file(&format!("{prefix}{n:04}"), &(body(&n.to_string()) + extra));
        }
        file("0 tracked", "t\n");
        file("z tracked", "t\n");
    }
    feed(&repo, &["fast-import", "--quiet"], &stream);
    repo.git(&["read-tree", "next"]);
    repo.git(&["config", "status.renameLimit", "0"]);
    // Unstaged: the 1001 new files are not there, two are modified and 997 are untracked.
    repo.write("0 tracked", "new\n");
    repo.write("z tracked", "new\n");
    for n in 0..997 {
        repo.write(&format!("u{n:03}"), "u\n");
    }
    let full = repo.list();
    assert_eq!((full.unstaged.len(), full.unstaged_total), (2000, 2000));
    repo.write("a", "u\n");
    let cut = repo.list();
    assert_eq!((cut.unstaged.len(), cut.unstaged_total), (2000, 2001));
    let ends = [&cut.unstaged[0], &cut.unstaged[1], &cut.unstaged[1999]];
    let paths = ends.map(|f| f.path.as_str());
    assert_eq!(paths, ["0 tracked", "a", "u996"]);

    let in_index = oracle(&repo).0;
    assert_eq!((in_index.len(), cut.staged_total), (2002, 2002));
    assert_eq!(rows(&cut.staged), in_index[..2000]);
    for file in [&cut.staged[0], &cut.staged[1999]] {
        let diff = staged(&repo.root, &file.path).expect("diff");
        assert_eq!(diff.old_path, file.old_path, "{}", file.path);
    }
}

#[test]
fn ignored_files_stay_out_and_tracked_ones_stay_in() {
    let repo = Repo::with(&["kept.log", "dir/kept"]);
    repo.write(".git/info/exclude", "excluded\n");
    repo.write(".gitignore", "*.log\nbuild/\n!yes.log\n");
    repo.write("dir/.gitignore", "below\nkept\n");
    repo.commit("ignores");
    for path in [
        "excluded",
        "no.log",
        "build/out",
        "build/deep/out",
        "dir/below",
    ] {
        repo.write(path, "ignored\n");
    }
    repo.write("yes.log", "y\n");
    repo.write("kept.log", "new\n");
    repo.write("dir/kept", "new\n");
    check(
        &repo.list(),
        &[],
        &[
            ("dir/kept", None, Modified),
            ("kept.log", None, Modified),
            ("yes.log", None, Untracked),
        ],
    );
}

/// Every file below "folder" with its bytes.
fn snapshot(folder: &Path, into: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in std::fs::read_dir(folder).expect("read") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            snapshot(&path, into);
        } else {
            let bytes = std::fs::read(&path).expect("file");
            into.push((path, bytes));
        }
    }
}

#[test]
fn nothing_under_the_git_folder_is_written_and_a_submodule_is_listed() {
    let other = Repo::with(&["a"]);
    let repo = Repo::with(&["same"]);
    let url = other.root.to_str().expect("path");
    let allow = "protocol.file.allow=always";
    repo.git(&["-c", allow, "submodule", "add", "-q", url, "mod"]);
    repo.commit("module");
    for name in ["core.untrackedCache", "core.splitIndex", "core.fsmonitor"] {
        repo.git(&["config", name, "true"]);
    }
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(9);
    for path in ["same", "mod/a"] {
        let same = std::fs::File::options()
            .write(true)
            .open(repo.root.join(path));
        same.expect("open").set_modified(old).expect("time");
    }
    repo.write("untracked/file", "u\n");
    // A file to read a second time, and one that differs in line endings only.
    repo.git(&["config", "core.autocrlf", "true"]);
    repo.write("same", &body("same").replace('\n', "\r\n"));
    let (mut before, mut after) = (Vec::new(), Vec::new());
    snapshot(&repo.root.join(".git"), &mut before);
    check(&repo.list(), &[], &[("untracked/file", None, Untracked)]);
    snapshot(&repo.root.join(".git"), &mut after);
    before.sort();
    after.sort();
    let paths = |s: &[(PathBuf, Vec<u8>)]| s.iter().map(|f| f.0.clone()).collect::<Vec<_>>();
    assert_eq!(paths(&before), paths(&after));
    for (was, is) in before.iter().zip(&after) {
        assert!(was.1 == is.1, "written: {}", was.0.display());
    }
    // Another git holding the lock does not stop the list.
    repo.write(".git/index.lock", "");
    check(&repo.list(), &[], &[("untracked/file", None, Untracked)]);
    // A changed submodule is listed, whatever the settings say.
    repo.git(&["config", "diff.ignoreSubmodules", "all"]);
    repo.git(&["config", "submodule.mod.ignore", "all"]);
    repo.write("mod/a", "new\n");
    check(
        &repo.list(),
        &[],
        &[("mod", None, Modified), ("untracked/file", None, Untracked)],
    );
}

#[test]
fn a_change_of_line_endings_that_git_will_not_stage_is_left_out() {
    let repo = Repo::with(&["sub/endings only", "sub/é real", "sub/staged too"]);
    repo.write("sub/staged too", "new\n");
    repo.git(&["add", "-A"]);
    repo.git(&["config", "core.autocrlf", "true"]);
    let crlf = |text: String| text.replace('\n', "\r\n");
    repo.write("sub/endings only", &crlf(body("sub/endings only")));
    repo.write("sub/é real", &crlf(body("sub/é real") + "more\n"));
    repo.write("sub/staged too", "new\r\n");
    let changed = changed_files(&repo.root.join("sub")).expect("list");
    check(
        &changed,
        &[("sub/staged too", None, Modified)],
        &[("sub/é real", None, Modified)],
    );
    all_accepted(&repo.root, &changed);
}
