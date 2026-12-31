//! A file of the Diff drawer can be ticked as reviewed; the tick goes when its diff changes.
//! The drawer module is private, so it is compiled here against a stub of its parent module.
#![allow(dead_code)]

use std::fs;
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

use gui::diff_view::reviewed::{heading, Reviewed};
use gui::diff_view::{parse_unified_diff, FileDiffSection};

type Sections = Vec<FileDiffSection>;
/// Path, hunk header, added line.
type File<'a> = (&'a str, &'a str, &'a str);

const TAB: u64 = 1;
const A: File = ("a.rs", "@@ -1 +1 @@", "one");
const B: File = ("b.rs", "@@ -1 +1 @@", "two");

fn diff(files: &[File]) -> Sections {
    let raw: String = files
        .iter()
        .map(|(p, hunk, add)| format!("diff --git a/{p} b/{p}\n{hunk}\n+{add}\n"))
        .collect();
    parse_unified_diff(&raw)
}

/// A state with `path` of `drawn` ticked in `TAB`, the tab standing in `cwd`.
fn ticked(cwd: &Path, path: &str, drawn: &Sections) -> Reviewed {
    let mut state = Reviewed::default();
    state.toggle(TAB, cwd, path, drawn);
    assert!(state.ticked(TAB, path), "{path} was not ticked");
    state
}

#[test]
fn a_tick_stays_exactly_while_the_files_diff_is_the_same() {
    let cwd = Path::new("nowhere");
    let new_hunk = ("a.rs", "@@ -9 +9 @@", "one");
    let new_text = ("a.rs", "@@ -1 +1 @@", "other");
    // What is drawn later, one after the other; then whether a.rs is still ticked.
    type Renders = Vec<Option<Sections>>;
    let cases: Vec<(&str, Renders, bool)> = vec![
        ("same", vec![Some(diff(&[A, B]))], true),
        ("order of files", vec![Some(diff(&[B, A]))], true),
        (
            "other file changed",
            vec![Some(diff(&[A, ("b.rs", "@@ -5 +5 @@", "x")]))],
            true,
        ),
        ("other file gone", vec![Some(diff(&[A]))], true),
        (
            "unreadable, then the same",
            vec![None, None, Some(diff(&[A, B]))],
            true,
        ),
        (
            "unreadable, then changed",
            vec![None, Some(diff(&[new_text, B]))],
            false,
        ),
        ("text changed", vec![Some(diff(&[new_text, B]))], false),
        ("hunk moved", vec![Some(diff(&[new_hunk, B]))], false),
        (
            "back to the old text",
            vec![Some(diff(&[new_text])), Some(diff(&[A, B]))],
            false,
        ),
        (
            "gone and back",
            vec![Some(diff(&[B])), Some(diff(&[A, B]))],
            false,
        ),
        ("renamed", vec![Some(diff(&[("c.rs", A.1, A.2), B]))], false),
        (
            "case of the path",
            vec![Some(diff(&[("A.rs", A.1, A.2), B]))],
            false,
        ),
        ("clean tree", vec![Some(Vec::new())], false),
    ];
    for (name, later, kept) in cases {
        let mut state = ticked(cwd, "a.rs", &diff(&[A, B]));
        for drawn in &later {
            state.sync(TAB, cwd, drawn.as_deref());
        }
        assert_eq!(state.ticked(TAB, "a.rs"), kept, "{name}");
        for other in ["A.rs", "c.rs", "b.rs"] {
            assert!(!state.ticked(TAB, other), "{name}: {other} got a tick");
        }
    }
}

#[test]
fn two_paths_that_differ_in_case_only_have_their_own_ticks() {
    let cwd = Path::new("nowhere");
    let upper = ("A.rs", "@@ -1 +1 @@", "up");
    let drawn = diff(&[A, upper]);
    let mut state = ticked(cwd, "a.rs", &drawn);
    state.toggle(TAB, cwd, "A.rs", &drawn);
    state.sync(TAB, cwd, Some(&diff(&[A, ("A.rs", upper.1, "changed")])));
    assert!(state.ticked(TAB, "a.rs") && !state.ticked(TAB, "A.rs"));
}

#[test]
fn a_second_click_unticks_and_a_tick_belongs_to_one_tab() {
    let cwd = Path::new("nowhere");
    let drawn = diff(&[A]);
    let mut state = ticked(cwd, "a.rs", &drawn);
    assert!(!state.ticked(2, "a.rs"), "another tab got the tick");
    state.sync(2, cwd, Some(&diff(&[B])));
    assert!(state.ticked(TAB, "a.rs"), "another tab's render dropped it");
    state.toggle(2, cwd, "a.rs", &drawn);
    state.toggle(TAB, cwd, "a.rs", &drawn);
    assert!(!state.ticked(TAB, "a.rs") && state.ticked(2, "a.rs"));
}

