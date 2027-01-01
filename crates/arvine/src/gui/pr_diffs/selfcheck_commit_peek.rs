//! The diff peek for the files of a recent commit, driven without a window.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use arvine_mux::git::FileDiffStat;
use arvine_mux::history::{Commit, CommitChanges};

use super::*;
use crate::gui::commits::{Commits, Job, Line, Loaded};

fn id(n: usize) -> String {
    format!("{n:040x}")
}

/// A pull request file and a commit file of the same path.
fn pair() -> (Option<FileId>, Option<FileId>) {
    (Some((1, "x".into())), Some(commit_file(&id(1), "x")))
}

fn switch(d: &mut PrDiffs, to: &Option<FileId>) {
    let timer = d.aim(to.clone()).expect("delayed switch");
    assert!(d.settle(timer));
    assert_eq!(&d.peek, to);
}

#[test]
fn the_two_lists_never_share_a_target() {
    let (pr, commit) = pair();
    assert_ne!(pr, commit);
    assert_eq!(pr.as_ref().and_then(as_commit), None);
    let parts = commit.as_ref().and_then(as_commit);
    assert_eq!(parts, Some((id(1).as_str(), "x")));
    assert_ne!(commit, Some(commit_file(&id(2), "x")));

    let mut d = PrDiffs::default();
    d.aim(pr.clone());
    switch(&mut d, &commit);
    assert!(d.peeks_commit_file(&id(1), "x"));
    assert!(!d.peeks_commit_file(&id(2), "x") && !d.peeks_commit_file(&id(1), "y"));
    switch(&mut d, &pr);
    assert!(!d.peeks_commit_file(&id(1), "x"));

    d.over_commit_file(&id(1), "x");
    assert_eq!(d.over_row, commit);
}

#[test]
fn each_list_judges_only_its_own_targets() {
    let (pr, commit) = pair();
    let repo = Path::new("one");

    let mut d = PrDiffs::default();
    d.aim(commit.clone());
    d.retain(repo, &[]);
    assert_eq!(d.peek, commit, "a commit's file has no pull request");
    d.retain_commits(|i, p| i == id(1) && p == "x");
    assert_eq!(d.peek, commit);
    d.retain_commits(|_, _| false);
    assert!(!d.peek_open());

    // A switch still waiting must not bring a gone file back.
    let mut d = PrDiffs::default();
    d.aim(commit.clone());
    let timer = d.aim(Some(commit_file(&id(2), "x"))).expect("delayed");
    d.retain(repo, &[]);
    d.retain_commits(|i, _| i == id(1));
    assert!(!d.settle(timer));
    assert_eq!(d.peek, commit);

    // A pull request peek stays, and so does its pending switch to a live commit file.
    let mut d = PrDiffs::default();
    d.aim(pr.clone());
    d.retain_commits(|_, _| false);
    assert_eq!(d.peek, pr);
    let timer = d.aim(commit.clone()).expect("delayed");
    d.retain_commits(|_, _| true);
    assert!(d.settle(timer));
    assert_eq!(d.peek, commit);
    let timer = d.aim(pr.clone()).expect("delayed");
    d.retain_commits(|_, _| false);
    assert!(!d.settle(timer) && !d.peek_open(), "reopened");
}

fn listed(ns: &[usize]) -> Loaded {
    let commit = |n: &usize| Commit {
        id: id(*n),
        short_id: format!("s{n}"),
        author: "ann".into(),
        time: 1_700_000_000,
        subject: format!("subject {n}"),
        merge: false,
    };
    Loaded::List(Ok(ns.iter().map(commit).collect()))
}

fn changes(paths: &[&str]) -> Loaded {
    let file = |path: &&str| FileDiffStat {
        path: path.to_string(),
        insertions: 1,
        deletions: 0,
    };
    Loaded::Changes(Ok(CommitChanges {
        message: "m".into(),
        files: paths.iter().map(file).collect(),
        diff: Ok(String::new()),
    }))
}

struct Tab {
    ws: u64,
    dir: &'static str,
    at: Instant,
}

impl Tab {
    fn sync(&self, c: &mut Commits) -> Vec<Job> {
        let tab = Some((self.ws, Path::new(self.dir)));
        c.sync(tab, Some((self.ws, self.at)), true)
    }

