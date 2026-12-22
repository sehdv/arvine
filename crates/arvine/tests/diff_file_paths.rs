//! Regressions: a changed file listed in the Diff drawer must select its own section and open.
//! The drawer module is private, so it is compiled here against a stub of its parent module.
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

use arvine::{opener, theme};
use arvine_mux::git::inspect_git;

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

    #[allow(dead_code)] // only the icons these views draw are used here
    #[path = "../src/gui/icons.rs"]
    mod icons;

    #[path = "../src/gui/diff_view.rs"]
    pub mod diff_view;
}

use gui::diff_view::parse_unified_diff;

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const BODY: &str = "one\ntwo\nthree\nfour\nfive\nsix\n";

/// Commits `before`, then moves or edits each file to its `after` path and stages it.
fn check(files: &[(&str, &str)], config: &[(&str, &str)]) {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path();
    git(repo, &["init", "-q"]);
    for (k, v) in [
        ("user.name", "t"),
        ("user.email", "t@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("core.quotepath", "true"),
        ("diff.renames", "true"),
    ]
    .iter()
    .chain(config)
    {
        git(repo, &["config", k, v]);
    }
    for (before, _) in files {
        let p = repo.join(before);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        std::fs::write(p, format!("{before}\n{BODY}")).expect("write");
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "init"]);
    for (before, after) in files {
        std::fs::remove_file(repo.join(before)).expect("remove");
        let p = repo.join(after);
        std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        std::fs::write(p, format!("{before}\n{BODY}seven\n")).expect("write");
    }
    git(repo, &["add", "-A"]);

    let summary = inspect_git(repo).expect("inspect");
    let sections = parse_unified_diff(&summary.unified_diff);
    assert_eq!(summary.files.len(), files.len(), "{:?}", summary.files);
    let mut bad = Vec::new();
    for f in &summary.files {
        if !sections.iter().any(|s| s.path == f.path) {
            let have: Vec<&str> = sections.iter().map(|s| s.path.as_str()).collect();
            bad.push(format!("no diff section for {:?}, have {have:?}", f.path));
        }
        if opener::resolve_repo_file(repo, &f.path).is_none() {
            bad.push(format!("cannot open {:?}", f.path));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn renamed_file_selects_its_section_and_opens() {
    check(&[("old.txt", "new.txt")], &[]);
}

#[test]
fn every_listed_path_shape_selects_its_section_and_opens() {
    let shapes: [&[(&str, &str)]; 6] = [
        &[("plain.txt", "plain.txt")],
        &[("with space.txt", "with space.txt")],
        &[("src/a/x.txt", "src/b/x.txt")],
        &[("old.txt", "new.txt")],
        &[("r\u{e9}sum\u{e9}.txt", "r\u{e9}sum\u{e9}.txt")],
        &[("a b/c.txt", "a b/c.txt")],
    ];
    let mut failed = Vec::new();
    for shape in shapes {
        for config in [&[][..], &[("diff.mnemonicPrefix", "true")][..]] {
            if std::panic::catch_unwind(|| check(shape, config)).is_err() {
                failed.push(format!("{shape:?} {config:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A repository holding `files`, all committed, with no user config in play.
fn repo_with(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    git(dir.path(), &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "t"),
        ("user.email", "t@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(dir.path(), &["config", k, v]);
    }
    for (path, body) in files {
        std::fs::write(dir.path().join(path), body).expect("write");
    }
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "--allow-empty", "-m", "init"]);
    dir
}

/// Problems in what the drawer shows: files listed twice or without their own section, sections
/// of unlisted files, and lines inside a hunk that are not part of any file.
fn drawer_problems(repo: &Path) -> Vec<String> {
    let summary = inspect_git(repo).expect("inspect");
    let sections = parse_unified_diff(&summary.unified_diff);
    let listed: Vec<&str> = summary.files.iter().map(|f| f.path.as_str()).collect();
    let mut bad = Vec::new();
    for (i, path) in listed.iter().enumerate() {
        if listed[..i].contains(path) {
            bad.push(format!("{path:?} is listed twice"));
        }
        if !sections.iter().any(|s| s.path == *path) {
            bad.push(format!("no section for {path:?}"));
        }
    }
    for s in &sections {
        if !listed.contains(&s.path.as_str()) {
            bad.push(format!("section {:?} is not a listed file", s.path));
        }
        for l in &s.lines {
            if l.old_line.is_some() && l.new_line.is_some() && !l.text.starts_with(' ') {
                bad.push(format!("{:?} shows foreign line {:?}", s.path, l.text));
            }
        }
    }
    bad
}

/// `a.txt` edited, `sub` moved to a new commit and holding an uncommitted edit.
fn repo_with_changed_submodule(format: &str) -> tempfile::TempDir {
    let inner = [("in.txt", "in\n")];
    let dir = repo_with(&[("a.txt", "a\n"), ("z.txt", "z\n")]);
    let made = repo_with(&inner);
    let sub = dir.path().join("sub");
    git(
        dir.path(),
        &[
            "clone",
            "-q",
            &made.path().to_string_lossy(),
            &sub.to_string_lossy(),
        ],
    );
    git(dir.path(), &["add", "sub"]);
    git(dir.path(), &["commit", "-q", "-m", "sub"]);
    std::fs::write(sub.join("in.txt"), "changed\n").expect("write");
    let id = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
    let commit = ["-c", "commit.gpgsign=false", "commit", "-qam", "next"];
    git(&sub, &[&id[..], &commit[..]].concat());
    std::fs::write(dir.path().join("a.txt"), "a\nmore\n").expect("write");
    std::fs::write(dir.path().join("z.txt"), "z\nmore\n").expect("write");
    git(dir.path(), &["config", "diff.submodule", format]);
    dir
}

#[test]
fn submodule_log_format_does_not_leak_into_the_previous_file() {
    let dir = repo_with_changed_submodule("log");
    let bad = drawer_problems(dir.path());
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn every_submodule_format_keeps_the_file_list_and_sections_in_step() {
    let mut failed = Vec::new();
    for format in ["short", "log", "diff"] {
        let dir = repo_with_changed_submodule(format);
        let bad = drawer_problems(dir.path());
        if !bad.is_empty() {
            failed.push((format, bad));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn file_with_a_leading_space_opens() {
    let dir = repo_with(&[(" lead.txt", "x\n")]);
    assert_eq!(
        opener::resolve_repo_file(dir.path(), " lead.txt"),
        std::fs::canonicalize(dir.path().join(" lead.txt")).ok()
    );
}

#[test]
fn open_never_resolves_to_a_different_file() {
    let mut names = vec![" lead.txt", "lead.txt", "\u{a0}nbsp.txt", "nbsp.txt"];
    names.extend(["tail\u{a0}", "tail"]);
    if !cfg!(windows) {
        names.extend(["end ", "end"]);
    }
    let files: Vec<(&str, &str)> = names.iter().map(|n| (*n, *n)).collect();
    let dir = repo_with(&files);
    let bad: Vec<_> = names
        .iter()
        .map(|n| (*n, opener::resolve_repo_file(dir.path(), n)))
        .filter(|(n, got)| {
            let read = got.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
            read.as_deref() != Some(*n)
        })
        .collect();
    assert!(bad.is_empty(), "opened the wrong file: {bad:#?}");
}