#[test]
fn a_closed_tabs_ticks_are_forgotten_and_the_others_kept() {
    let cwd = Path::new("nowhere");
    let drawn = diff(&[A]);
    let mut state = ticked(cwd, "a.rs", &drawn);
    state.toggle(2, cwd, "a.rs", &drawn);
    state.keep_tabs(&[2, 3]);
    assert!(!state.ticked(TAB, "a.rs") && state.ticked(2, "a.rs"));
}

#[test]
fn a_click_ticks_what_was_drawn_not_what_arrives_later() {
    let cwd = Path::new("nowhere");
    let drawn = diff(&[A]);
    let arrived = diff(&[("a.rs", A.1, "unseen")]);
    // The click holds the drawing it was made on, and the next render brings the new diff.
    let mut state = ticked(cwd, "a.rs", &drawn);
    state.sync(TAB, cwd, Some(&arrived));
    assert!(!state.ticked(TAB, "a.rs"));
}

#[test]
fn a_file_with_no_section_cannot_be_ticked() {
    let mut state = Reviewed::default();
    state.toggle(TAB, Path::new("nowhere"), "gone.rs", &diff(&[A]));
    assert!(!state.ticked(TAB, "gone.rs"));
}

#[test]
fn a_path_with_two_sections_is_compared_as_a_whole() {
    let cwd = Path::new("nowhere");
    let link = ("a.rs", "@@ -0,0 +1 @@", "target");
    let drawn = diff(&[A, link]);
    for later in [
        diff(&[("a.rs", A.1, "x"), link]),
        diff(&[A, ("a.rs", link.1, "x")]),
        diff(&[A]),
        diff(&[link]),
    ] {
        let mut state = ticked(cwd, "a.rs", &drawn);
        state.sync(TAB, cwd, Some(&later));
        assert!(!state.ticked(TAB, "a.rs"), "{later:?}");
    }
    let mut state = ticked(cwd, "a.rs", &drawn);
    state.sync(TAB, cwd, Some(&drawn));
    assert!(state.ticked(TAB, "a.rs"));
}

#[test]
fn a_move_to_another_repository_forgets_the_ticks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let at = |p: &str| dir.path().join(p);
    for p in [
        "one/.git",
        "one/sub/deep",
        "two/.git",
        "plain",
        "one/linked",
    ] {
        fs::create_dir_all(at(p)).expect("mkdir");
    }
    // A linked worktree has a `.git` file.
    fs::write(at("one/linked/.git"), "gitdir: x").expect("write");
    let drawn = diff(&[A]);
    let cases: [(&[&str], bool); 6] = [
        (&["one/sub/deep", "one"], true),
        (&["plain", "one/sub"], true),
        (&["two"], false),
        (&["two", "one"], false),
        (&["plain", "two"], false),
        (&["one/linked"], false),
    ];
    for (moves, kept) in cases {
        let mut state = ticked(&at("one"), "a.rs", &drawn);
        for to in moves {
            // Git still shows the old folder's diff, or none yet.
            state.sync(TAB, &at(to), None);
            state.sync(TAB, &at(to), Some(&drawn));
        }
        assert_eq!(state.ticked(TAB, "a.rs"), kept, "{moves:?}");
    }
    // A click right after the move, before any render, also starts afresh.
    let mut state = ticked(&at("one"), "a.rs", &drawn);
    state.toggle(TAB, &at("two"), "b.rs", &diff(&[B]));
    assert!(!state.ticked(TAB, "a.rs") && state.ticked(TAB, "b.rs"));
}

#[test]
fn the_disk_is_read_only_when_the_folder_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (root, sub) = (dir.path(), dir.path().join("sub"));
    fs::create_dir_all(root.join(".git")).expect("mkdir");
    fs::create_dir_all(&sub).expect("mkdir");
    let drawn = diff(&[A]);
    let mut state = ticked(&sub, "a.rs", &drawn);
    fs::create_dir(sub.join(".git")).expect("mkdir");
    state.sync(TAB, &sub, Some(&drawn));
    assert!(state.ticked(TAB, "a.rs"), "looked again on the same folder");
    state.sync(TAB, root, Some(&drawn));
    state.sync(TAB, &sub, Some(&drawn));
    assert!(!state.ticked(TAB, "a.rs"));
}

