//! Regressions: a changed file listed in the Diff drawer must select its own section and open.
//! The drawer module is private, so it is compiled here against a stub of its parent module.
#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

use arvine::{opener, theme};
use arvine_mux::git::inspect_git;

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

    #[path = "../../src/gui/diff_view.rs"]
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
