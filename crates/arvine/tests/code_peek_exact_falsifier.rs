//! Regressions: what Code Peek shows of a held command is what that command lands: the same
//! change per file, the same content, and a note for whatever the rows cannot show.
//! The modules are private, so they are compiled here against a stub parent.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use arvine::{opener, shim, terminal_input, theme};
use arvine_mux::review::ReviewKind;
use arvine_mux::workspace::WorkspaceManager;

#[path = "."]
mod gui {
    pub mod tooltips {
        use gpui::{AnyView, App, AppContext, Empty, Window};

        pub fn tip(_: crate::theme::Theme, _: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
            |_, cx| cx.new(|_| Empty).into()
        }
    }

    pub mod wiring {
        use super::diff_view::ParsedDiffLine;
        use gpui::{AnyView, App, Window};
        use std::rc::Rc;

        pub fn changed_lines(_: &[ParsedDiffLine]) -> Rc<Vec<ParsedDiffLine>> {
            Rc::default()
        }

        pub fn peek_tip(
            t: crate::theme::Theme,
            path: String,
            _: Rc<Vec<ParsedDiffLine>>,
        ) -> impl Fn(&mut Window, &mut App) -> AnyView {
            super::tooltips::tip(t, path)
        }
    }

    pub struct ArvineView {
        pub theme: crate::theme::Theme,
        pub selected_diff_file: Option<String>,
        pub diff_tab: diff_view::DiffTab,
    }

    #[path = "../src/gui/icons.rs"]
    mod icons;

    #[path = "../src/gui/diff_view.rs"]
    pub mod diff_view;

    #[path = "../src/gui/code_peek_diff.rs"]
    mod code_peek_diff;

    #[path = "../src/gui/code_peek.rs"]
    mod code_peek;

    /// One file as the workspace draws it.
    #[derive(Debug, Clone)]
    pub struct Shown {
        pub change: String,
        pub notes: Vec<String>,
        /// Rows said not to be shown.
        pub hidden: usize,
        /// Old text, new text, tinted.
        pub rows: Vec<(Option<String>, Option<String>, bool)>,
    }

    impl Shown {
        pub fn new_text(&self) -> String {
            let new = self.rows.iter().filter_map(|r| r.1.as_ref());
            new.map(|l| format!("{l}\n")).collect()
        }
    }

    pub type Files = std::collections::BTreeMap<String, Shown>;

    fn shown(loaded: code_peek_diff::Loaded) -> Files {
        let file = |f: code_peek_diff::FileView| Shown {
            change: format!("{:?}", f.change),
            notes: f.notes,
            hidden: f.hidden,
            rows: f
                .rows
                .into_iter()
                .map(|(o, n)| {
                    let tinted = o.iter().chain(&n).any(|c| c.changed);
                    (o.map(|c| c.text), n.map(|c| c.text), tinted)
                })
                .collect(),
        };
        let files = loaded.files.into_iter();
        files.map(|(path, f)| (path, file(f))).collect()
    }

    pub fn commit(cwd: &std::path::Path, argv: &[String], snapshot: String) -> Files {
        let job = code_peek::Job::Diff {
            id: 1,
            kind: arvine_mux::review::ReviewKind::GitCommit,
            cwd: cwd.to_path_buf(),
            argv: argv.to_vec(),
            snapshot,
        };
        match code_peek::run_job(job) {
            code_peek::Done::Diff { files, .. } => files.map(shown).unwrap_or_default(),
            other => panic!("{other:?}"),
        }
    }

    pub fn merge(cwd: &std::path::Path, argv: &[String], snapshot: &str) -> Result<Files, String> {
        let kind = arvine_mux::review::ReviewKind::GhPrMerge;
        code_peek_diff::load(kind, cwd, argv, snapshot).map(shown)
    }

    /// What the pane is told once the command is released against `snapshot`.
    pub fn release(cwd: &std::path::Path, argv: &[String], snapshot: String) -> String {
        let job = code_peek::Job::Run {
            id: 3,
            pane: 1,
            kind: arvine_mux::review::ReviewKind::GitCommit,
            cwd: cwd.to_path_buf(),
            argv: argv.to_vec(),
            snapshot,
            shims: "none".into(),
        };
        match code_peek::run_job(job) {
            code_peek::Done::Tell { text, .. } => text,
            other => panic!("{other:?}"),
        }
    }
}

fn run(repo: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .expect("run git");
    out.status.success().then_some(out.stdout)
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = run(repo, args).unwrap_or_else(|| panic!("git {args:?}"));
    String::from_utf8_lossy(&out).into_owned()
}