#[test]
fn the_heading_counts_only_once_something_is_ticked() {
    for (done, total, text) in [
        (0, 9, "CHANGED FILES (9)"),
        (0, 1, "CHANGED FILES (1)"),
        (1, 9, "CHANGED FILES (1 of 9 reviewed)"),
        (9, 9, "CHANGED FILES (9 of 9 reviewed)"),
    ] {
        assert_eq!(heading(done, total), text);
    }
}

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git").arg("-C").arg(cwd).args(args).output();
    let out = out.expect("run git");
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {why}");
}

fn put(repo: &Path, name: &str, text: &[u8]) {
    fs::write(repo.join(name), text).expect("write");
}

type Change = fn(&Path);

#[test]
fn every_kind_of_change_git_reports_drops_the_tick() {
    let long: String = (0..700).map(|n| format!("line {n}\n")).collect();
    let cases: [(&str, &str, Change); 5] = [
        ("binary", "bin", |r| put(r, "bin", b"\0three")),
        ("trailing space on the last line", "z.txt", |r| {
            put(r, "z.txt", b"changed ")
        }),
        ("carriage return", "z.txt", |r| {
            put(r, "z.txt", b"changed\r")
        }),
        ("past the drawn lines", "long.txt", |r| {
            let text: String = (0..700).map(|n| format!("new {n}\n")).collect();
            put(r, "long.txt", text.replace("new 690", "late").as_bytes())
        }),
        ("mode only", "z.txt", |r| {
            git(r, &["update-index", "--chmod=+x", "z.txt"])
        }),
    ];
    for (name, path, change) in cases {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path();
        git(repo, &["init", "-q"]);
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@example.com"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
            ("core.filemode", "false"),
        ] {
            git(repo, &["config", k, v]);
        }
        put(repo, "bin", b"\0one");
        put(repo, "z.txt", b"start");
        put(repo, "long.txt", long.as_bytes());
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "init"]);
        put(repo, "bin", b"\0two");
        put(repo, "z.txt", b"changed");
        put(repo, "long.txt", long.replace("line", "new").as_bytes());

        let read = || parse_unified_diff(&inspect_git(repo).expect("inspect").unified_diff);
        let drawn = read();
        let mut state = ticked(repo, path, &drawn);
        state.sync(TAB, repo, Some(&read()));
        assert!(state.ticked(TAB, path), "{name}: dropped with no change");
        change(repo);
        state.sync(TAB, repo, Some(&read()));
        assert!(!state.ticked(TAB, path), "{name}: still ticked");
    }
}

/// A repository with every file of `files` committed.
fn repo_with(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path();
    git(repo, &["init", "-q"]);
    for (k, v) in [
        ("user.name", "t"),
        ("user.email", "t@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(repo, &["config", k, v]);
    }
    for (name, text) in files {
        put(repo, name, text.as_bytes());
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "init"]);
    dir
}

/// The diff as the app reads it.
fn read(repo: &Path) -> Sections {
    parse_unified_diff(&inspect_git(repo).expect("inspect").unified_diff)
}

/// `run_git` trims the whole output, so the file printed last loses its blank context lines and
/// trailing spaces. Another file coming or going must not look like a change to it.
#[test]
fn another_file_printed_after_it_or_no_longer_leaves_the_tick() {
    let endings = [
        "end\n",
        "\n",
        "\n\n\n",
        "   \n",
        "\t \n  \n",
        "tail   \n",
        "tail\u{a0}\n",
        "tail\u{3000}\n\n",
        "\r\n\r\n",
        "tail",
    ];
    let mut ran = 0;
    let name = "m b/c \u{e9}.txt";
    for ending in endings {
        // The change is followed by `ending` as context, or is itself the end of the file.
        let shapes = [
            (format!("old\n{ending}"), format!("new\n{ending}")),
            (format!("{ending}old\n"), format!("{ending}new  \n")),
            (format!("{ending}old\n"), format!("{ending}old\n\n  \n")),
        ];
        for (before, after) in shapes {
            let dir = repo_with(&[("z.txt", "z\n")]);
            let repo = dir.path();
            fs::create_dir_all(repo.join(name).parent().expect("parent")).expect("mkdir");
            put(repo, name, before.as_bytes());
            git(repo, &["add", "-A"]);
            git(repo, &["commit", "-qm", "m"]);
            put(repo, name, after.as_bytes());

            let alone = read(repo);
            put(repo, "z.txt", b"changed\n");
            let followed = read(repo);
            for (first, then) in [(&alone, &followed), (&followed, &alone)] {
                let mut state = ticked(repo, name, first);
                state.sync(TAB, repo, Some(then));
                assert!(
                    state.ticked(TAB, name),
                    "{name:?} {before:?} -> {after:?}: {first:?} {then:?}"
                );
                put(repo, name, format!("{after}more\n").as_bytes());
                state.sync(TAB, repo, Some(&read(repo)));
                assert!(!state.ticked(TAB, name), "{name:?} {after:?}: kept");
                put(repo, name, after.as_bytes());
                ran += 1;
            }
        }
    }
    assert_eq!(ran, 10 * 3 * 2);
}