    fn shows(&self, c: &Commits, expanded: bool, n: usize, path: &str) -> bool {
        c.shows_file((self.ws, Path::new(self.dir)), expanded, &id(n), path)
    }
}

fn open(c: &mut Commits, tab: &Tab, n: usize, paths: &[&str]) {
    c.toggle(&id(n));
    let job = tab.sync(c).pop().expect("load");
    c.finish(&job, changes(paths));
}

const ALL: [usize; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

/// A list of ten commits with commit 1 open, holding the file "x\ty".
fn opened() -> (Commits, Tab) {
    let tab = Tab {
        ws: 1,
        dir: "a",
        at: Instant::now(),
    };
    let mut c = Commits::default();
    let job = tab.sync(&mut c).pop().expect("list");
    c.finish(&job, listed(&ALL));
    open(&mut c, &tab, 1, &["x\ty"]);
    (c, tab)
}

fn relist(c: &mut Commits, tab: &mut Tab, loaded: Loaded) {
    tab.at += std::time::Duration::from_secs(30);
    let job = tab.sync(c).pop().expect("list");
    c.finish(&job, loaded);
}

#[test]
fn a_file_is_shown_only_while_its_row_is_drawn() {
    let (mut c, mut tab) = opened();
    assert!(tab.shows(&c, false, 1, "x\ty"));
    assert_eq!(c.file_row(0), Some((id(1).as_str(), "x\ty")));
    assert_eq!(c.file_row(1), None);
    let drawn = c.lines(false).into_iter().find_map(|l| match l {
        Line::File(f) => Some(f.path),
        _ => None,
    });
    assert_ne!(
        drawn.as_deref(),
        Some("x\ty"),
        "the row shows a cleaned path"
    );
    assert!(!tab.shows(&c, false, 1, "other"));
    assert!(!tab.shows(&c, false, 2, "x\ty"), "not the open commit");
    for (ws, dir) in [(2, "a"), (1, "b")] {
        let other = Tab { ws, dir, ..tab };
        assert!(!other.shows(&c, false, 1, "x\ty"), "another tab or folder");
    }

    relist(&mut c, &mut tab, listed(&ALL));
    assert!(tab.shows(&c, false, 1, "x\ty"), "a refresh keeps it");
    // Pushed below the preview: drawn only after "Show all".
    relist(&mut c, &mut tab, listed(&[11, 12, 13, 14, 15, 1]));
    assert!(!tab.shows(&c, false, 1, "x\ty"));
    assert!(tab.shows(&c, true, 1, "x\ty"));
    relist(&mut c, &mut tab, listed(&[2]));
    assert!(!tab.shows(&c, true, 1, "x\ty"), "left the list");

    let (mut c, mut tab) = opened();
    relist(&mut c, &mut tab, Loaded::List(Err("boom".into())));
    assert!(!tab.shows(&c, true, 1, "x\ty"), "the list failed");

    let (mut c, tab) = opened();
    c.toggle(&id(1));
    assert!(!tab.shows(&c, false, 1, "x\ty"), "closed");
    assert_eq!(c.file_row(0), None);

    let (mut c, tab) = opened();
    for n in 2..=9 {
        open(&mut c, &tab, n, &["f"]);
    }
    c.toggle(&id(1));
    assert!(!tab.shows(&c, true, 1, "x\ty"), "dropped from the cache");

    let (mut c, tab) = opened();
    let other = Tab { ws: 2, ..tab };
    other.sync(&mut c);
    assert!(!tab.shows(&c, false, 1, "x\ty"), "the tab changed");
}

fn text(lines: &[ParsedDiffLine]) -> Vec<&str> {
    lines.iter().map(|l| l.text.as_str()).collect()
}

/// One muted line with no line numbers, and nothing of any diff.
fn is_words(lines: &[ParsedDiffLine]) -> bool {
    matches!(lines, [l] if l.kind == DiffLineKind::Meta
        && l.old_line.is_none() && l.new_line.is_none() && !l.text.trim().is_empty())
}

#[test]
fn what_cannot_be_shown_is_said_in_words() {
    let patch = Ok(split_files(
        "diff --git a/a b/a\n@@ -0,0 +1 @@\n+A\n\
         diff --git a/n\u{fffd} b/n\u{fffd}\n@@ -0,0 +1 @@\n+ONE OF TWO\n",
    ));
    assert!(text(&commit_lines(&patch, "a")).contains(&"+A"));
    for path in ["b", "a ", "A", "", "n\u{fffd}"] {
        let got = commit_lines(&patch, path);
        assert!(is_words(&got), "{path:?}: {got:?}");
    }
    let large = Err("Diff too large to preview\n(over 2 MiB)".to_string());
    let got = commit_lines(&large, "a");
    assert!(is_words(&got));
    assert_eq!(text(&got), ["Diff too large to preview (over 2 MiB)"]);
}

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempfile::tempdir().expect("tempdir"));
        repo.git(&["init", "-q"]);
        // Odd names go straight into the index, never onto the disk.
        repo.git(&["config", "core.protectNTFS", "false"]);
        repo.git(&["config", "user.email", "t@example.com"]);
        repo.git(&["config", "user.name", "t"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(self.0.path())
            .args(args)
            .output()
            .expect("run git");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "git {args:?}: {err}");
        String::from_utf8_lossy(&out.stdout).trim_end().to_string()
    }

    fn blob(&self, content: &str) -> String {
        std::fs::write(self.0.path().join("scratch"), content).expect("write");
        self.git(&["hash-object", "-w", "--no-filters", "scratch"])
    }

    fn put(&self, mode: &str, path: &str, content: &str) {
        let entry = format!("{mode},{},{path}", self.blob(content));
        self.git(&["update-index", "--add", "--cacheinfo", &entry]);
    }

    fn commit(&self) {
        self.git(&["commit", "-q", "--allow-empty", "-m", "c"]);
    }

    /// Opens the newest commit the way the view does.
    fn open_head(&self) -> Commits {
        let mut c = Commits::default();
        let tab = Some((1, self.0.path()));
        let job = c.sync(tab, None, true).pop().expect("list");
        c.finish(&job, job.run());
        c.toggle(&self.git(&["rev-parse", "HEAD"]));
        let job = c.sync(tab, None, true).pop().expect("changes");
        let (loaded, patch) = job.run_and_split();
        c.finish(&job, loaded);
        c.keep_patch(&job, patch);
        c
    }
}

