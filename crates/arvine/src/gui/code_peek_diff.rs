//! The held review's diffs, read on demand and paired into OLD | NEW rows. Nothing is stored.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use arvine_mux::git::{output_with_timeout, repo_toplevel};
use arvine_mux::review::{classify, commit_takes, ReviewKind, ReviewMode};

use super::diff_view::{parse_unified_diff, unquote, DiffLineKind, ParsedDiffLine};

// shortcut: capped rows and line length instead of a virtual list (wrapped rows differ in
// height); use gpui `list` if long files matter.
const MAX_ROWS: usize = 2000;
const MAX_COLS: usize = 2000;
/// A stalled `git` or `gh` ends in an error the view offers to retry.
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// One side of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cell {
    pub line: u32,
    pub text: String,
    pub changed: bool,
}

pub(super) type Row = (Option<Cell>, Option<Cell>);

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FileView {
    pub change: Change,
    pub binary: bool,
    pub rows: Vec<Row>,
    /// Rows beyond the cap.
    pub hidden: usize,
    /// What the rows alone do not say; never empty when there are no rows.
    pub notes: Vec<String>,
    /// The old path of a rename or mode change whose text is still to be read.
    unread: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct Loaded {
    pub files: BTreeMap<String, FileView>,
    /// Only a few lines around each change, not the whole file.
    pub partial: bool,
}

fn cell(line: Option<u32>, raw: &str, changed: bool) -> Option<Cell> {
    let text = raw.get(1..).unwrap_or_default().chars().take(MAX_COLS);
    Some(Cell {
        line: line?,
        text: text.collect::<String>().replace('\t', "    "),
        changed,
    })
}

/// Pairs each run of removed lines with the added lines that follow it.
fn rows(lines: &[ParsedDiffLine]) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    // First row of the current run that still has an empty right side.
    let mut open: Option<usize> = None;
    for l in lines {
        match l.kind {
            DiffLineKind::Removed => {
                open.get_or_insert(out.len());
                out.push((cell(l.old_line, &l.text, true), None));
            }
            DiffLineKind::Added => {
                let new = cell(l.new_line, &l.text, true);
                match open.filter(|&i| i < out.len()) {
                    Some(i) => {
                        out[i].1 = new;
                        open = Some(i + 1);
                    }
                    None => out.push((None, new)),
                }
            }
            DiffLineKind::Context => {
                open = None;
                out.push((
                    cell(l.old_line, &l.text, false),
                    cell(l.new_line, &l.text, false),
                ));
            }
            DiffLineKind::HunkHeader => open = None,
            // "\ No newline at end of file" sits between the two halves of a run.
            DiffLineKind::Meta => {}
        }
    }
    out
}

/// The notes of one diff section, from the lines ahead of its first hunk.
fn notes(lines: &[ParsedDiffLine], change: Change, empty: bool) -> Vec<String> {
    let head = |start: &str| {
        lines
            .iter()
            .filter(|l| l.kind == DiffLineKind::Meta)
            .find_map(|l| l.text.strip_prefix(start))
    };
    let mut out = Vec::new();
    let same = if empty { ", content unchanged" } else { "" };
    if let Some(from) = head("rename from ") {
        out.push(format!("renamed from {from}{same}"));
    }
    if let (Some(old), Some(new)) = (head("old mode "), head("new mode ")) {
        out.push(format!("mode changed from {old} to {new}{same}"));
    }
    let mode = |mode: &str| {
        lines
            .iter()
            .any(|l| l.kind == DiffLineKind::Meta && l.text.ends_with(mode))
    };
    if mode(" 160000") {
        out.push("submodule: the lines are the commit it points to".into());
    }
    if mode(" 120000") {
        out.push("symbolic link: the lines are its target".into());
    }
    if empty && out.is_empty() {
        out.push(match change {
            Change::Added => "empty file added".into(),
            Change::Deleted => "empty file deleted".into(),
            _ => "no text change to show".into(),
        });
    }
    out
}