/// Added and removed lines that are only spaces are content, wherever they stand.
#[test]
fn blank_added_or_removed_lines_are_a_change() {
    let cwd = Path::new("nowhere");
    let file = |body: &str| parse_unified_diff(&format!("diff --git a/a b/a\n@@ -1 +1 @@\n{body}"));
    let bodies = ["+x", "+x\n+", "+x\n-", "+x\n+\n+", "-x", "+x\n y", "+y"];
    for (i, old) in bodies.iter().enumerate() {
        for (j, new) in bodies.iter().enumerate() {
            let mut state = ticked(cwd, "a", &file(old));
            state.sync(TAB, cwd, Some(&file(new)));
            assert_eq!(state.ticked(TAB, "a"), i == j, "{old:?} -> {new:?}");
        }
    }
}

#[test]
fn staging_or_rewriting_the_same_text_leaves_the_tick() {
    let dir = repo_with(&[("a", "one\n"), ("b", "one\n")]);
    let repo = dir.path();
    put(repo, "a", b"two\n");
    let mut state = ticked(repo, "a", &read(repo));
    git(repo, &["add", "a"]);
    state.sync(TAB, repo, Some(&read(repo)));
    assert!(state.ticked(TAB, "a"), "staging");
    put(repo, "a", b"two\n");
    put(repo, "b", b"two\n");
    state.sync(TAB, repo, Some(&read(repo)));
    assert!(
        state.ticked(TAB, "a"),
        "rewritten, and another file changed"
    );
    git(repo, &["commit", "-qam", "done"]);
    state.sync(TAB, repo, Some(&read(repo)));
    assert!(!state.ticked(TAB, "a"), "committed");
}

#[test]
fn a_conflicted_file_keeps_its_tick_until_it_is_edited() {
    let dir = repo_with(&[("a", "base\n")]);
    let repo = dir.path();
    git(repo, &["checkout", "-qb", "other"]);
    put(repo, "a", b"theirs\n");
    git(repo, &["commit", "-qam", "theirs"]);
    git(repo, &["checkout", "-q", "-"]);
    put(repo, "a", b"ours\n");
    git(repo, &["commit", "-qam", "ours"]);
    let merge = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["merge", "other"])
        .output()
        .expect("run git");
    assert!(!merge.status.success(), "no conflict");
    let mut state = ticked(repo, "a", &read(repo));
    state.sync(TAB, repo, Some(&read(repo)));
    assert!(state.ticked(TAB, "a"));
    put(repo, "a", b"resolved\n");
    state.sync(TAB, repo, Some(&read(repo)));
    assert!(!state.ticked(TAB, "a"));
}

/// A junction on Windows, which needs no special rights.
fn link(target: &Path, at: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).expect("symlink");
    #[cfg(windows)]
    {
        let out = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([at, target])
            .output()
            .expect("run mklink");
        assert!(out.status.success(), "mklink: {out:?}");
    }
}

#[test]
fn the_repository_is_the_one_git_would_read_however_the_folder_is_spelled() {
    let dir = tempfile::tempdir().expect("tempdir");
    let at = |p: &str| dir.path().join(p);
    for p in ["one/.git", "one/sub", "two/.git", "two/sub", "plain"] {
        fs::create_dir_all(at(p)).expect("mkdir");
    }
    link(&at("one"), &at("to-one"));
    link(&at("two").join("sub"), &at("one").join("to-two"));
    let drawn = diff(&[A]);
    let mut cases = vec![
        ("one/sub/..", true),
        ("one/sub/../../one/sub", true),
        ("to-one", true),
        ("to-one/sub", true),
        ("gone", true),
        ("one/to-two", false),
        ("one/sub/../../two", false),
    ];
    // Windows finds a folder whatever the case of its name.
    if cfg!(windows) {
        cases.extend([("ONE", true), ("One/SUB", true), ("TWO", false)]);
    }
    for (to, kept) in cases {
        let mut state = ticked(&at("one"), "a.rs", &drawn);
        state.sync(TAB, &at(to), Some(&drawn));
        assert_eq!(state.ticked(TAB, "a.rs"), kept, "{to}");
    }
}