/// The path and peek text of every file row of the open commit.
fn peeks(c: &Commits) -> Vec<(String, Vec<String>)> {
    let row = |(id, path): (&str, &str)| {
        let patch = c.patch_of(id).expect("kept");
        let lines = commit_lines(patch, path);
        let lines = lines.iter().map(|l| l.text.clone()).collect();
        (path.to_string(), lines)
    };
    (0..).map_while(|n| c.file_row(n)).map(row).collect()
}

fn added(lines: &[String]) -> Vec<&str> {
    lines
        .iter()
        .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
        .map(String::as_str)
        .collect()
}

#[test]
fn every_odd_name_peeks_at_its_own_diff() {
    let names = [
        "plain",
        "a b/c b/d",
        "q\"uote",
        "back\\slash",
        "back\\ttab",
        "tab\there",
        "new\nline",
        "ctl\u{1}byte",
        "del\u{7f}byte",
        "esc\u{1b}byte",
        "cr\rbyte",
        "trail ",
        "caf\u{e9}",
        "x \"b/y",
    ];
    let repo = Repo::new();
    repo.commit();
    for (n, name) in names.iter().enumerate() {
        repo.put("100644", name, &format!("MARK {n}\n"));
    }
    repo.commit();
    let got = peeks(&repo.open_head());
    assert_eq!(got.len(), names.len());
    let mut bad = Vec::new();
    for (path, lines) in &got {
        let n = names.iter().position(|name| name == path);
        let want = n.map(|n| format!("+MARK {n}"));
        if added(lines) != [want.as_deref().unwrap_or("unknown path")] {
            bad.push((path, lines));
        }
    }
    assert!(bad.is_empty(), "wrong or missing diff: {bad:#?}");
}

