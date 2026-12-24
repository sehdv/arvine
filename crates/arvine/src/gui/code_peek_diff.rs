//! The held review's diffs, read on demand and paired into OLD | NEW rows. Nothing is stored.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use arvine_mux::commit_tree::{CommitTree, DIFF_FLAGS};
use arvine_mux::git::{output_with_timeout, repo_toplevel};
use arvine_mux::review::{classify, ReviewKind, ReviewMode};

use super::diff_view::{parse_unified_diff, unquote, DiffLineKind, ParsedDiffLine};

// shortcut: capped rows and line length instead of a virtual list (wrapped rows differ in
// height); use gpui `list` if long files matter.
const MAX_ROWS: usize = 2000;
const MAX_COLS: usize = 20_000;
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
    /// The line was longer than what is kept.
    pub cut: bool,
}

pub(super) type Row = (Option<Cell>, Option<Cell>);

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FileView {
    pub change: Change,
    pub binary: bool,
    pub rows: Vec<Row>,
    /// Rows beyond the cap.
    pub hidden: usize,
    /// Those of them that have an old side.
    hidden_old: usize,
    /// Added and removed lines, also of hidden rows; None if not known exactly.
    pub counts: Option<(usize, usize)>,
    /// The old path of a rename.
    pub from: Option<String>,
    /// The new path, in the entry for the old path of a rename.
    pub moved_to: Option<String>,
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

#[cfg(test)]
impl FileView {
    /// Without rows, for tests of what is drawn around them.
    pub(super) fn stub(change: Change, counts: Option<(usize, usize)>) -> Self {
        Self {
            change,
            binary: false,
            rows: Vec::new(),
            hidden: 0,
            hidden_old: 0,
            counts,
            from: None,
            moved_to: None,
            notes: Vec::new(),
            unread: None,
        }
    }
}

#[cfg(test)]
impl Loaded {
    /// What `load` makes of a diff's text.
    pub(super) fn parsed(raw: &str, partial: bool) -> Self {
        finished(file_views(raw), partial)
    }
}

/// Characters that draw as nothing, or reorder what is around them: controls, Unicode's
/// default-ignorables (bidi controls and tags included) and the line and paragraph separators.
pub(super) fn hidden_char(c: char) -> bool {
    (c.is_control() && c != '\t')
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// The line as drawn: tabs, carriage returns and invisible characters get a mark.
pub(super) fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => out.push_str("→   "),
            '\r' => out.push('␍'),
            c if hidden_char(c) => out.push_str(&format!("⟨U+{:04X}⟩", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

fn cell(line: Option<u32>, raw: &str, changed: bool) -> Option<Cell> {
    let mut rest = raw.chars();
    rest.next();
    let text: String = rest.by_ref().take(MAX_COLS).collect();
    Some(Cell {
        line: line?,
        text: visible(&text),
        changed,
        cut: rest.next().is_some(),
    })
}

/// Notes for whatever the rows of a file cannot show by themselves.
fn remarks(file: &mut FileView) {
    let cells = || file.rows.iter().flat_map(|(o, n)| o.iter().chain(n));
    let mut out = Vec::new();
    if cells().any(|c| c.cut) {
        out.push(format!("lines longer than {MAX_COLS} characters are cut"));
    }
    if cells().any(|c| c.text.contains('\u{fffd}')) {
        out.push("not valid UTF-8: unreadable bytes show as \u{fffd}".into());
    }
    let twins = file.rows.iter().any(|row| match row {
        (Some(o), Some(n)) => o.changed && o.text.trim_end() == n.text.trim_end(),
        _ => false,
    });
    if twins {
        out.push("some changed lines differ only in ways that do not show".into());
    }
    file.notes.extend(out);
}

/// Which side lacks its final newline, read from the line ahead of git's marker.
fn newline_notes(lines: &[ParsedDiffLine]) -> impl Iterator<Item = String> + '_ {
    lines.windows(2).filter_map(|w| {
        let marker = w[1].kind == DiffLineKind::Meta && w[1].text.starts_with('\\');
        let side = match w[0].kind {
            DiffLineKind::Removed => "the old file has",
            DiffLineKind::Added => "the new file has",
            _ => "both files have",
        };
        marker.then(|| format!("{side} no final newline"))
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
                    None => {
                        open = None;
                        out.push((None, new));
                    }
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
    if head("new file mode 100755").is_some() {
        out.push("new executable file (100755)".into());
    }
    match change {
        Change::Added if empty => out.push("empty file added".into()),
        Change::Deleted if empty => out.push("empty file deleted".into()),
        _ if empty && out.is_empty() => out.push("no text change to show".into()),
        _ => {}
    }
    out
}

fn file_views(raw: &str) -> BTreeMap<String, FileView> {
    let mut out: BTreeMap<String, FileView> = BTreeMap::new();
    // The parser splits on `lines()`, which would swallow a carriage return.
    for section in parse_unified_diff(&raw.replace('\r', "␍")) {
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
        // Diffed with `--text`, so attributes cannot call text binary; NUL bytes decide.
        let nul = section.lines.iter().any(|l| l.text.contains('\0'));
        let binary = nul || meta("Binary files ") || meta("GIT binary patch");
        let rows = if nul {
            Vec::new()
        } else {
            rows(&section.lines)
        };
        let empty = rows.is_empty() && !binary;
        let count = |kind| section.lines.iter().filter(|l| l.kind == kind).count();
        let sums = (count(DiffLineKind::Added), count(DiffLineKind::Removed));
        let counts = (!binary).then_some(sums);
        let mut notes = notes(&section.lines, change, empty);
        notes.extend(newline_notes(&section.lines));
        let meta_after = |start: &str| {
            let mut meta = section
                .lines
                .iter()
                .filter(|l| l.kind == DiffLineKind::Meta);
            meta.find_map(|l| l.text.strip_prefix(start))
        };
        let from = meta_after("rename from ").map(unquote);
        let unread = (empty && (from.is_some() || meta("new mode ")))
            .then(|| from.clone().unwrap_or_else(|| section.path.clone()));
        // A type change comes as a delete and an add of the same path.
        match out.get_mut(&section.path) {
            Some(file) => {
                file.change = Change::Modified;
                file.binary |= binary;
                file.from = file.from.take().or(from);
                let both = file.counts.zip(counts);
                file.counts = both.map(|(a, b)| (a.0 + b.0, a.1 + b.1));
                file.notes.extend(notes);
                file.rows.extend(rows);
            }
            None => {
                let view = FileView {
                    change,
                    binary,
                    rows,
                    hidden: 0,
                    hidden_old: 0,
                    counts,
                    from,
                    moved_to: None,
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
    let hidden = file.rows.get(MAX_ROWS..).unwrap_or_default();
    file.hidden += hidden.len();
    file.hidden_old += hidden.iter().filter(|(old, _)| old.is_some()).count();
    file.rows.truncate(MAX_ROWS);
}

/// A renamed file's note as it holds for the old side alone, if it does.
fn old_side_note(note: &str) -> Option<String> {
    let kept = [
        "submodule: ",
        "symbolic link: ",
        "the old file has ",
        "the file is empty",
        "the content could not be read: ",
        "a commit hook may ",
    ];
    if let Some(rest) = note.strip_prefix("both files have ") {
        return Some(format!("the old file has {rest}"));
    }
    kept.iter()
        .any(|start| note.starts_with(start))
        .then(|| note.into())
}

/// The old path of each rename gets its own entry: it may be listed, and approved, by itself.
/// `partial` diffs lack lines of the old file, so those are not counted.
fn add_moved_from(files: &mut BTreeMap<String, FileView>, partial: bool) {
    let gone: Vec<(String, FileView)> = files
        .iter()
        .filter_map(|(path, file)| {
            let from = file.from.clone()?;
            let rows = file.rows.iter().filter_map(|(old, _)| {
                let old = old.clone()?;
                Some((
                    Some(Cell {
                        changed: true,
                        ..old
                    }),
                    None,
                ))
            });
            let rows: Vec<Row> = rows.collect();
            let whole = !partial && !file.binary && file.hidden == 0 && !rows.is_empty();
            let mut notes = vec![format!("moved to {path}")];
            notes.extend(file.notes.iter().filter_map(|n| old_side_note(n)));
            // The old lines a partial diff leaves out are not known.
            if partial && file.hidden_old > 0 {
                notes.push("more lines are not shown".into());
            }
            let view = FileView {
                change: Change::Deleted,
                binary: file.binary,
                counts: whole.then_some((0, rows.len())),
                from: None,
                moved_to: Some(path.clone()),
                rows,
                hidden: if partial { 0 } else { file.hidden_old },
                hidden_old: file.hidden_old,
                notes,
                unread: None,
            };
            Some((from, view))
        })
        .collect();
    for (path, view) in gone {
        files.entry(path).or_insert(view);
    }
}

/// Git shows no lines for a pure rename or mode change: put the whole file on both sides.
/// `at` names the blob to read for a new and an old path.
fn fill_unchanged(
    git: impl Fn(&[&str]) -> Result<String, String>,
    files: &mut BTreeMap<String, FileView>,
    at: impl Fn(&str, &str) -> String,
) {
    for (path, file) in files {
        let Some(old) = file.unread.take() else {
            continue;
        };
        match git(&["cat-file", "blob", &at(path, &old)]) {
            Ok(text) if text.contains('\0') => {
                file.binary = true;
                file.counts = None;
            }
            Ok(text) if text.is_empty() => file.notes.push("the file is empty".into()),
            Ok(text) => {
                let same = text.split_terminator('\n').zip(1..).map(|(line, n)| {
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

/// The directory a held command acts on, following any `git -C`.
pub(super) fn command_dir(cwd: &Path, argv: &[String]) -> PathBuf {
    argv.split_first()
        .and_then(|(program, args)| classify(ReviewMode::Heavy, program, args, cwd))
        .map_or_else(|| cwd.to_path_buf(), |(_, dir)| dir)
}

fn repo_root(cwd: &Path, argv: &[String]) -> PathBuf {
    let dir = command_dir(cwd, argv);
    repo_toplevel(&dir).unwrap_or(dir)
}

fn run(command: &mut Command) -> Result<String, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let out = output_with_timeout(command, TIMEOUT).map_err(|e| format!("run {program}: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn output(root: &Path, program: &str, args: &[String]) -> Result<String, String> {
    run(Command::new(program).current_dir(root).args(args))
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_string()).collect()
}

/// The files a held commit would change, from the tree git says it would land.
fn load_commit(cwd: &Path, argv: &[String]) -> Result<BTreeMap<String, FileView>, String> {
    let args = argv.get(1..).unwrap_or_default();
    let Some(landing) = CommitTree::new(cwd, args)? else {
        let view = FileView {
            change: Change::Modified,
            binary: false,
            rows: Vec::new(),
            hidden: 0,
            hidden_old: 0,
            counts: None,
            from: None,
            moved_to: None,
            notes: vec!["interactive commit: what it takes is chosen when it runs".into()],
            unread: None,
        };
        return Ok(BTreeMap::from([("(interactive)".to_string(), view)]));
    };
    let mut files = file_views(&landing.diff(&["-p"])?);
    let base = &landing.base;
    fill_unchanged(
        |args| landing.git(args),
        &mut files,
        |_, old| format!("{base}:{old}"),
    );
    if landing.hooked {
        for file in files.values_mut() {
            file.notes
                .push("a commit hook may change what lands".into());
        }
    }
    Ok(files)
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
fn range_diff(root: &Path, base: &str, head: &str) -> Option<String> {
    // Neither end may be read by git as an option.
    if base.is_empty() || base.starts_with('-') || head.starts_with('-') {
        return None;
    }
    let mut args = strings(&["-c", "core.quotepath=false"]);
    args.extend(strings(&["-c", "diff.suppressBlankEmpty=false", "diff"]));
    args.extend(strings(&DIFF_FLAGS));
    args.extend([format!("{base}...{head}"), "--".into()]);
    output(root, "git", &args).ok()
}

fn load_merge(cwd: &Path, argv: &[String], snapshot: &str) -> Result<Loaded, String> {
    let root = repo_root(cwd, argv);
    let pr = pr_diff_args(argv)?;
    // `local <oid>` means `gh` could not name the PR head; the local branch is not the PR.
    let head = snapshot
        .trim()
        .strip_prefix("pr ")
        .ok_or("gh could not name the head of the pull request; run the merge again")?;
    let mut view = strings(&["pr", "view", "--json", "baseRefOid", "--jq", ".baseRefOid"]);
    view.extend_from_slice(pr.get(3..).unwrap_or_default());
    let local = output(&root, "gh", &view)
        .ok()
        .and_then(|base| range_diff(&root, base.trim(), head));
    let (raw, partial) = match local {
        Some(raw) => (raw, false),
        None => (output(&root, "gh", &pr)?, true),
    };
    let mut files = file_views(&raw);
    if !partial {
        let git = |args: &[&str]| output(&root, "git", &strings(args));
        fill_unchanged(git, &mut files, |new, _| format!("{head}:{new}"));
    }
    Ok(Loaded { files, partial })
}

/// Blocking: every file diff of what the held command would land.
pub(super) fn load(
    kind: ReviewKind,
    cwd: &Path,
    argv: &[String],
    snapshot: &str,
) -> Result<Loaded, String> {
    let loaded = match kind {
        ReviewKind::GitCommit => Loaded {
            files: load_commit(cwd, argv)?,
            partial: false,
        },
        ReviewKind::GhPrMerge => load_merge(cwd, argv, snapshot)?,
    };
    Ok(finished(loaded.files, loaded.partial))
}

/// Adds the old ends of renames and what the rows cannot show.
fn finished(mut files: BTreeMap<String, FileView>, partial: bool) -> Loaded {
    // First, so that each end gets the remarks of its own rows.
    add_moved_from(&mut files, partial);
    files.values_mut().for_each(remarks);
    Loaded { files, partial }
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
    fn added_lines_beyond_the_removed_ones_each_get_a_row() {
        let raw = "diff --git a/f b/f\n@@ -1 +1,3 @@\n-a\n+x\n+y\n+z\n";
        assert_eq!(
            shown(&file_views(raw)["f"].rows),
            [pair("1:a*", "1:x*"), pair("", "2:y*"), pair("", "3:z*")]
        );
    }

    /// A diff of one file, with the cells each side must show and the rows it must take.
    #[derive(Default)]
    struct Made {
        raw: String,
        old: Vec<(u32, String)>,
        new: Vec<(u32, String)>,
        rows: usize,
        at: (u32, u32),
    }

    impl Made {
        fn hunk(&mut self, start: u32) {
            self.at = (start, start);
            self.raw += &format!("@@ -{start} +{start} @@\n");
        }

        fn context(&mut self) {
            let text = format!("c{}", self.rows);
            self.raw += &format!(" {text}\n");
            self.old.push((self.at.0, text.clone()));
            self.new.push((self.at.1, text));
            self.at = (self.at.0 + 1, self.at.1 + 1);
            self.rows += 1;
        }

        fn run(&mut self, removed: usize, added: usize, marker: bool) {
            let row = self.rows;
            for i in 0..removed {
                let text = format!("r{row}.{i}");
                self.raw += &format!("-{text}\n");
                self.old.push((self.at.0, text));
                self.at.0 += 1;
            }
            if marker {
                self.raw += "\\ No newline at end of file\n";
            }
            for i in 0..added {
                let text = format!("a{row}.{i}");
                self.raw += &format!("+{text}\n");
                self.new.push((self.at.1, text));
                self.at.1 += 1;
            }
            self.rows += removed.max(added);
        }

        /// Both sides hold their lines in order, and every row holds something.
        fn check(&self) {
            let file = &file_views(&format!("diff --git a/f b/f\n{}", self.raw))["f"];
            let side = |pick: fn(&Row) -> Option<&Cell>| {
                let cells = file.rows.iter().filter_map(pick);
                cells.map(|c| (c.line, c.text.clone())).collect::<Vec<_>>()
            };
            let old = side(|r| r.0.as_ref());
            let new = side(|r| r.1.as_ref());
            if file.hidden == 0 {
                assert_eq!(old, self.old, "{}", self.raw);
                assert_eq!(new, self.new, "{}", self.raw);
            }
            assert!(file.rows.iter().all(|r| r.0.is_some() || r.1.is_some()));
            assert_eq!(file.rows.len() + file.hidden, self.rows, "{}", self.raw);
        }
    }

    #[test]
    fn every_changed_line_is_shown_for_any_mix_of_removed_and_added() {
        for (r, a) in (0..=6).flat_map(|r| (0..=6).map(move |a| (r, a))) {
            for marker in [false, true] {
                let mut one = Made::default();
                one.hunk(1);
                one.run(r, a, marker);
                one.check();

                let mut runs = Made::default();
                runs.hunk(1);
                runs.run(r, a, marker);
                runs.context();
                runs.run(a, r, marker);
                runs.check();

                let mut hunks = Made::default();
                hunks.hunk(1);
                hunks.run(r, a, marker);
                hunks.hunk(100);
                hunks.run(a, r, marker);
                hunks.check();
            }
        }
    }

    #[test]
    fn rows_past_the_cap_are_counted_exactly() {
        for (r, a) in [
            (1, MAX_ROWS + 3),
            (MAX_ROWS + 3, 1),
            (MAX_ROWS, MAX_ROWS + 3),
        ] {
            let mut made = Made::default();
            made.hunk(1);
            made.run(r, a, false);
            made.check();
        }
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
        assert_eq!(file.counts, Some((MAX_ROWS + 5, 0)));
    }

    #[test]
    fn counts_are_of_changed_lines_and_missing_where_not_exact() {
        let raw = "diff --git a/f b/f\n@@ -1,3 +1,3 @@\n a\n-b\n-c\n+B\n d\n+e\n\
                   diff --git a/b b/b\nindex 1..2\nBinary files a/b and b/b differ\n\
                   diff --git a/o b/r\nrename from o\nrename to r\n\
                   @@ -1,2 +1,2 @@\n a\n-b\n+c\n";
        for (partial, old_end) in [(false, Some((0, 2))), (true, None)] {
            let mut files = file_views(raw);
            add_moved_from(&mut files, partial);
            assert_eq!(files["f"].counts, Some((2, 2)));
            assert_eq!(files["b"].counts, None);
            assert_eq!(files["r"].counts, Some((1, 1)));
            assert_eq!(files["r"].from.as_deref(), Some("o"));
            assert_eq!(files["o"].counts, old_end, "partial: {partial}");
        }
        let long = "-x\n".repeat(MAX_ROWS + 5);
        let raw =
            format!("diff --git a/o b/r\nrename from o\nrename to r\n@@ -1,9999 +1 @@\n{long}+a\n");
        let mut files = file_views(&raw);
        add_moved_from(&mut files, false);
        assert_eq!(files["r"].counts, Some((1, MAX_ROWS + 5)));
        // A type change comes in two sections.
        let raw = "diff --git a/f b/f\ndeleted file mode 100644\n@@ -1,2 +0,0 @@\n-x\n-y\n\
                   diff --git a/f b/f\nnew file mode 120000\n@@ -0,0 +1 @@\n+z\n";
        assert_eq!(file_views(raw)["f"].counts, Some((1, 2)));
        assert_eq!(files["o"].counts, None);
    }

    #[test]
    fn a_quoted_old_name_is_read_as_the_name_itself() {
        let raw = "diff --git \"a/\\303\\251\" b/r\nsimilarity index 100%\n\
                   rename from \"\\303\\251\"\nrename to r\n";
        let mut files = file_views(raw);
        add_moved_from(&mut files, false);
        assert_eq!(files["r"].from.as_deref(), Some("é"));
        assert_eq!(files["é"].change, Change::Deleted);
    }

    const RENAME: &str = "diff --git a/o b/r\nrename from o\nrename to r\n";

    #[test]
    fn the_old_end_of_a_rename_has_the_notes_true_of_its_own_rows() {
        let long = "x".repeat(MAX_COLS + 5);
        let cut = format!("lines longer than {MAX_COLS} characters are cut");
        let bytes = "not valid UTF-8: unreadable bytes show as \u{fffd}";
        let end = "\\ No newline at end of file";
        for (lines, want) in [
            (format!("-{long}\n+b\n"), vec![cut.as_str()]),
            (format!("-a\n+{long}\n"), vec![]),
            ("-\u{fffd}\n+b\n".into(), vec![bytes]),
            ("-a\n+\u{fffd}\n".into(), vec![]),
            // Differs only in ways that do not show: no matter for one side alone.
            ("-a \n+a\n".into(), vec![]),
            (
                format!("-a\n{end}\n+b\n"),
                vec!["the old file has no final newline"],
            ),
            (format!("-a\n+b\n{end}\n"), vec![]),
            (
                format!("-a\n+b\n c\n{end}\n"),
                vec!["the old file has no final newline"],
            ),
        ] {
            let raw = format!("{RENAME}@@ -1,2 +1,2 @@\n{lines}");
            let loaded = Loaded::parsed(&raw, false);
            let notes = &loaded.files["o"].notes;
            assert_eq!(notes[0], "moved to r");
            assert_eq!(notes[1..], want, "{:.40}", lines);
        }
        let mut files = file_views(RENAME);
        let hook = "a commit hook may change what lands";
        for file in files.values_mut() {
            file.notes.push(hook.into());
        }
        assert_eq!(finished(files, false).files["o"].notes[1..], [hook]);
        let link = format!("{RENAME}index 1..2 120000\n@@ -1 +1 @@\n-a\n+b\n");
        let notes = &Loaded::parsed(&link, false).files["o"].notes;
        assert_eq!(notes[1..], ["symbolic link: the lines are its target"]);
    }

    #[test]
    fn what_went_wrong_reading_a_renamed_file_is_said_at_both_ends() {
        for (read, want) in [
            (Ok(String::new()), "the file is empty"),
            (
                Err("gone".to_string()),
                "the content could not be read: gone",
            ),
        ] {
            let mut files = file_views(RENAME);
            fill_unchanged(|_| read.clone(), &mut files, |_, old| old.into());
            let loaded = finished(files, false);
            for path in ["o", "r"] {
                let notes = &loaded.files[path].notes;
                assert_eq!(notes.iter().filter(|n| *n == want).count(), 1, "{path}");
            }
        }
    }

    #[test]
    fn the_old_end_of_a_rename_says_how_many_old_lines_are_not_shown() {
        let (old, new) = ("-x\n".repeat(MAX_ROWS + 5), "+y\n".repeat(MAX_ROWS + 5));
        let more = "more lines are not shown";
        let raw = |lines: &str| format!("{RENAME}@@ -1,9999 +1,9999 @@\n{lines}");
        for (lines, partial, hidden, said) in [
            (old.clone() + "+y\n", false, 5, false),
            (format!("-x\n{new}"), false, 0, false),
            (format!("{new} c\n-x\n"), false, 2, false),
            (old, true, 0, true),
            (format!("-x\n{new}"), true, 0, false),
        ] {
            let loaded = Loaded::parsed(&raw(&lines), partial);
            let file = &loaded.files["o"];
            assert!(loaded.files["r"].hidden > 0);
            assert_eq!(file.hidden, hidden, "{:.9} {partial}", lines);
            assert_eq!(file.notes.iter().any(|n| n == more), said);
            assert_eq!(file.counts, None);
        }
    }

    #[test]
    fn the_old_path_of_a_capped_rename_counts_only_hidden_old_lines() {
        let body = " c\n".repeat(MAX_ROWS) + "-r\n-r\n c\n+a\n+a\n+a\n+a\n";
        let raw = format!("diff --git a/o b/n\nrename from o\nrename to n\n@@ -1 +1 @@\n{body}");
        let more = "more lines are not shown";
        for (partial, hidden, notes) in [
            (false, 3, vec!["moved to n"]),
            (true, 0, vec!["moved to n", more]),
        ] {
            let mut files = file_views(&raw);
            add_moved_from(&mut files, partial);
            assert_eq!(files["n"].hidden, 7);
            assert_eq!(
                (files["o"].rows.len(), files["o"].hidden),
                (MAX_ROWS, hidden)
            );
            assert_eq!(files["o"].notes, notes, "partial: {partial}");
        }
    }

    #[test]
    fn pr_diff_names_the_merged_pr_or_gives_up() {
        let got = pr_diff_args(&words("gh -R o/r pr merge 5 --squash -b text"));
        assert_eq!(got.unwrap().join(" "), "pr diff --color=never --repo o/r 5");
        assert!(pr_diff_args(&words("gh pr merge -sd 5")).is_err());
    }

    #[test]
    fn invisible_differences_are_marked_or_noted() {
        assert_eq!(visible("\ta\r\u{202e}"), "→   a␍⟨U+202E⟩");
        let raw = "diff --git a/f b/f\n@@ -1 +1 @@\n-a \n+a\n\\ No newline at end of file\n";
        let mut file = file_views(raw).remove("f").unwrap();
        remarks(&mut file);
        assert_eq!(
            file.notes,
            [
                "the new file has no final newline",
                "some changed lines differ only in ways that do not show"
            ]
        );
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
        git("config user.name t");
        git("config user.email t@t");
        (repo, git)
    }

    #[test]
    fn nul_bytes_make_a_file_binary_and_hooks_and_interactive_commits_are_noted() {
        let (repo, git) = repo();
        std::fs::write(repo.path().join("a"), "x\0y\n").unwrap();
        git("add a");
        std::fs::write(repo.path().join(".git/hooks/prepare-commit-msg"), "").unwrap();
        let shown =
            |line: &str| load(ReviewKind::GitCommit, repo.path(), &words(line), "").unwrap();
        let file = &shown("git commit -m x").files["a"];
        assert!(file.binary && file.rows.is_empty());
        assert_eq!(file.notes, ["a commit hook may change what lands"]);
        assert!(shown("git commit -p").files.contains_key("(interactive)"));
    }

    #[test]
    fn a_preview_leaves_the_real_index_and_worktree_alone() {
        let (repo, git) = repo();
        std::fs::write(repo.path().join("a"), "one\n").unwrap();
        git("add a");
        git("commit -q -m base");
        std::fs::write(repo.path().join("a"), "two\n").unwrap();
        let index = || std::fs::read(repo.path().join(".git/index")).unwrap();
        let before = index();
        for line in [
            "git commit -am x",
            "git commit -m x -- a",
            "git commit -i a",
        ] {
            let loaded = load(ReviewKind::GitCommit, repo.path(), &words(line), "").unwrap();
            assert_eq!(shown(&loaded.files["a"].rows), [pair("1:one*", "1:two*")]);
        }
        assert_eq!(index(), before);
        assert_eq!(git("status --porcelain"), " M a\n");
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
        let head = git("rev-parse HEAD");
        let raw = range_diff(repo.path(), "main", head.trim()).unwrap();
        assert_eq!(file_views(&raw)["a"].rows.len(), 20);
        let snapshot = format!("local {head}");
        let argv = words("gh pr merge");
        assert!(load(ReviewKind::GhPrMerge, repo.path(), &argv, &snapshot).is_err());
    }
}