fn file_views(raw: &str) -> BTreeMap<String, FileView> {
    let mut out: BTreeMap<String, FileView> = BTreeMap::new();
    for section in parse_unified_diff(raw) {
        let meta = |start: &str| {
            section
                .lines
                .iter()
                .any(|l| l.kind == DiffLineKind::Meta && l.text.starts_with(start))
        };
        let change = if meta("new file mode") {
            Change::Added
        } else if meta("deleted file mode") {
            Change::Deleted
        } else if meta("rename from") {
            Change::Renamed
        } else {
            Change::Modified
        };
        let binary = meta("Binary files ") || meta("GIT binary patch");
        let rows = rows(&section.lines);
        let empty = rows.is_empty() && !binary;
        let notes = notes(&section.lines, change, empty);
        let meta_after = |start: &str| {
            let mut meta = section
                .lines
                .iter()
                .filter(|l| l.kind == DiffLineKind::Meta);
            meta.find_map(|l| l.text.strip_prefix(start))
        };
        let unread = (empty && (meta_after("rename from ").is_some() || meta("new mode ")))
            .then(|| meta_after("rename from ").map_or_else(|| section.path.clone(), unquote));
        // A type change comes as a delete and an add of the same path.
        match out.get_mut(&section.path) {
            Some(file) => {
                file.change = Change::Modified;
                file.binary |= binary;
                file.notes.extend(notes);
                file.rows.extend(rows);
            }
            None => {
                let view = FileView {
                    change,
                    binary,
                    rows,
                    hidden: 0,
                    notes,
                    unread,
                };
                out.insert(section.path, view);
            }
        }
    }
    out.values_mut().for_each(cap);
    out
}

fn cap(file: &mut FileView) {
    file.hidden += file.rows.len().saturating_sub(MAX_ROWS);
    file.rows.truncate(MAX_ROWS);
}

/// Git shows no lines for a pure rename or mode change: put the whole file on both sides.
/// `at` names the blob to read for a new and an old path.
fn fill_unchanged(
    root: &Path,
    files: &mut BTreeMap<String, FileView>,
    at: impl Fn(&str, &str) -> String,
) {
    for (path, file) in files {
        let Some(old) = file.unread.take() else {
            continue;
        };
        let args = ["cat-file".into(), "blob".into(), at(path, &old)];
        match output(root, "git", &args) {
            Ok(text) if text.contains('\0') => file.binary = true,
            Ok(text) if text.is_empty() => file.notes.push("the file is empty".into()),
            Ok(text) => {
                let same = text.lines().zip(1..).map(|(line, n)| {
                    let side = cell(Some(n), &format!(" {line}"), false);
                    (side.clone(), side)
                });
                file.rows = same.collect();
                cap(file);
            }
            Err(e) => file
                .notes
                .push(format!("the content could not be read: {e}")),
        }
    }
}

/// The repository the command acts on, following any `git -C`.
fn repo_root(cwd: &Path, argv: &[String]) -> PathBuf {
    let dir = argv
        .split_first()
        .and_then(|(program, args)| classify(ReviewMode::Heavy, program, args, cwd))
        .map_or_else(|| cwd.to_path_buf(), |(_, dir)| dir);
    repo_toplevel(&dir).unwrap_or(dir)
}

