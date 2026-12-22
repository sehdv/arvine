//! Regressions: Code Peek shows the tree a held commit lands, and only that tree is released,
//! whatever hooks, attributes, submodule settings, index bits or pathspec modes are in play.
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

/// `a` skipped in the worktree, with a staged change unless `staged` is false; `b` changed.
fn skipped(bit: &str, staged: bool, present: bool) -> tempfile::TempDir {
    let dir = repo_with(&[("a", TEXT), ("b", TEXT)]);
    let repo = dir.path();
    if staged {
        write(repo, "a", "staged\n");
        git(repo, &["add", "a"]);
    }
    git(repo, &["update-index", bit, "a"]);
    if present {
        write(repo, "a", "worktree\n");
    } else {
        std::fs::remove_file(repo.join("a")).unwrap();
    }
    write(repo, "b", "new b\n");
    dir
}

#[test]
fn an_included_skip_worktree_file_is_not_shown_as_deleted() {
    let dir = skipped("--skip-worktree", true, false);
    let file = &preview(dir.path(), "git commit -q -m x -i a b")["a"];
    assert_eq!(file.change, "Modified", "{file:?}");
    assert_eq!(file.new_text(), "staged\n");
}

#[test]
fn files_git_skips_in_the_worktree_are_shown_as_they_land() {
    let mut bad = Vec::new();
    for bit in ["--skip-worktree", "--assume-unchanged"] {
        for line in [
            "git commit -q -m x -i a b",
            "git commit -q -m x --include .",
            "git commit -q -m x -- a b",
            "git commit -q -a -m x",
        ] {
            for (staged, present) in [(true, true), (true, false), (false, true)] {
                if bit == "--assume-unchanged" && !present {
                    continue;
                }
                let dir = skipped(bit, staged, present);
                bad.extend(wrongly_shown(dir.path(), dir.path(), line));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Directory `d` replaced by a file of the same name.
fn dir_to_file(stage: bool) -> tempfile::TempDir {
    let dir = repo_with(&[("a", TEXT)]);
    let repo = dir.path();
    std::fs::create_dir(repo.join("d")).unwrap();
    write(repo, "d/x", "x\n");
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "d"]);
    std::fs::remove_dir_all(repo.join("d")).unwrap();
    write(repo, "d", "now a file\n");
    write(repo, "a", "new a\n");
    if stage {
        git(repo, &["add", "-A"]);
    }
    dir
}

#[test]
fn a_directory_turned_into_a_file_is_previewed() {
    let dir = dir_to_file(true);
    let files = preview(dir.path(), "git commit -q -m x -- .");
    assert_eq!(files["d"].new_text(), "now a file\n");
}

#[test]
fn every_way_to_commit_a_directory_turned_into_a_file_is_previewed() {
    let mut bad = Vec::new();
    for (stage, line) in [
        (true, "git commit -q -m x"),
        (true, "git commit -q -a -m x"),
        (false, "git commit -q -a -m x"),
        (true, "git commit -q -m x -- ."),
        (true, "git commit -q -m x -- d"),
        (true, "git commit -q -m x -o a d"),
        (true, "git commit -q -m x -i ."),
        (true, "git commit -q --amend -m x -- ."),
    ] {
        let dir = dir_to_file(stage);
        bad.extend(wrongly_shown(dir.path(), dir.path(), line));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `a` edited, `b` staged with one text and edited to another.
fn edited() -> tempfile::TempDir {
    let dir = repo_with(&[("a", TEXT), ("b", TEXT), ("list", b"a\n")]);
    write(dir.path(), "b", "staged\n");
    git(dir.path(), &["add", "b"]);
    write(dir.path(), "b", "unstaged\n");
    write(dir.path(), "a", "new a\n");
    dir
}

#[test]
fn commit_all_with_literal_pathspecs_is_previewed() {
    let dir = edited();
    let files = preview(dir.path(), "git --literal-pathspecs commit -a -m x");
    assert!(files.contains_key("a"), "{:?}", files.keys());
}

#[test]
fn every_pathspec_mode_of_git_is_previewed() {
    let mut bad = Vec::new();
    for mode in ["literal", "glob", "noglob", "icase"] {
        for rest in ["-a -m x", "-m x -- a", "-m x -i a", "--amend -a -m x"] {
            let dir = edited();
            let line = format!("git --{mode}-pathspecs commit -q {rest}");
            bad.extend(wrongly_shown(dir.path(), dir.path(), &line));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

const NEGATED: &str = "git commit -q -m x --pathspec-from-file=list --no-pathspec-from-file";

/// Older git lets `--no-pathspec-from-file` withdraw the file; git 2.56 ignores the negation.
#[test]
fn a_withdrawn_pathspec_file_is_previewed_as_this_git_reads_it() {
    let dir = edited();
    let files = preview(dir.path(), NEGATED);
    let argv = words(NEGATED);
    let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    git(dir.path(), &args);
    let landed = git(dir.path(), &["show", "--name-only", "--format="]);
    let shown: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(shown, landed.lines().collect::<Vec<_>>());
}

#[test]
fn withdrawn_commit_options_do_not_shape_the_preview() {
    let mut bad = Vec::new();
    for line in [
        NEGATED,
        "git commit -q -m x --include --no-include a",
        "git commit -q -m x --only --no-only a",
        "git commit -q -m x --all --no-all",
        "git commit -q -m x --amend --no-amend",
    ] {
        let dir = edited();
        bad.extend(wrongly_shown(dir.path(), dir.path(), line));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Where the user or the repository tells git to ignore submodule changes.
const IGNORES: [&str; 3] = [
    ".gitmodules",
    "submodule.sub.ignore",
    "diff.ignoreSubmodules",
];

fn bump(repo: &Path) -> String {
    let sub = repo.join("sub");
    git(&sub, &["commit", "-q", "--allow-empty", "-m", "next"]);
    // Plumbing: newer versions of `git add` skip an ignored submodule.
    git(repo, &["update-index", "sub"]);
    git(&sub, &["rev-parse", "HEAD"]).trim().to_owned()
}

/// A repository whose submodule moved to the returned commit in the index.
fn submodule(ignore: &str) -> (tempfile::TempDir, String) {
    let dir = repo_with(&[("a", TEXT)]);
    let repo = dir.path();
    std::fs::create_dir(repo.join("sub")).unwrap();
    init(&repo.join("sub"), &[]);
    let mut modules = "[submodule \"sub\"]\n\tpath = sub\n\turl = ./sub\n".to_string();
    if ignore == ".gitmodules" {
        modules += "\tignore = all\n";
    } else {
        git(repo, &["config", ignore, "all"]);
    }
    write(repo, ".gitmodules", modules);
    git(repo, &["update-index", "--add", ".gitmodules", "sub"]);
    git(repo, &["commit", "-q", "-m", "sub"]);
    let oid = bump(repo);
    (dir, oid)
}

fn hides_submodule(ignore: &str, line: &str) -> bool {
    let (dir, oid) = submodule(ignore);
    let files = preview(dir.path(), line);
    files
        .get("sub")
        .is_none_or(|f| !f.new_text().contains(&oid))
}

#[test]
fn a_submodule_marked_ignored_by_the_repository_is_still_shown() {
    assert!(!hides_submodule(".gitmodules", "git commit -q -m x"));
}

#[test]
fn no_ignore_setting_hides_a_submodule_that_lands() {
    let mut bad = Vec::new();
    for ignore in IGNORES {
        for line in ["git commit -q -m x", "git commit -q --amend -m x"] {
            if hides_submodule(ignore, line) {
                bad.push(format!("{ignore}: {line}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Whether `line`, reviewed before `change`, still lands afterwards.
fn released_after(repo: &Path, line: &str, change: impl Fn()) -> bool {
    let argv = words(line);
    let snapshot =
        WorkspaceManager::review_snapshot(ReviewKind::GitCommit, repo, &argv).expect("snapshot");
    change();
    let head = git(repo, &["rev-parse", "HEAD"]);
    let text = gui::release(repo, &argv, snapshot);
    let landed = git(repo, &["rev-parse", "HEAD"]) != head;
    landed || !text.contains("changes moved since review")
}

#[test]
fn text_moved_after_review_is_not_released_with_literal_pathspecs() {
    let dir = edited();
    let repo = dir.path();
    let line = "git --literal-pathspecs commit -q -m x -- a";
    assert!(!released_after(repo, line, || write(repo, "a", "moved\n")));
}

#[test]
fn nothing_moved_after_review_is_released() {
    let mut bad = Vec::new();
    for mode in ["literal", "glob", "noglob", "icase"] {
        for rest in ["-a -m x", "-m x -- a", "-m x -i a"] {
            let dir = edited();
            let line = format!("git --{mode}-pathspecs commit -q {rest}");
            let moved = || write(dir.path(), "a", "moved\n");
            if released_after(dir.path(), &line, moved) {
                bad.push(line);
            }
        }
    }
    for ignore in IGNORES {
        let (dir, _) = submodule(ignore);
        let moved = || drop(bump(dir.path()));
        if released_after(dir.path(), "git commit -q -m x", moved) {
            bad.push(format!("submodule ignored by {ignore}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Installs a pre-commit hook that rewrites `a` and stages it.
fn hook(repo: &Path, folder: &str) {
    let path = repo.join(folder);
    std::fs::create_dir_all(&path).unwrap();
    let file = path.join("pre-commit");
    std::fs::write(&file, "#!/bin/sh\necho unseen > a\ngit add a\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// What a released `line` landed in `a` that was neither shown nor warned about.
fn unseen(repo: &Path, line: &str) -> Option<String> {
    let argv = words(line);
    let snapshot =
        WorkspaceManager::review_snapshot(ReviewKind::GitCommit, repo, &argv).expect("snapshot");
    let files = gui::commit(repo, &argv, snapshot.clone());
    let head = git(repo, &["rev-parse", "HEAD"]);
    let told = gui::release(repo, &argv, snapshot);
    if git(repo, &["rev-parse", "HEAD"]) == head {
        return None;
    }
    let landed = git(repo, &["show", "HEAD:a"]);
    let mut warned = files.values().flat_map(|f| &f.notes).chain([&told]);
    let warned = warned.any(|n| n.contains("hook"));
    let shown = files.get("a").is_some_and(|f| f.new_text() == landed);
    (!warned && !shown).then(|| format!("{line}: landed {landed:?}"))
}

#[test]
fn a_pre_commit_hook_does_not_land_unseen_text() {
    let dir = repo_with(&[("a", TEXT)]);
    write(dir.path(), "a", "reviewed\n");
    git(dir.path(), &["add", "a"]);
    hook(dir.path(), ".git/hooks");
    assert_eq!(unseen(dir.path(), "git commit -q -m x"), None);
}

#[test]
fn no_hook_and_commit_form_lands_unseen_text() {
    let mut bad = Vec::new();
    for (folder, global) in [(".git/hooks", ""), ("own", "-c core.hooksPath=own ")] {
        for rest in ["-m x", "-a -m x", "-m x -- a", "--amend -m x"] {
            let dir = repo_with(&[("a", TEXT), ("b", TEXT)]);
            write(dir.path(), "b", "second\n");
            git(dir.path(), &["commit", "-q", "-am", "second"]);
            write(dir.path(), "a", "reviewed\n");
            git(dir.path(), &["add", "a"]);
            hook(dir.path(), folder);
            bad.extend(unseen(dir.path(), &format!("git {global}commit -q {rest}")));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Whether `c`, added to a line, is drawn as it is and mentioned nowhere.
fn slips_by(c: char) -> bool {
    let dir = repo_with(&[("a", b"key\n")]);
    write(dir.path(), "a", format!("k{c}ey\n"));
    git(dir.path(), &["add", "a"]);
    let file = &preview(dir.path(), "git commit -m x")["a"];
    file.new_text().contains(c) && file.notes.is_empty()
}

#[test]
fn a_word_joiner_in_a_changed_line_is_marked() {
    assert!(!slips_by('\u{2060}'));
}

#[test]
fn no_character_that_draws_as_nothing_or_reorders_slips_by() {
    let bad: Vec<String> = [
        '\u{ad}',
        '\u{34f}',
        '\u{61c}',
        '\u{180e}',
        '\u{200b}',
        '\u{200e}',
        '\u{2028}',
        '\u{2029}',
        '\u{202e}',
        '\u{2060}',
        '\u{2063}',
        '\u{2066}',
        '\u{206a}',
        '\u{3164}',
        '\u{feff}',
        '\u{e0001}',
        '\u{e0041}',
        '\u{e0100}',
    ]
    .into_iter()
    .filter(|c| slips_by(*c))
    .map(|c| format!("U+{:04X}", u32::from(c)))
    .collect();
    assert!(bad.is_empty(), "{bad:?}");
}

/// `a`, plain text, changed in `shape` while the repository's attributes say `attribute`.
fn text_called_binary(attribute: &str, shape: &str) -> bool {
    let dir = repo_with(&[("a", b"evil old\n"), ("k", TEXT)]);
    let repo = dir.path();
    git(repo, &["config", "diff.own.binary", "true"]);
    write(repo, ".gitattributes", format!("* {attribute}\n"));
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "attributes"]);
    let path = match shape {
        "added" => {
            write(repo, "n", "evil\n");
            "n"
        }
        "deleted" => {
            std::fs::remove_file(repo.join("a")).unwrap();
            "a"
        }
        _ => {
            write(repo, "a", "evil new\n");
            "a"
        }
    };
    git(repo, &["add", "-A"]);
    let file = &preview(repo, "git commit -m x")[path];
    file.rows.is_empty() && file.notes.is_empty()
}

#[test]
fn text_the_repository_marks_as_not_diffable_is_shown_or_explained() {
    assert!(!text_called_binary("-diff", "modified"));
}

#[test]
fn no_attribute_hides_text_without_a_word() {
    let mut bad = Vec::new();
    for attribute in ["-diff", "binary", "diff=own"] {
        for shape in ["modified", "added", "deleted"] {
            if text_called_binary(attribute, shape) {
                bad.push(format!("{attribute} {shape}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