fn write(repo: &Path, file: &str, text: impl AsRef<[u8]>) {
    std::fs::write(repo.join(file), text).expect("write");
}

fn init(repo: &Path, files: &[(&str, &[u8])]) {
    git(repo, &["init", "-q", "-b", "main"]);
    for (key, value) in [
        ("user.name", "t"),
        ("user.email", "t@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("core.safecrlf", "false"),
    ] {
        git(repo, &["config", key, value]);
    }
    for (file, text) in files {
        write(repo, file, text);
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
}

fn repo_with(files: &[(&str, &[u8])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    init(dir.path(), files);
    dir
}

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(String::from).collect()
}

/// The preview of `line` as queued right now.
fn preview(cwd: &Path, line: &str) -> gui::Files {
    let argv = words(line);
    let snapshot =
        WorkspaceManager::review_snapshot(ReviewKind::GitCommit, cwd, &argv).expect("snapshot");
    gui::commit(cwd, &argv, snapshot)
}

/// Previews `line` in `cwd`, runs it, and reports each file it changed in `repo` whose change
/// or resulting content was shown differently.
fn wrongly_shown(cwd: &Path, repo: &Path, line: &str) -> Vec<String> {
    let files = preview(cwd, line);
    let argv = words(line);
    let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    git(cwd, &args);
    let landed = git(
        repo,
        &["show", "--no-renames", "--name-status", "--format="],
    );
    let landed: BTreeMap<&str, &str> = landed
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(status, path)| (path, status))
        .collect();
    let mut bad = Vec::new();
    for (path, status) in &landed {
        // A rename shown for the new path covers the deletion of the old one.
        let covered = |path: &str| {
            let note = format!("renamed from {path}");
            files.iter().any(|(new, f)| {
                landed.contains_key(new.as_str()) && f.notes.iter().any(|n| n.starts_with(&note))
            })
        };
        let Some(file) = files.get(*path) else {
            if *status != "D" || !covered(path) {
                bad.push(format!("{line}: {status} {path} is not shown"));
            }
            continue;
        };
        let from = file
            .notes
            .iter()
            .find_map(|n| n.strip_prefix("renamed from "))
            .map(|n| n.trim_end_matches(", content unchanged"));
        let right = match file.change.as_str() {
            "Added" => *status == "A",
            "Deleted" => *status == "D",
            "Renamed" => *status == "A" && from.is_some_and(|f| landed.get(f) == Some(&"D")),
            _ => *status == "M",
        };
        if !right {
            bad.push(format!("{line}: {status} {path} shown as {}", file.change));
        }
        let blob = run(repo, &["show", &format!("HEAD:{path}")]).unwrap_or_default();
        let blob = String::from_utf8_lossy(&blob);
        if file.new_text() != blob {
            bad.push(format!("{line}: {path} lands {blob:?}, shown {file:?}"));
        }
    }
    bad
}

const TEXT: &[u8] = b"one\ntwo\nthree\nfour\n";

/// `a` moved to `b` in the index.
fn moved(config: Option<&str>) -> tempfile::TempDir {
    let dir = repo_with(&[("a", TEXT)]);
    if let Some(key) = config {
        git(dir.path(), &["config", key, "false"]);
    }
    git(dir.path(), &["mv", "a", "b"]);
    dir
}

#[test]
fn a_commit_of_only_the_new_path_is_shown_as_an_added_file() {
    let dir = moved(None);
    let files = preview(dir.path(), "git commit -q -m x -- b");
    assert_eq!(files["b"].change, "Added", "{:?}", files["b"]);
}

#[test]
fn every_way_to_commit_a_move_shows_the_change_that_lands() {
    let mut bad = Vec::new();
    for (config, line) in [
        (None, "git commit -q -m x"),
        (None, "git commit -q -m x -- b"),
        (None, "git commit -q -m x -- a"),
        (None, "git commit -q -m x -- a b"),
        (Some("diff.renames"), "git commit -q -m x -- b"),
        (Some("status.renames"), "git commit -q -m x -- a"),
    ] {
        let dir = moved(config);
        bad.extend(wrongly_shown(dir.path(), dir.path(), line));
    }
    // Edited too, so the rows of a wrong pairing hide the kept lines.
    let dir = moved(None);
    write(dir.path(), "b", [TEXT, b"five\n"].concat());
    let line = "git commit -q -m x -- b";
    bad.extend(wrongly_shown(dir.path(), dir.path(), line));
    assert!(bad.is_empty(), "{bad:#?}");
}

/// With renames off, the review lists the old path as its own file to approve.
#[test]
fn every_listed_file_of_a_move_has_a_preview() {
    let mut bad = Vec::new();
    for (config, line) in [
        (None, "git commit -m x -- a"),
        (Some("diff.renames"), "git commit -m x"),
        (Some("status.renames"), "git commit -m x"),
    ] {
        let dir = moved(config);
        let files = preview(dir.path(), line);
        if !files.contains_key("a") {
            bad.push(format!("{config:?} {line}: {:?}", files.keys()));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Text far to the right on one line.
fn long(end: &str) -> String {
    format!("{}{end}\n", "x".repeat(5000))
}

#[test]
fn a_cut_line_is_said_to_be_cut() {
    let dir = repo_with(&[("a", long("old").as_bytes())]);
    write(dir.path(), "a", long("evil"));
    git(dir.path(), &["add", "a"]);
    let file = &preview(dir.path(), "git commit -m x")["a"];
    let whole = file.new_text().contains("evil");
    assert!(whole || !file.notes.is_empty(), "cut without a word");
}

#[test]
fn no_change_shape_hides_the_end_of_a_line() {
    let mut bad = Vec::new();
    for shape in ["modified", "added", "deleted", "context", "moved"] {
        let dir = repo_with(&[("a", long("evil").as_bytes()), ("k", TEXT)]);
        let repo = dir.path();
        match shape {
            "modified" => write(repo, "a", long("evil2")),
            "added" => write(repo, "n", long("evil")),
            "deleted" => std::fs::remove_file(repo.join("a")).unwrap(),
            "context" => write(repo, "a", long("evil") + "more\n"),
            _ => git(repo, &["mv", "a", "n"]).clear(),
        }
        git(repo, &["add", "-A"]);
        for (path, file) in preview(repo, "git commit -m x") {
            let has = |c: &Option<String>| c.as_ref().is_some_and(|c| c.contains("evil"));
            let whole = file.rows.iter().any(|r| has(&r.0) || has(&r.1));
            // `renamed from` alone does not say that anything is missing.
            let said = file.notes.iter().any(|n| !n.starts_with("renamed from"));
            if !whole && !said {
                bad.push(format!("{shape} {path}: notes {:?}", file.notes));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Changed rows of `a` from `old` to `new` whose sides read the same, when no note says why.
fn silent_twins(old: &[u8], new: &[u8]) -> bool {
    let dir = repo_with(&[("a", old)]);
    write(dir.path(), "a", new);
    git(dir.path(), &["add", "a"]);
    let file = &preview(dir.path(), "git commit -m x")["a"];
    file.notes.is_empty() && file.rows.iter().any(|r| r.2 && r.0 == r.1)
}

#[test]
fn a_tab_turned_into_spaces_is_visible() {
    assert!(!silent_twins(b"all:\n\tmake\n", b"all:\n    make\n"));
}

#[test]
fn no_changed_line_reads_the_same_on_both_sides() {
    let mut bad = Vec::new();
    for (what, old, new) in [
        ("tab to spaces", &b"\tx\n"[..], &b"    x\n"[..]),
        ("spaces to tab", b"    x\n", b"\tx\n"),
        ("LF to CRLF", b"x\ny\n", b"x\r\ny\r\n"),
        ("CRLF to LF", b"x\r\ny\r\n", b"x\ny\n"),
        ("final newline removed", b"x\ny\n", b"x\ny"),
        ("final newline added", b"x\ny", b"x\ny\n"),
        ("bytes that are not UTF-8", b"caf\xe9\n", b"caf\xe8\n"),
    ] {
        if silent_twins(old, new) {
            bad.push(what);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

fn says_executable(file: &gui::Shown) -> bool {
    let said = |n: &String| n.contains("100755") || n.contains("executable");
    file.notes.iter().any(said)
}

#[test]
fn a_new_executable_file_is_said_to_be_executable() {
    let dir = repo_with(&[]);
    write(dir.path(), "a", "run\n");
    git(dir.path(), &["add", "a"]);
    git(dir.path(), &["update-index", "--chmod=+x", "a"]);
    let file = &preview(dir.path(), "git commit -m x")["a"];
    assert!(says_executable(file), "{file:?}");
}

#[test]
fn every_change_that_lands_an_executable_says_so() {
    let mut bad = Vec::new();
    for (shape, old, new) in [
        ("added", None, "run\n"),
        ("added empty", None, ""),
        ("mode only", Some("run\n"), "run\n"),
        ("mode and text", Some("run\n"), "run 2\n"),
    ] {
        let dir = repo_with(&[]);
        let repo = dir.path();
        if let Some(old) = old {
            write(repo, "a", old);
            git(repo, &["add", "a"]);
            git(repo, &["commit", "-q", "-m", "old"]);
        }
        write(repo, "a", new);
        git(repo, &["add", "a"]);
        git(repo, &["update-index", "--chmod=+x", "a"]);
        let file = &preview(repo, "git commit -m x")["a"];
        if !says_executable(file) {
            bad.push(format!("{shape}: {:?}", file.notes));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `gh` could not name the PR head, so the snapshot fell back to the checked-out commit.
/// True if the local branch is then shown as the content of the merge `line` names.
fn passes_local_branch_off(line: &str) -> bool {
    let dir = repo_with(&[("a", TEXT)]);
    let repo = dir.path();
    git(repo, &["checkout", "-q", "-b", "topic"]);
    write(repo, "a", "local work, not the PR\n");
    git(repo, &["commit", "-q", "-am", "topic"]);
    let snapshot = format!("local {}", git(repo, &["rev-parse", "HEAD"]));
    gui::merge(repo, &words(line), &snapshot).is_ok_and(|files| {
        let file = files.get("a");
        file.is_some_and(|f| f.new_text().contains("local work") && f.notes.is_empty())
    })
}

#[test]
fn an_unreachable_pr_is_not_shown_as_the_local_branch() {
    assert!(!passes_local_branch_off("gh pr merge 5 --squash"));
}

#[test]
fn no_way_to_name_a_pr_shows_the_local_branch_instead() {
    let mut bad = Vec::new();
    for line in [
        "gh pr merge 5",
        "gh pr merge other-branch",
        "gh pr merge --squash https://invalid.invalid/o/r/pull/5",
        "gh -R invalid.invalid/o/r pr merge 5",
        "gh pr merge --repo invalid.invalid/o/r 5",
    ] {
        if passes_local_branch_off(line) {
            bad.push(line);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `b` staged with one text, holding another in the worktree; `a` changed.
fn staged_and_edited() -> tempfile::TempDir {
    let dir = repo_with(&[("a", TEXT), ("b", TEXT)]);
    write(dir.path(), "b", "staged\n");
    git(dir.path(), &["add", "b"]);
    write(dir.path(), "b", "unstaged\n");
    write(dir.path(), "a", "new a\n");
    dir
}

#[test]
fn a_commit_that_includes_a_path_shows_the_staged_text_of_the_others() {
    let dir = staged_and_edited();
    let files = preview(dir.path(), "git commit -q -m x -i a");
    assert_eq!(files["b"].new_text(), "staged\n");
}

#[test]
fn no_partial_commit_shows_worktree_text_it_does_not_take() {
    let mut bad = Vec::new();
    for line in [
        "git commit -q -m x -i a",
        "git commit -q -m x --include a",
        "git commit -q -m x -- a",
        "git commit -q -m x -a",
    ] {
        let dir = staged_and_edited();
        bad.extend(wrongly_shown(dir.path(), dir.path(), line));
    }
    // The amended commit holds `b`; its newer worktree text is not part of the amend.
    let dir = repo_with(&[("a", TEXT), ("b", TEXT)]);
    write(dir.path(), "b", "committed\n");
    git(dir.path(), &["commit", "-q", "-am", "second"]);
    write(dir.path(), "b", "unstaged\n");
    write(dir.path(), "a", "new a\n");
    let line = "git commit -q --amend -m x -- a";
    bad.extend(wrongly_shown(dir.path(), dir.path(), line));
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A second commit on `b`, then `a` changed.
fn amendable() -> tempfile::TempDir {
    let dir = repo_with(&[("a", TEXT), ("b", TEXT), ("list", b"a\n")]);
    write(dir.path(), "b", "committed\n");
    git(dir.path(), &["commit", "-q", "-am", "second"]);
    write(dir.path(), "a", "new a\n");
    dir
}

#[test]
fn an_abbreviated_amend_shows_the_amended_files() {
    let dir = amendable();
    git(dir.path(), &["add", "a"]);
    let files = preview(dir.path(), "git commit -q --ame -m x");
    assert!(files.contains_key("b"), "{:?}", files.keys());
}

#[test]
fn abbreviated_commit_options_show_what_the_full_ones_do() {
    let mut bad = Vec::new();
    for (line, stage) in [
        ("git commit -q --am -m x", true),
        ("git commit -q --ame -m x", true),
        ("git commit -q --amen -m x", true),
        ("git commit -q -m x --pathspec-from-f=list", false),
        ("git commit -q -m x --pathspec-from-fil list", false),
    ] {
        let dir = amendable();
        if stage {
            git(dir.path(), &["add", "a"]);
        }
        bad.extend(wrongly_shown(dir.path(), dir.path(), line));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Two repositories, both with a staged `a`; the first is where the command is typed.
fn two_repos() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    for name in ["here", "there"] {
        let repo = dir.path().join(name);
        std::fs::create_dir(&repo).unwrap();
        init(&repo, &[("a", TEXT)]);
        write(&repo, "a", format!("{name}\n"));
        git(&repo, &["add", "a"]);
    }
    dir
}

#[test]
fn a_commit_to_another_git_dir_shows_that_repository() {
    let dir = two_repos();
    let line = "git --git-dir=../there/.git --work-tree=../there commit -m x";
    let files = preview(&dir.path().join("here"), line);
    assert_eq!(files["a"].new_text(), "there\n");
}

#[test]
fn every_way_to_name_a_repository_shows_that_repository() {
    let mut bad = Vec::new();
    for line in [
        "git -C ../there commit -q -m x",
        "git --git-dir=../there/.git --work-tree=../there commit -q -m x",
        "git --git-dir ../there/.git --work-tree ../there commit -q -m x",
        "git -C .. --git-dir=there/.git --work-tree=there commit -q -m x",
    ] {
        let dir = two_repos();
        let (here, there) = (dir.path().join("here"), dir.path().join("there"));
        bad.extend(wrongly_shown(&here, &there, line));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Restores coverage: content that moved after the approval is never released.
#[test]
fn moved_content_is_neither_shown_nor_released() {
    let dir = repo_with(&[("a", TEXT)]);
    let repo = dir.path();
    let argv = words("git commit -q -m x");
    write(repo, "a", "reviewed\n");
    git(repo, &["add", "a"]);
    let snapshot =
        || WorkspaceManager::review_snapshot(ReviewKind::GitCommit, repo, &argv).expect("snapshot");
    let reviewed = snapshot();
    write(repo, "a", "moved\n");
    git(repo, &["add", "a"]);
    assert!(gui::commit(repo, &argv, reviewed.clone()).is_empty());
    let text = gui::release(repo, &argv, reviewed);
    assert!(text.contains("changes moved since review"), "{text}");
    assert_eq!(git(repo, &["log", "-1", "--format=%s"]).trim(), "init");
    let text = gui::release(repo, &argv, snapshot());
    assert!(text.contains("git ran"), "{text}");
    assert_eq!(git(repo, &["show", "HEAD:a"]), "moved\n");
}

/// Restores coverage: flags nobody can read give no preview rather than another PR's diff.
#[test]
fn a_merge_with_unreadable_flags_has_no_preview() {
    let dir = repo_with(&[("a", TEXT)]);
    let snapshot = format!("local {}", git(dir.path(), &["rev-parse", "HEAD"]));
    let got = gui::merge(dir.path(), &words("gh pr merge -sd 5"), &snapshot);
    assert!(got.is_err(), "{got:?}");
}

/// `a` holds 1500 lines and moved to `b`, which gains `added` lines ahead of line `at`; the
/// review lists `a` as its own file. Lines of `a` shown, and lines said not to be shown.
fn old_path_of_a_grown_move(added: usize, at: usize) -> (usize, usize) {
    let old: Vec<String> = (0..1500).map(|i| format!("line {i}\n")).collect();
    let more: String = (0..added).map(|i| format!("more {i}\n")).collect();
    let dir = repo_with(&[("a", old.concat().as_bytes())]);
    let repo = dir.path();
    git(repo, &["config", "diff.renames", "false"]);
    git(repo, &["mv", "a", "b"]);
    let new = [old[..at].concat(), more, old[at..].concat()].concat();
    write(repo, "b", new);
    git(repo, &["add", "b"]);
    let files = preview(repo, "git commit -m x");
    assert_eq!(files["b"].change, "Renamed");
    let file = &files["a"];
    (file.rows.len(), file.hidden)
}

#[test]
fn a_moved_file_shown_whole_is_not_said_to_have_more_rows() {
    assert_eq!(old_path_of_a_grown_move(700, 1500), (1500, 0));
}

#[test]
fn the_old_path_of_a_move_counts_only_its_own_hidden_lines() {
    let mut bad = Vec::new();
    for added in [500, 501, 1000] {
        for at in [0, 750, 1500] {
            let (shown, hidden) = old_path_of_a_grown_move(added, at);
            if shown + hidden != 1500 {
                bad.push(format!(
                    "{added} added at {at}: {shown} shown, {hidden} hidden"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