fn output(root: &Path, program: &str, args: &[String]) -> Result<String, String> {
    let mut command = Command::new(program);
    command.current_dir(root).args(args);
    let out =
        output_with_timeout(&mut command, TIMEOUT).map_err(|e| format!("run {program}: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `git diff` with whole files; the user's config must not change what is parsed.
fn diff_args() -> Vec<String> {
    [
        "-c",
        "diff.mnemonicPrefix=false",
        "-c",
        "diff.noprefix=false",
        "-c",
        "core.quotepath=false",
        "diff",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--submodule=short",
        "-M",
        "-U1000000",
    ]
    .map(String::from)
    .to_vec()
}

/// What the commit would record: the index, or the worktree for `-a` and pathspec commits.
fn commit_diff_args(argv: &[String]) -> Vec<String> {
    let (worktree, amend) = commit_takes(argv);
    let mut out = diff_args();
    if !worktree {
        out.push("--cached".into());
    }
    if amend {
        out.push("HEAD^".into());
    } else if worktree {
        out.push("HEAD".into());
    }
    out
}

/// A root commit has no `HEAD^` and a new repository no `HEAD`: diff those against nothing.
fn empty_tree_if_missing(root: &Path, args: &mut [String]) -> Result<(), String> {
    let Some(base) = args.iter_mut().find(|a| *a == "HEAD" || *a == "HEAD^") else {
        return Ok(());
    };
    let verify = ["rev-parse", "-q", "--verify", base].map(String::from);
    if output(root, "git", &verify).is_err() {
        // Asked of git because the id differs between SHA-1 and SHA-256 repositories.
        let tree = ["hash-object", "-t", "tree", "--stdin"].map(String::from);
        *base = output(root, "git", &tree)?.trim().to_string();
    }
    Ok(())
}

/// `gh pr diff` of the PR the merge names. Unknown flags give no preview rather than
/// the diff of another PR.
fn pr_diff_args(argv: &[String]) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut repo = None;
    let mut args = argv.iter().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-R" | "--repo" => repo = args.next(),
            "-b" | "--body" | "-t" | "--subject" => {
                args.next();
            }
            "-s" | "--squash" | "-m" | "--merge" | "-r" | "--rebase" | "-d" | "--delete-branch"
            | "--auto" | "--admin" => {}
            flag if flag.starts_with('-') => return Err(format!("No preview with {flag}")),
            _ => words.push(arg.clone()),
        }
    }
    let mut out: Vec<String> = ["pr", "diff", "--color=never"].map(String::from).to_vec();
    if let Some(repo) = repo {
        out.extend(["--repo".to_string(), repo.clone()]);
    }
    // The first two words are `pr merge`.
    out.extend(words.into_iter().skip(2).take(1));
    Ok(out)
}

/// Whole-file `base...head` diff, when both ends are in the local repository.
/// `snapshot` names the head the review holds: `pr <oid>` or `local <oid>`.
fn local_pr_diff(root: &Path, pr: &[String], snapshot: &str) -> Option<String> {
    let (source, head) = snapshot.trim().split_once(' ')?;
    let bases = if source == "pr" {
        let mut view: Vec<String> = ["pr", "view", "--json", "baseRefOid", "--jq", ".baseRefOid"]
            .map(String::from)
            .to_vec();
        view.extend_from_slice(pr.get(3..)?);
        vec![output(root, "gh", &view).ok()?.trim().to_string()]
    } else {
        [
            "origin/HEAD",
            "origin/main",
            "origin/master",
            "main",
            "master",
        ]
        .map(String::from)
        .to_vec()
    };
    // Neither end may be read by git as an option.
    bases
        .iter()
        .filter(|b| !b.is_empty() && !b.starts_with('-') && !head.starts_with('-'))
        .find_map(|base| {
            let mut args = diff_args();
            args.extend([format!("{base}...{head}"), "--".into()]);
            output(root, "git", &args).ok()
        })
}