#[test]
fn renames_type_changes_binary_and_mode_only() {
    let repo = Repo::new();
    let body = "1\n2\n3\n4\n5\n6\n7\n8\n";
    repo.put("100644", "old\tname", body);
    repo.put("100644", "typed", "was a file\n");
    repo.put("100644", "bin", "a\0b");
    repo.put("100644", "mode", "same\n");
    repo.put("100644", "moved", "still the same\n");
    repo.commit();
    repo.git(&["update-index", "--force-remove", "old\tname", "moved"]);
    repo.put("100644", "new name", &format!("{body}RENAMED\n"));
    repo.put("120000", "typed", "target");
    repo.put("100644", "bin", "a\0c");
    repo.put("100755", "mode", "same\n");
    repo.put("100644", "dir b/moved", "still the same\n");
    repo.commit();
    let got = peeks(&repo.open_head());
    let of = |path: &str| {
        let row = got.iter().find(|(p, _)| p == path);
        &row.unwrap_or_else(|| panic!("no row {path}: {got:?}")).1
    };
    assert_eq!(added(of("new name")), ["+RENAMED"]);
    assert_eq!(added(of("typed")), ["+target"]);
    assert!(of("typed").contains(&"-was a file".to_string()));
    let has = |path: &str, start: &str| of(path).iter().any(|l| l.starts_with(start));
    assert!(has("bin", "Binary files"), "{got:?}");
    assert!(
        has("mode", "old mode") && has("mode", "new mode"),
        "{got:?}"
    );
    assert!(has("dir b/moved", "rename to"), "{got:?}");
}

#[test]
fn a_diff_over_the_limit_says_so_for_every_file() {
    let repo = Repo::new();
    repo.commit();
    repo.put("100644", "big", &"0123456789abcdef\n".repeat(150_000));
    repo.put("100644", "small", "s\n");
    repo.commit();
    let got = peeks(&repo.open_head());
    assert_eq!(got.len(), 2);
    for (path, lines) in got {
        assert!(
            lines.len() == 1 && lines[0].contains("2 MiB"),
            "{path}: {lines:?}"
        );
    }
}

#[test]
fn a_load_without_a_parsed_diff_still_lists_and_says_so() {
    let (c, _) = opened();
    let got = peeks(&c);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1.len(), 1);
}

type Targets = (Option<FileId>, Option<Option<FileId>>);

fn targets(d: &PrDiffs) -> Targets {
    (d.peek.clone(), d.pending.clone())
}

fn each_target(t: &Targets) -> impl Iterator<Item = &FileId> {
    t.0.iter().chain(t.1.iter().flatten())
}

/// Every order of five moves. \`files\` are what the pointer can aim at.
fn run_moves(files: &[Option<FileId>], moves: &[usize], mut check: impl FnMut(usize, &PrDiffs)) {
    let mut d = PrDiffs::default();
    let mut timers = vec![0];
    for (step, m) in moves.iter().enumerate() {
        match *m {
            0..=3 => timers.extend(d.aim(files[*m].clone())),
            4 => _ = d.settle(*timers.last().expect("timer")),
            5 => _ = d.settle(timers[timers.len() / 2]),
            _ => _ = d.close_peek(),
        }
        check(step, &d);
    }
}

fn orders(moves: usize) -> impl Iterator<Item = [usize; 5]> {
    (0..moves.pow(5)).map(move |n| [0, 1, 2, 3, 4].map(|i| n / moves.pow(i) % moves))
}

#[test]
fn commit_targets_move_exactly_like_pull_request_files() {
    let pr = |p: &str| Some((1, p.to_string()));
    let old = [None, pr("x"), pr("y"), pr("z")];
    let new = [
        None,
        pr("x"),
        Some(commit_file(&id(1), "x")),
        Some(commit_file(&id(2), "x")),
    ];
    let as_old = |id: &FileId| {
        let n = new
            .iter()
            .position(|f| f.as_ref() == Some(id))
            .expect("known");
        old[n].clone().expect("a file")
    };
    let mut run = 0;
    for moves in orders(7) {
        let mut want = Vec::new();
        run_moves(&old, &moves, |_, d| want.push(targets(d)));
        run_moves(&new, &moves, |step, d| {
            let (peek, pending) = targets(d);
            let got = (
                peek.as_ref().map(as_old),
                pending.map(|p| p.as_ref().map(as_old)),
            );
            assert_eq!(got, want[step], "{moves:?} at {step}");
        });
        run += 1;
    }
    assert_eq!(run, 16807);
}

