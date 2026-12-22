//! Regressions: Code Peek must show exactly what the approved commit records, whatever the
//! user's diff settings. The module is private, so it is compiled here against a stub parent.
#![allow(dead_code)]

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

    #[allow(dead_code)] // only the icons these two views draw are used here
    #[path = "../src/gui/icons.rs"]
    mod icons;

    #[path = "../src/gui/diff_view.rs"]
    pub mod diff_view;

    #[path = "../src/gui/code_peek_diff.rs"]
    mod code_peek_diff;

    #[path = "../src/gui/code_peek.rs"]
    mod code_peek;

    /// Text lines of the preview of `path`, loaded as the review page loads it.
    pub fn preview(
        kind: arvine_mux::review::ReviewKind,
        cwd: &std::path::Path,
        argv: &[String],
        snapshot: String,
        path: &str,
    ) -> Result<Vec<String>, String> {
        let job = code_peek::Job::Diff {
            id: 1,
            kind,
            cwd: cwd.to_path_buf(),
            argv: argv.to_vec(),
            snapshot,
        };
        match code_peek::run_job(job) {
            code_peek::Done::Diff { files, .. } => {
                let loaded = files?;
                let file = loaded.files.get(path).ok_or("No preview for this entry")?;
                let line = |c: &Option<code_peek_diff::Cell>, mark: char| {
                    let c = c.as_ref().filter(|c| c.changed)?;
                    Some(format!("{mark}{}", c.text))
                };
                Ok(file
                    .rows
                    .iter()
                    .flat_map(|(old, new)| [line(old, '-'), line(new, '+')])
                    .flatten()
                    .collect())
            }
            other => Err(format!("{other:?}")),
        }
    }
}

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .expect("run git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// A repository with `files` committed holding "old", and no user config in play.
fn repo_with(files: &[&str], config: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    git(dir.path(), &["init", "-q"]);
    for (key, value) in [
        ("user.name", "t"),
        ("user.email", "t@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("diff.noprefix", "false"),
        ("diff.mnemonicPrefix", "false"),
    ]
    .iter()
    .chain(config)
    {
        git(dir.path(), &["config", key, value]);
    }
    for file in files {
        write(dir.path(), file, "old\n");
    }
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "init"]);
    dir
}

fn write(repo: &Path, file: &str, text: &str) {
    let path = repo.join(file);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
}

/// Preview of `file` for `git commit` plus `args`, reviewed as queued right now.
fn preview(repo: &Path, args: &[&str], file: &str) -> Result<Vec<String>, String> {
    let argv: Vec<String> = ["git", "commit"]
        .iter()
        .chain(args)
        .map(|a| (*a).to_string())
        .collect();
    let kind = ReviewKind::GitCommit;
    let snapshot = WorkspaceManager::review_snapshot(kind, repo, &argv).expect("snapshot");
    gui::preview(kind, repo, &argv, snapshot, file)
}

fn has(lines: &Result<Vec<String>, String>, line: &str) -> bool {
    lines.as_ref().is_ok_and(|l| l.iter().any(|l| l == line))
}

#[test]
fn mnemonic_prefixes_do_not_hide_the_diff_under_review() {
    let dir = repo_with(&["a.txt"], &[("diff.mnemonicPrefix", "true")]);
    write(dir.path(), "a.txt", "new\n");
    git(dir.path(), &["add", "a.txt"]);
    let got = preview(dir.path(), &["-m", "x"], "a.txt");
    assert!(has(&got, "+new"), "{got:?}");
}

#[test]
fn every_diff_setting_and_commit_form_previews_the_change() {
    let mut bad = Vec::new();
    for (key, value) in [
        ("diff.mnemonicPrefix", "true"),
        ("diff.noprefix", "true"),
        ("diff.srcPrefix", "x/"),
        ("diff.dstPrefix", "y/"),
        ("core.quotepath", "true"),
        ("color.ui", "always"),
    ] {
        for file in ["a.txt", "src/a b.txt", "r\u{e9}sum\u{e9}.txt"] {
            let dir = repo_with(&[file], &[(key, value)]);
            write(dir.path(), file, "new\n");
            git(dir.path(), &["add", "-A"]);
            for args in [&["-m", "x"][..], &["-am", "x"], &["-m", "x", "--", file]] {
                let got = preview(dir.path(), args, file);
                if !has(&got, "+new") {
                    bad.push(format!("{key}={value} {file:?} {args:?}: {got:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_commit_with_a_trailer_previews_what_is_staged() {
    let dir = repo_with(&["a.txt"], &[]);
    write(dir.path(), "a.txt", "staged\n");
    git(dir.path(), &["add", "a.txt"]);
    write(dir.path(), "a.txt", "unstaged\n");
    let args = ["--trailer", "Reviewed-by: a", "-m", "x"];
    let got = preview(dir.path(), &args, "a.txt");
    assert!(has(&got, "+staged") && !has(&got, "+unstaged"), "{got:?}");
}

#[test]
fn every_index_commit_previews_the_blob_it_records() {
    let mut bad = Vec::new();
    for args in [
        &["-m", "x"][..],
        &["--trailer", "k: v", "-m", "x"],
        &["--fixup", "HEAD"],
        &["--squash", "HEAD", "-m", "x"],
        &["--reuse-message", "HEAD"],
        &["--cleanup", "verbatim", "-m", "x"],
        &["-uno", "-m", "x"],
    ] {
        let dir = repo_with(&["a.txt"], &[]);
        write(dir.path(), "a.txt", "staged\n");
        git(dir.path(), &["add", "a.txt"]);
        write(dir.path(), "a.txt", "unstaged\n");
        let shown = preview(dir.path(), args, "a.txt");
        git(dir.path(), &[&["commit", "-q"], args].concat());
        let blob = Command::new("git")
            .current_dir(dir.path())
            .args(["show", "HEAD:a.txt"])
            .output()
            .expect("show");
        let committed = format!("+{}", String::from_utf8_lossy(&blob.stdout).trim());
        if !has(&shown, &committed) {
            bad.push(format!(
                "{args:?} commits {committed:?} but shows {shown:?}"
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