/// Blocking: every file diff of what the held command would land.
pub(super) fn load(
    kind: ReviewKind,
    cwd: &Path,
    argv: &[String],
    snapshot: &str,
) -> Result<Loaded, String> {
    let root = repo_root(cwd, argv);
    // Where the text of an unchanged file is read from, when it is in the repository.
    let mut head = None;
    let (raw, partial) = match kind {
        ReviewKind::GitCommit => {
            let mut args = commit_diff_args(argv);
            empty_tree_if_missing(&root, &mut args)?;
            (output(&root, "git", &args)?, false)
        }
        ReviewKind::GhPrMerge => {
            let pr = pr_diff_args(argv)?;
            match local_pr_diff(&root, &pr, snapshot) {
                Some(raw) => {
                    head = snapshot.trim().split_once(' ').map(|(_, oid)| oid);
                    (raw, false)
                }
                None => (output(&root, "gh", &pr)?, true),
            }
        }
    };
    let mut files = file_views(&raw);
    match (kind, head) {
        (ReviewKind::GitCommit, _) => {
            let base = if commit_takes(argv).1 {
                "HEAD^"
            } else {
                "HEAD"
            };
            fill_unchanged(&root, &mut files, |_, old| format!("{base}:{old}"));
        }
        (ReviewKind::GhPrMerge, Some(head)) => {
            fill_unchanged(&root, &mut files, |new, _| format!("{head}:{new}"));
        }
        (ReviewKind::GhPrMerge, None) => {}
    }
    Ok(Loaded { files, partial })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    /// `(old, new)` as `line:text`, `*` marking a tinted side.
    fn shown(rows: &[Row]) -> Vec<(String, String)> {
        let side = |c: &Option<Cell>| {
            c.as_ref().map_or_else(String::new, |c| {
                let mark = if c.changed { "*" } else { "" };
                format!("{}:{}{mark}", c.line, c.text)
            })
        };
        rows.iter().map(|(o, n)| (side(o), side(n))).collect()
    }

    fn pair(o: &str, n: &str) -> (String, String) {
        (o.into(), n.into())
    }

    #[test]
    fn modified_lines_are_paired_and_the_rest_left_blank() {
        let raw = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,4 +1,4 @@\n a\n-b\n-c\n\
                   +B\n d\n+e\n";
        let file = &file_views(raw)["f"];
        assert_eq!(file.change, Change::Modified);
        assert_eq!(
            shown(&file.rows),
            [
                pair("1:a", "1:a"),
                pair("2:b*", "2:B*"),
                pair("3:c*", ""),
                pair("4:d", "3:d"),
                pair("", "4:e*"),
            ]
        );
    }

    #[test]
    fn a_missing_final_newline_keeps_the_pair_together() {
        let raw = "diff --git a/f b/f\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n";
        assert_eq!(shown(&file_views(raw)["f"].rows), [pair("1:a*", "1:b*")]);
    }

    #[test]
    fn status_follows_the_diff_header() {
        let raw = "diff --git a/n b/n\nnew file mode 100644\n@@ -0,0 +1 @@\n+x\n\
                   diff --git a/d b/d\ndeleted file mode 100644\n@@ -1 +0,0 @@\n-x\n\
                   diff --git a/o b/r\nsimilarity index 100%\nrename from o\nrename to r\n\
                   diff --git a/b b/b\nindex 1..2\nBinary files a/b and b/b differ\n";
        let files = file_views(raw);
        assert_eq!(files["n"].change, Change::Added);
        assert_eq!(shown(&files["n"].rows), [pair("", "1:x*")]);
        assert_eq!(files["d"].change, Change::Deleted);
        assert_eq!(shown(&files["d"].rows), [pair("1:x*", "")]);
        assert_eq!(files["r"].change, Change::Renamed);
        assert!(files["b"].binary && files["b"].rows.is_empty());
    }

    #[test]
    fn sections_without_lines_are_explained() {
        let raw = "diff --git a/o b/r\nsimilarity index 100%\nrename from o\nrename to r\n\
                   diff --git a/m b/m\nold mode 100644\nnew mode 100755\n\
                   diff --git a/n b/n\nnew file mode 100644\nindex 0..e\n\
                   diff --git a/d b/d\ndeleted file mode 100644\nindex e..0\n\
                   diff --git a/s b/s\nindex 1..2 160000\n@@ -1 +1 @@\n-Subproject commit 1\n\
                   +Subproject commit 2\n\
                   diff --git a/l b/l\nnew file mode 120000\n@@ -0,0 +1 @@\n+target\n";
        let files = file_views(raw);
        for (path, want) in [
            ("r", "renamed from o, content unchanged"),
            ("m", "mode changed from 100644 to 100755, content unchanged"),
            ("n", "empty file added"),
            ("d", "empty file deleted"),
            ("s", "submodule: the lines are the commit it points to"),
            ("l", "symbolic link: the lines are its target"),
        ] {
            assert_eq!(files[path].notes, [want], "{path}");
        }
    }

    #[test]
    fn a_pure_rename_or_mode_change_shows_the_whole_file_on_both_sides() {
        let (repo, git) = repo();
        std::fs::write(repo.path().join("a"), "one\ntwo\n").unwrap();
        std::fs::write(repo.path().join("x"), "run\n").unwrap();
        git("add a x");
        git("commit -q -m base");
        git("mv a b");
        git("update-index --chmod=+x x");
        let argv = words("git commit -m x");
        let loaded = load(ReviewKind::GitCommit, repo.path(), &argv, "").unwrap();
        assert_eq!(
            shown(&loaded.files["b"].rows),
            [pair("1:one", "1:one"), pair("2:two", "2:two")]
        );
        assert_eq!(shown(&loaded.files["x"].rows), [pair("1:run", "1:run")]);
    }

    #[test]
    fn long_files_are_capped_and_counted() {
        let body = "+x\n".repeat(MAX_ROWS + 5);
        let raw = format!("diff --git a/f b/f\n@@ -0,0 +1,9999 @@\n{body}");
        let file = &file_views(&raw)["f"];
        assert_eq!((file.rows.len(), file.hidden), (MAX_ROWS, 5));
    }

    #[test]
    fn commit_diff_follows_what_the_commit_takes() {
        for (line, want) in [
            ("git commit -m x", "--cached"),
            ("git commit -am x", "HEAD"),
            ("git commit --message a-b", "--cached"),
            ("git commit -m x src/a", "HEAD"),
            ("git commit --amend", "--cached HEAD^"),
        ] {
            let args = commit_diff_args(&words(line));
            let start = args.iter().position(|a| a == "-U1000000").unwrap() + 1;
            assert_eq!(args[start..].join(" "), want, "{line}");
        }
    }

    fn repo() -> (tempfile::TempDir, impl Fn(&str) -> String) {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().to_path_buf();
        let git = move |args: &str| {
            let mut all = words("-c user.email=t@t -c user.name=t -c commit.gpgsign=false");
            all.extend(words(args));
            output(&root, "git", &all).unwrap()
        };
        git("init -q -b main");
        (repo, git)
    }

    #[test]
    fn commits_without_a_parent_are_previewed_against_nothing() {
        let (repo, git) = repo();
        let shows = |line: &str| {
            let loaded = load(ReviewKind::GitCommit, repo.path(), &words(line), "").unwrap();
            assert_eq!(
                shown(&loaded.files["a"].rows),
                [pair("", "1:one*")],
                "{line}"
            );
            assert!(!loaded.partial);
        };
        std::fs::write(repo.path().join("a"), "one\n").unwrap();
        git("add a");
        shows("git commit -am x");
        git("commit -q -m x");
        shows("git commit --amend --no-edit");
    }

    #[test]
    fn a_merge_with_local_objects_shows_whole_files() {
        let (repo, git) = repo();
        let text: String = (1..=20).map(|n| format!("{n}\n")).collect();
        std::fs::write(repo.path().join("a"), &text).unwrap();
        git("add a");
        git("commit -q -m base");
        git("checkout -q -b topic");
        std::fs::write(repo.path().join("a"), text.replace("20\n", "twenty\n")).unwrap();
        git("commit -q -am change");
        let snapshot = format!("local {}", git("rev-parse HEAD"));
        let loaded = load(
            ReviewKind::GhPrMerge,
            repo.path(),
            &words("gh pr merge"),
            &snapshot,
        )
        .unwrap();
        assert_eq!(loaded.files["a"].rows.len(), 20);
        assert!(!loaded.partial);
    }
}
