//! The held review's diffs, read on demand and paired into OLD | NEW rows. Nothing is stored.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use arvine_mux::git::{output_with_timeout, repo_toplevel};
use arvine_mux::review::{classify, commit_plan, CommitPlan, ReviewKind, ReviewMode};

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

/// Characters that draw as nothing, or reorder what is around them.
fn hidden_char(c: char) -> bool {
    (c.is_control() && c != '\t')
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// The line as drawn: tabs, carriage returns and invisible characters get a mark.
fn visible(text: &str) -> String {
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
        let binary = meta("Binary files ") || meta("GIT binary patch");
        let rows = rows(&section.lines);
        let empty = rows.is_empty() && !binary;
        let mut notes = notes(&section.lines, change, empty);
        notes.extend(newline_notes(&section.lines));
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

/// The old path of each rename gets its own entry: it may be listed, and approved, by itself.
fn add_moved_from(files: &mut BTreeMap<String, FileView>) {
    let gone: Vec<(String, FileView)> = files
        .iter()
        .filter_map(|(path, file)| {
            let from = file.notes.iter().find_map(|n| {
                n.strip_prefix("renamed from ")
                    .map(|n| n.trim_end_matches(", content unchanged"))
            })?;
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
            let view = FileView {
                change: Change::Deleted,
                binary: file.binary,
                rows: rows.collect(),
                hidden: file.hidden,
                notes: vec![format!("moved to {path}")],
                unread: None,
            };
            Some((unquote(from), view))
        })
        .collect();
    for (path, view) in gone {
        files.entry(path).or_insert(view);
    }
}

/// Git shows no lines for a pure rename or mode change: put the whole file on both sides.
/// `at` names the blob to read for a new and an old path.
fn fill_unchanged(
    repo: &Repo,
    files: &mut BTreeMap<String, FileView>,
    at: impl Fn(&str, &str) -> String,
) {
    for (path, file) in files {
        let Some(old) = file.unread.take() else {
            continue;
        };
        let args = ["cat-file".into(), "blob".into(), at(path, &old)];
        match repo.git(&args) {
            Ok(text) if text.contains('\0') => file.binary = true,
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

/// The repository a merge command acts on, following any `git -C`.
fn repo_root(cwd: &Path, argv: &[String]) -> PathBuf {
    let dir = argv
        .split_first()
        .and_then(|(program, args)| classify(ReviewMode::Heavy, program, args, cwd))
        .map_or_else(|| cwd.to_path_buf(), |(_, dir)| dir);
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

/// Where git runs for a command, resolved as git resolves the command's own globals.
struct Repo {
    dir: PathBuf,
    globals: Vec<String>,
    /// Set for a throwaway index.
    index: Option<PathBuf>,
}

impl Repo {
    fn git(&self, args: &[String]) -> Result<String, String> {
        let mut command = Command::new("git");
        command
            .current_dir(&self.dir)
            .args(&self.globals)
            .args(args);
        if let Some(index) = &self.index {
            command.env("GIT_INDEX_FILE", index);
        }
        run(&mut command)
    }

    fn line(&self, args: &[&str]) -> Result<String, String> {
        let out = self.git(&strings(args))?;
        Ok(out.trim_end_matches(['\r', '\n']).to_string())
    }
}

/// A directory of our own under the system temp directory, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("arvine-peek-{}-{nanos}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir(&dir).map_err(|e| format!("temp dir: {e}"))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Keeps the modification time, which git compares to spot files changed since.
fn copy_index(from: &Path, to: &Path) -> std::io::Result<()> {
    let modified = std::fs::metadata(from)?.modified()?;
    std::fs::copy(from, to)?;
    let copy = std::fs::File::options().write(true).open(to)?;
    copy.set_modified(modified)
}

/// The pathspecs of the command, from its arguments or the file it names.
fn pathspecs(repo: &Repo, plan: &CommitPlan) -> Result<Vec<String>, String> {
    let mut specs = plan.paths.clone();
    if let Some(file) = &plan.paths_file {
        let text = std::fs::read_to_string(repo.dir.join(file))
            .map_err(|e| format!("read {file}: {e}"))?;
        let by = if plan.paths_file_nul { '\0' } else { '\n' };
        let lines = text.split(by).map(|l| l.trim_end_matches('\r'));
        specs.extend(lines.filter(|l| !l.is_empty()).map(unquote));
    }
    Ok(specs)
}

/// Builds in `index` the tree the command would commit. The real index and worktree are
/// only read.
fn build_index(
    here: &Repo,
    top: &Repo,
    plan: &CommitPlan,
    real: &Path,
    index: &Path,
) -> Result<(), String> {
    let paths = pathspecs(here, plan)?;
    let head = here
        .git(&strings(&["rev-parse", "-q", "--verify", "HEAD"]))
        .is_ok();
    // `git commit <paths>` (and a bare `--amend -o`) starts from HEAD, not the index.
    let from_head = !plan.all && !plan.include && (!paths.is_empty() || (plan.only && plan.amend));
    if from_head {
        let tree = if head { "HEAD" } else { "--empty" };
        top.git(&strings(&["read-tree", tree]))?;
    } else if real.exists() {
        copy_index(real, index).map_err(|e| format!("copy the index: {e}"))?;
    }
    if plan.all {
        top.git(&strings(&["add", "-u", "--", ":/"]))?;
        return Ok(());
    }
    if paths.is_empty() {
        return Ok(());
    }
    let mut list = strings(&["ls-files", "-z", "--full-name"]);
    if from_head && head {
        list.push("--with-tree=HEAD".into());
    }
    list.push("--".into());
    list.extend(paths);
    let matched = here.git(&list)?;
    let matched: Vec<String> = matched.split_terminator('\0').map(str::to_owned).collect();
    // Batched to stay under the command line limit.
    for batch in matched.chunks(100) {
        let mut add = strings(&["update-index", "--add", "--remove", "--"]);
        add.extend_from_slice(batch);
        top.git(&add)?;
    }
    Ok(())
}

/// `git diff` with whole files; the user's config must not change what is parsed.
fn diff_args() -> Vec<String> {
    strings(&[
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
    ])
}

/// The files a held commit would change, against the commit it builds on.
fn load_commit(cwd: &Path, argv: &[String]) -> Result<BTreeMap<String, FileView>, String> {
    let at = argv
        .iter()
        .position(|a| a == "commit")
        .ok_or("not a git commit")?;
    // The options ahead of `commit`, exactly as the held snapshot passes them.
    let globals = argv.get(1..at).unwrap_or_default().to_vec();
    let asked = Repo {
        dir: cwd.to_path_buf(),
        globals,
        index: None,
    };
    let git_dir = asked.line(&["rev-parse", "--absolute-git-dir"])?;
    let root = PathBuf::from(asked.line(&["rev-parse", "--show-toplevel"])?);
    let prefix = asked.line(&["rev-parse", "--show-prefix"])?;
    // Absolute from here on, so relative globals cannot resolve a second time.
    let mut pinned = Vec::new();
    let mut words = asked.globals.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-C" | "--git-dir" | "--work-tree" => {
                words.next();
            }
            w if w.starts_with("--git-dir=") || w.starts_with("--work-tree=") => {}
            "-c" | "--config-env" | "--namespace" => {
                pinned.push(word.clone());
                pinned.extend(words.next().cloned());
            }
            _ => pinned.push(word.clone()),
        }
    }
    pinned.push(format!("--git-dir={git_dir}"));
    pinned.push(format!("--work-tree={}", root.display()));

    let scratch = Scratch::new()?;
    let index = scratch.0.join("index");
    let repo = |dir: PathBuf| Repo {
        dir,
        globals: pinned.clone(),
        index: Some(index.clone()),
    };
    // Paths are matched against the real index, as git does; only `top` writes.
    let here = Repo {
        index: None,
        ..repo(root.join(prefix))
    };
    let top = repo(root.clone());
    let plan = commit_plan(argv);
    // Asked without the throwaway index in the environment, which would name itself.
    let real = asked.line(&["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
    let real = PathBuf::from(real);
    build_index(&here, &top, &plan, &real, &index)?;

    // A root commit has no `HEAD^` and a new repository no `HEAD`: diff against nothing.
    let mut base = if plan.amend { "HEAD^" } else { "HEAD" }.to_string();
    if top.line(&["rev-parse", "-q", "--verify", &base]).is_err() {
        // Asked of git because the id differs between SHA-1 and SHA-256 repositories.
        base = top.line(&["hash-object", "-t", "tree", "--stdin"])?;
    }
    let mut args = diff_args();
    args.extend(["--cached".into(), base.clone(), "--".into()]);
    let mut files = file_views(&top.git(&args)?);
    fill_unchanged(&top, &mut files, |_, old| format!("{base}:{old}"));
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
    let mut args = diff_args();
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
        let repo = Repo {
            dir: root,
            globals: Vec::new(),
            index: None,
        };
        fill_unchanged(&repo, &mut files, |new, _| format!("{head}:{new}"));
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
    let mut loaded = match kind {
        ReviewKind::GitCommit => Loaded {
            files: load_commit(cwd, argv)?,
            partial: false,
        },
        ReviewKind::GhPrMerge => load_merge(cwd, argv, snapshot)?,
    };
    loaded.files.values_mut().for_each(remarks);
    add_moved_from(&mut loaded.files);
    Ok(loaded)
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
        (repo, git)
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