#[test]
fn after_a_retain_no_gone_file_is_open_or_waiting() {
    let pr = Some((1, "x".to_string()));
    let files = [
        None,
        pr,
        Some(commit_file(&id(1), "x")),
        Some(commit_file(&id(2), "x")),
    ];
    let mut checked = 0;
    for moves in orders(7) {
        let mut states = Vec::new();
        run_moves(&files, &moves, |_, d| states.push(targets(d)));
        let (peek, pending) = states.pop().expect("state");
        // Which commits still have their row; the pull request is judged by \`retain\`.
        for live in [&[][..], &[1], &[2], &[1, 2]] {
            let shows = |i: &str, _: &str| live.iter().any(|n| i == id(*n));
            let alive = |f: &FileId| as_commit(f).is_none_or(|(i, p)| shows(i, p));
            let mut d = PrDiffs {
                peek: peek.clone(),
                pending: pending.clone(),
                ..Default::default()
            };
            d.retain_commits(shows);
            let now = targets(&d);
            assert!(each_target(&now).all(alive), "{moves:?} {live:?}: {now:?}");
            if peek.as_ref().is_none_or(alive) {
                assert_eq!(now.0, peek, "{moves:?} {live:?}: a live peek moved");
                let waiting = pending.clone().filter(|p| p.as_ref().is_none_or(alive));
                assert_eq!(now.1, waiting, "{moves:?} {live:?}: a live switch dropped");
            } else {
                assert_eq!(now, (None, None), "{moves:?} {live:?}");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 16807 * 4);
}

const PIECES: [&str; 16] = [
    "a",
    " ",
    "\t",
    "\n",
    "\r",
    "\"",
    "\\",
    " b/",
    " \"b/",
    "\\\"",
    "\u{e9}",
    "\u{1}",
    "\u{7f}",
    "a/",
    " => ",
    "rename to ",
];

/// Kinds of change, each made to one file of every odd name.
const KINDS: [&str; 8] = [
    "add",
    "modify",
    "delete",
    "edit-move",
    "move",
    "mode",
    "binary",
    "type",
];

fn git_with_input(repo: &Repo, args: &[&str], input: &str) -> String {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new("git")
        .current_dir(repo.0.path())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("run git");
    let mut stdin = child.stdin.take().expect("stdin");
    let input = input.to_string();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output().expect("git ends");
    writer.join().expect("writer").expect("write");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Puts (mode, path, content) into the index at once; mode "0" removes the path.
fn stage(repo: &Repo, entries: &[(&str, String, String)]) {
    let mut names = String::new();
    for (n, (_, _, content)) in entries.iter().enumerate() {
        let name = format!("scratch{n}");
        std::fs::write(repo.0.path().join(&name), content).expect("write");
        names.push_str(&name);
        names.push('\n');
    }
    let hashes = git_with_input(
        repo,
        &["hash-object", "-w", "--no-filters", "--stdin-paths"],
        &names,
    );
    let info: String = entries
        .iter()
        .zip(hashes.lines())
        .map(|((mode, path, _), hash)| format!("{mode} {hash}\t{path}\0"))
        .collect();
    git_with_input(repo, &["update-index", "-z", "--index-info"], &info);
}

#[test]
fn many_odd_names_in_every_kind_of_change() {
    let odd: Vec<String> = PIECES
        .iter()
        .flat_map(|p| PIECES.iter().map(move |q| format!("n{p}{q}z")))
        // Git on Windows refuses two backslashes in a row and one that starts a name.
        .filter(|name| !name.contains("\\\\") && !name.contains("/\\"))
        .collect();
    let body = |n: usize| -> String { (0..8).map(|k| format!("file {n} line {k}\n")).collect() };
    let (mut before, mut after) = (Vec::new(), Vec::new());
    // The path of each changed file afterwards, its number and its kind.
    let mut wanted = Vec::new();
    // One kind per name, turning so that every piece meets every kind.
    for (n, name) in odd.iter().enumerate() {
        let kind = &KINDS[(n / PIECES.len() + n % PIECES.len()) % KINDS.len()];
        let path = format!("{kind}{n}/{name}");
        let to = format!("{kind}{n}/to {name}");
        let marked = format!("{}MARK {n}\n", body(n));
        let gone = ("0", path.clone(), String::new());
        let binary = |end: &str| format!("{n}\0{end}");
        let (old, new, now) = match *kind {
            "add" => (None, vec![("100644", path.clone(), marked)], path),
            "modify" => (Some(body(n)), vec![("100644", path.clone(), marked)], path),
            "delete" => (Some(body(n)), vec![gone], path),
            "edit-move" => (
                Some(body(n)),
                vec![gone, ("100644", to.clone(), marked)],
                to,
            ),
            "move" => (
                Some(body(n)),
                vec![gone, ("100644", to.clone(), body(n))],
                to,
            ),
            "mode" => (Some(body(n)), vec![("100755", path.clone(), body(n))], path),
            "binary" => (
                Some(binary("a")),
                vec![("100644", path.clone(), binary("b"))],
                path,
            ),
            _ => (
                Some(body(n)),
                vec![("120000", path.clone(), format!("target {n}"))],
                path,
            ),
        };
        before.extend(old.map(|content| ("100644", format!("{kind}{n}/{name}"), content)));
        after.extend(new);
        wanted.push((now, n, *kind));
    }
    let repo = Repo::new();
    stage(&repo, &before);
    repo.commit();
    stage(&repo, &after);
    repo.commit();
    let head = repo.git(&["rev-parse", "HEAD"]);
    let changes = arvine_mux::history::commit_changes(repo.0.path(), &head).expect("changes");
    let patch = Ok(split_files(&changes.diff.expect("under the limit")));
    assert_eq!(wanted.len(), 16 * 16 - 8);
    assert_eq!(changes.files.len(), wanted.len());

    let mut bad = Vec::new();
    for (path, n, kind) in &wanted {
        assert!(
            changes.files.iter().any(|f| f.path == *path),
            "git lists {path:?}"
        );
        let lines = commit_lines(&patch, path);
        let hunks: Vec<_> = lines
            .iter()
            .filter(|l| matches!(l.kind, DiffLineKind::Added | DiffLineKind::Removed))
            .map(|l| l.text.clone())
            .collect();
        let meta = |start: &str| lines.iter().any(|l| l.text.starts_with(start));
        let removed: Vec<_> = (0..8).map(|k| format!("-file {n} line {k}")).collect();
        let ok = match *kind {
            "add" => hunks.len() == 9 && hunks.contains(&format!("+MARK {n}")),
            "modify" | "edit-move" => hunks == [format!("+MARK {n}")],
            "delete" => hunks == removed,
            "move" => hunks.is_empty() && meta("rename from ") && meta("rename to "),
            "mode" => hunks.is_empty() && meta("old mode ") && meta("new mode "),
            "binary" => hunks.is_empty() && meta("Binary files "),
            _ => hunks.contains(&format!("+target {n}")) && hunks.contains(&removed[0]),
        };
        if !ok {
            bad.push((path, kind, text(&lines).join(" | ")));
        }
    }
    let first: Vec<_> = bad.iter().take(12).collect();
    assert!(bad.is_empty(), "{} wrong: {first:#?}", bad.len());
}

#[test]
fn rows_and_their_paths_stay_in_step_up_to_the_limit() {
    let (mut c, tab) = opened();
    let paths: Vec<String> = (0..150)
        .map(|n| {
            format!(
                "{n}/{}\u{202e}\t{n}",
                "d".repeat(if n % 2 == 0 { 400 } else { 3 })
            )
        })
        .collect();
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    open(&mut c, &tab, 2, &refs);
    let rows: Vec<String> = c
        .lines(false)
        .into_iter()
        .filter_map(|l| match l {
            Line::File(f) => Some(f.path),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 100);
    for (n, path) in paths.iter().enumerate() {
        let row = rows.get(n);
        assert_eq!(
            c.file_row(n).map(|(_, p)| p),
            row.map(|_| path.as_str()),
            "row {n}"
        );
        assert_eq!(tab.shows(&c, false, 2, path), row.is_some(), "row {n}");
        if let Some(row) = row {
            assert_eq!(*row, clean_path(path), "row {n}");
        }
    }
}

#[test]
fn a_late_diff_of_another_tab_is_not_kept() {
    let (mut c, tab) = opened();
    c.toggle(&id(2));
    let late = tab.sync(&mut c).pop().expect("load");
    let other = Tab { ws: 2, ..tab };
    let list = other.sync(&mut c).pop().expect("list");
    c.finish(&late, changes(&["f"]));
    c.keep_patch(&late, Some(Err("late".into())));
    assert!(c.patch_of(&id(2)).is_none());
    c.keep_patch(&list, Some(Err("not a commit".into())));
    c.keep_patch(&late, None);
    assert!(
        matches!(c.patch_of(&id(1)), Some(Ok(_))),
        "commit 1 keeps its own"
    );
}
