//! Stages, unstages and discards a file, a hunk or single lines of the working tree.
//!
//! Every action names the diff it was chosen from; when that diff is no longer true, nothing
//! changes. Paths are relative to the top of the repository, as diffs print them.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::git::output_with_timeout;

/// What an action answers when the diff it was chosen from is no longer the same.
pub const CHANGED: &str = "changed since shown";

const TIMEOUT: Duration = Duration::from_secs(120);
const SYMLINK: &str = "120000";
const SUBMODULE: &str = "160000";

/// Diff options under which a user's config cannot change the shape the parser reads.
const DIFF_FLAGS: [&str; 14] = [
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--no-relative",
    "--full-index",
    "--submodule=short",
    "--ignore-submodules=none",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "-U3",
    "--inter-hunk-context=0",
    "--diff-algorithm=myers",
    "--indent-heuristic",
    "-l1000",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    /// The line without its newline, for showing.
    pub text: String,
    /// The exact bytes, with the newline if the file has one there.
    raw: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub lines: Vec<Line>,
}

/// Identifies exactly one diff text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    /// Empty for a binary file, a change of mode or name alone, and no change at all.
    pub hunks: Vec<Hunk>,
    pub binary: bool,
    /// The name before a staged rename.
    pub old_path: Option<String>,
    pub seen: Seen,
    /// "A", "D", "M", "R" or "T"; empty when there is no change.
    status: String,
    modes: [String; 2],
    untracked: bool,
}

/// What of one file an action moves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    File,
    Hunk(usize),
    /// Positions in the hunk's "lines"; only added and removed lines can be named.
    Lines {
        hunk: usize,
        lines: Vec<usize>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Stage,
    Unstage,
    Discard,
}

/// The changes of "path" that are not staged: index to working tree.
pub fn unstaged(cwd: &Path, path: &str) -> Result<FileDiff, String> {
    Repo::open(cwd, path)?.unstaged(path)
}

/// The staged changes of "path": HEAD to index.
pub fn staged(cwd: &Path, path: &str) -> Result<FileDiff, String> {
    Repo::open(cwd, path)?.staged(path)
}

/// Moves a part of the unstaged diff into the index.
pub fn stage(cwd: &Path, path: &str, part: &Part, seen: Seen) -> Result<(), String> {
    act(Action::Stage, cwd, path, part, seen)
}

/// Takes a part of the staged diff out of the index again.
pub fn unstage(cwd: &Path, path: &str, part: &Part, seen: Seen) -> Result<(), String> {
    act(Action::Unstage, cwd, path, part, seen)
}

/// Throws a part of the unstaged diff away. The only action that loses work: it changes that
/// part of the working tree and never the index.
pub fn discard(cwd: &Path, path: &str, part: &Part, seen: Seen) -> Result<(), String> {
    act(Action::Discard, cwd, path, part, seen)
}

fn act(action: Action, cwd: &Path, path: &str, part: &Part, seen: Seen) -> Result<(), String> {
    let repo = Repo::open(cwd, path)?;
    let diff = match action {
        Action::Unstage => repo.staged(path)?,
        _ => repo.unstaged(path)?,
    };
    if diff.seen != seen {
        return Err(CHANGED.into());
    }
    if diff.status.is_empty() {
        return Err("nothing to change".into());
    }
    if diff.modes.iter().any(|m| m == SUBMODULE) {
        return Err("submodules are not supported".into());
    }
    // An intent-to-add file is "added" in the unstaged diff; checking it out would empty it.
    if action == Action::Discard && diff.status == "A" && !diff.untracked {
        return Err("cannot discard an intent-to-add file".into());
    }
    // A link to a folder counts as that folder, as a junction does on Windows. "is_dir"
    // follows the link, and nothing else that is untracked and has a diff leads to a folder.
    if action == Action::Discard && diff.untracked && repo.top.join(path).is_dir() {
        return Err(format!("is a folder: {path}"));
    }
    if action == Action::Discard && !diff.untracked {
        repo.nothing_in_the_way(path)?;
    }
    match part {
        Part::File => repo.whole(action, path, &diff),
        Part::Hunk(hunk) => repo.apply(action, path, &diff, *hunk, None),
        Part::Lines { hunk, lines } => repo.apply(action, path, &diff, *hunk, Some(lines)),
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
        let name = format!("arvine-stage-{}-{nanos}-{n}", std::process::id());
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

pub(crate) fn command(dir: &Path) -> Command {
    let mut git = Command::new("git");
    git.arg("-C").arg(dir).arg("--literal-pathspecs");
    for config in [
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "core.quotepath=false",
        "diff.renames=true",
        "diff.suppressBlankEmpty=false",
        "apply.ignoreWhitespace=no",
    ] {
        git.args(["-c", config]);
    }
    git
}

fn output(git: &mut Command) -> Result<Output, String> {
    output_with_timeout(git, TIMEOUT).map_err(|e| format!("failed to run git: {e}"))
}

/// Git's own reason, as one line.
fn reason(out: &Output) -> String {
    let said = String::from_utf8_lossy(&out.stderr);
    let marked = |l: &&str| l.starts_with("fatal:") || l.starts_with("error:");
    let line = said.lines().find(marked).or(said.lines().next());
    line.map_or_else(|| format!("git exited with {}", out.status), String::from)
}

pub(crate) fn checked(git: &mut Command) -> Result<Vec<u8>, String> {
    let out = output(git)?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(reason(&out))
    }
}

/// Runs a command that writes the index, waiting a moment for another git to let go of it.
fn write_git(git: &mut Command) -> Result<(), String> {
    let mut tries = 0;
    loop {
        match checked(git) {
            Err(e) if tries < 4 && e.contains("index.lock") => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) if e.contains("appears as both a file and as a directory") => {
                return Err("a file and a folder cannot share a name: \
                            stage or unstage the other one first"
                    .into());
            }
            done => return done.map(drop),
        }
    }
}

/// One entry of "git diff --raw -z".
struct Entry {
    modes: [String; 2],
    status: String,
    old_path: String,
    path: String,
}

fn entries(raw: &[u8]) -> Vec<Entry> {
    let mut fields = raw
        .split(|&b| b == 0)
        .map(|f| String::from_utf8_lossy(f).into_owned());
    let mut entries = Vec::new();
    while let Some(meta) = fields.next() {
        let parts: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        let [old_mode, new_mode, _, _, status] = parts[..] else {
            continue;
        };
        let status: String = status.chars().take(1).collect();
        let Some(old_path) = fields.next() else {
            break;
        };
        let path = match status.as_str() {
            "R" | "C" => fields.next().unwrap_or_default(),
            _ => old_path.clone(),
        };
        entries.push(Entry {
            modes: [old_mode.to_string(), new_mode.to_string()],
            status,
            old_path,
            path,
        });
    }
    entries
}

struct Repo {
    top: PathBuf,
}

impl Repo {
    /// The repository "cwd" is in, after checking that "path" stays inside it.
    fn open(cwd: &Path, path: &str) -> Result<Self, String> {
        let mut git = command(cwd);
        git.args(["rev-parse", "--show-toplevel"]);
        let said = String::from_utf8(checked(&mut git)?).map_err(|e| e.to_string())?;
        let top = PathBuf::from(said.trim_end_matches(['\r', '\n']));
        let relative = Path::new(path);
        let dot_git = |name: &std::ffi::OsStr| {
            let name = name.to_string_lossy();
            name.trim_end_matches(['.', ' '])
                .eq_ignore_ascii_case(".git")
        };
        let plain = relative
            .components()
            .all(|c| matches!(c, Component::Normal(name) if !dot_git(name)));
        if path.is_empty() || !plain {
            return Err(format!("not a file of this repository: {path}"));
        }
        // A link among the parent folders would reach a file under another name, or outside.
        let linked = |p: &Path| {
            !p.as_os_str().is_empty()
                && top.join(p).symlink_metadata().is_ok_and(|m| m.is_symlink())
        };
        if relative.ancestors().skip(1).any(linked) {
            return Err(format!("goes through a link: {path}"));
        }
        Ok(Self { top })
    }

    fn git(&self, args: &[&str]) -> Command {
        let mut git = command(&self.top);
        git.args(args);
        git
    }

    fn unstaged(&self, path: &str) -> Result<FileDiff, String> {
        // "diff-files", because "diff" writes the index when a file's time has changed.
        let raw = &["diff-files", "--raw", "-z", "--ignore-submodules=none"];
        let mut listed = entries(&checked(self.git(raw).args(["--", path]))?);
        // A pathspec naming a folder takes in every file below it.
        let below = listed.iter().any(|e| e.path != path);
        listed.retain(|e| e.path == path);
        if listed.is_empty() {
            // A file or a link may stand where a folder was; a junction is a folder to git.
            let full = self.top.join(path);
            let file = full.symlink_metadata().is_ok_and(|m| !m.is_dir())
                && !(cfg!(windows) && full.is_dir());
            if below && !file {
                return Err(format!("is a folder: {path}"));
            }
            return self.untracked(path);
        }
        let mut git = self.git(&["diff-files", "-p"]);
        git.args(DIFF_FLAGS).args(["--", path]);
        let text = checked(&mut git)?;
        // A file whose time or line endings alone differ is listed with an empty patch.
        if text.is_empty() {
            listed.clear();
        }
        parse(path, &listed, &text)
    }

    /// An untracked file as a new one, read through a throwaway index so that line endings
    /// are converted as they would be by "git add".
    fn untracked(&self, path: &str) -> Result<FileDiff, String> {
        let mut others = self.git(&["ls-files", "--others", "--exclude-standard", "-z", "--"]);
        let others = checked(others.arg(path))?;
        if !others.split(|&b| b == 0).any(|f| f == path.as_bytes()) {
            return parse(path, &[], &[]);
        }
        let scratch = Scratch::new()?;
        let index = scratch.0.join("index");
        let run = |args: &[&str]| {
            let mut git = self.git(args);
            git.args(["--", path]).env("GIT_INDEX_FILE", &index);
            checked(&mut git)
        };
        run(&["add", "-N"])?;
        let listed = entries(&run(&["diff", "--raw", "-z", "--no-renames"])?);
        let text = run(&[&["diff"][..], &DIFF_FLAGS].concat())?;
        let mut diff = parse(path, &listed, &text)?;
        diff.untracked = true;
        Ok(diff)
    }

    fn staged(&self, path: &str) -> Result<FileDiff, String> {
        // The whole list: a rename shows only when both of its names are looked at.
        let raw = &["diff", "--cached", "--raw", "-z", "-M", "-l1000"];
        let mut listed = entries(&checked(self.git(raw).arg("--ignore-submodules=none"))?);
        // A pathspec naming a folder takes in every file below it.
        let folder = |name: &str| {
            let below = format!("{name}/");
            listed.iter().any(|e| e.path.starts_with(&below))
        };
        let Some(at) = listed.iter().position(|e| e.path == path) else {
            if folder(path) {
                return Err(format!("is a folder: {path}"));
            }
            return parse(path, &[], &[]);
        };
        let entry = listed.swap_remove(at);
        let mut git = self.git(&["diff"]);
        git.args(DIFF_FLAGS);
        let renamed = entry.status == "R";
        if renamed && entry.modes[0] != SUBMODULE {
            // Blob against blob: with pathspecs git may pair a name with another file below it.
            git.arg(format!("HEAD:{}", entry.old_path))
                .arg(format!(":0:{path}"));
        } else {
            // Below a file there is only the other side of a swap, which has another status.
            git.args(["--cached", if renamed { "-M" } else { "--no-renames" }])
                .arg(format!("--diff-filter={}", entry.status))
                .args(["--", &entry.old_path, path]);
        }
        let text = checked(&mut git)?;
        parse(path, &[entry], &text)
    }

    fn whole(&self, action: Action, path: &str, diff: &FileDiff) -> Result<(), String> {
        match action {
            Action::Stage => write_git(
                self.git(&["update-index", "--add", "--remove", "--"])
                    .arg(path),
            ),
            Action::Unstage => self.reset(path, diff.old_path.as_deref()),
            Action::Discard if diff.untracked => {
                std::fs::remove_file(self.top.join(path)).map_err(|e| format!("delete {path}: {e}"))
            }
            Action::Discard => {
                // shortcut: a change made between the "seen" check and this call is lost; git
                // has no call that restores a file only if it still has a given content.
                self.clear(path)?;
                write_git(self.git(&["checkout-index", "-f", "--"]).arg(path))
            }
        }
    }

    /// Removes the empty folders that stand where "path" is to be written.
    fn clear(&self, path: &str) -> Result<(), String> {
        for folder in self.nothing_in_the_way(path)? {
            std::fs::remove_dir(folder).map_err(|e| format!("remove a folder at {path}: {e}"))?;
        }
        Ok(())
    }

    /// Checking a file out would delete a folder in its place, or a file in place of one of
    /// its folders, together with whatever is in there. A folder that holds only folders is
    /// not in the way: those are returned, deepest first.
    fn nothing_in_the_way(&self, path: &str) -> Result<Vec<PathBuf>, String> {
        let full = self.top.join(path);
        let is_dir = |p: &Path| p.symlink_metadata().map(|m| m.is_dir()).ok();
        let mut folders = full.ancestors().skip(1).take_while(|p| *p != self.top);
        // Git on Windows takes a junction for a folder and may empty it.
        let mut empty = Vec::new();
        let blocked = match is_dir(&full) {
            Some(true) => !only_folders(&full, &mut empty),
            _ => cfg!(windows) && full.is_dir(),
        };
        if blocked || folders.any(|p| is_dir(p) == Some(false)) {
            return Err(format!("something else is in the way of {path}"));
        }
        Ok(empty)
    }

    /// Puts the index entries of "path", and of its old name, back to what HEAD has, in one
    /// write of the index.
    fn reset(&self, path: &str, old_path: Option<&str>) -> Result<(), String> {
        let head = output(&mut self.git(&["rev-parse", "--verify", "-q", "HEAD"]))?;
        let mut back = Vec::new();
        let mut gone = Vec::new();
        for name in old_path.into_iter().chain([path]) {
            let listed = if head.status.success() {
                checked(self.git(&["ls-tree", "-z", "HEAD", "--"]).arg(name))?
            } else {
                Vec::new()
            };
            let listed = String::from_utf8_lossy(&listed);
            let entry = listed.split('\0').find_map(|line| {
                let (meta, found) = line.split_once('\t')?;
                let mut meta = meta.split(' ');
                let (mode, kind, oid) = (meta.next()?, meta.next()?, meta.next()?);
                (found == name && kind != "tree").then(|| format!("{mode},{oid},{name}"))
            });
            match entry {
                Some(entry) => back.extend(["--cacheinfo".to_string(), entry]),
                // "./" so that no name is read as an option.
                None => gone.push(format!("./{name}")),
            }
        }
        // Removals first: after a swap a name to remove stands where one to restore goes.
        let mut update = self.git(&["update-index", "--add"]);
        if !gone.is_empty() {
            update.arg("--force-remove").args(gone);
        }
        write_git(update.args(back))
    }

    fn apply(
        &self,
        action: Action,
        path: &str,
        diff: &FileDiff,
        hunk: usize,
        lines: Option<&[usize]>,
    ) -> Result<(), String> {
        if diff.binary || diff.status == "T" || diff.modes.iter().any(|m| m == SYMLINK) {
            return Err("only the whole file can be moved".into());
        }
        if action == Action::Discard && diff.untracked {
            return Err("an untracked file can only be discarded whole".into());
        }
        let hunk = diff.hunks.get(hunk).ok_or("no such hunk")?;
        let changed = |i: &usize| {
            hunk.lines
                .get(*i)
                .is_some_and(|l| l.kind != LineKind::Context)
        };
        if lines.is_some_and(|l| l.is_empty() || !l.iter().all(changed)) {
            return Err("not a selection of changed lines".into());
        }
        let selected = |i: usize| lines.is_none_or(|l| l.contains(&i));
        let reverse = action != Action::Stage;
        let patch = patch(path, diff, hunk, &selected, reverse);

        let scratch = Scratch::new()?;
        let file = scratch.0.join("patch");
        std::fs::write(&file, patch).map_err(|e| format!("write the patch: {e}"))?;
        let mut git = self.git(&["apply", "--whitespace=nowarn"]);
        if action != Action::Discard {
            git.arg("--cached");
        }
        if reverse {
            git.arg("--reverse");
        }
        if action == Action::Discard {
            self.clear(path)?;
        }
        write_git(git.arg("--").arg(&file))
    }
}

/// Whether there are only folders in "dir", which are collected with it, deepest first.
/// Links are not followed and count as something else.
fn only_folders(dir: &Path, found: &mut Vec<PathBuf>) -> bool {
    let Ok(mut entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let folders = entries.all(|entry| {
        entry.is_ok_and(|e| {
            e.file_type().is_ok_and(|t| t.is_dir()) && only_folders(&e.path(), found)
        })
    });
    found.push(dir.to_path_buf());
    folders
}

fn parse(path: &str, listed: &[Entry], text: &[u8]) -> Result<FileDiff, String> {
    if listed.iter().any(|e| e.status == "U") {
        return Err(format!("has conflicts: {path}"));
    }
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    let entry = listed.first();
    let mut diff = FileDiff {
        hunks: Vec::new(),
        binary: false,
        old_path: entry
            .filter(|e| e.old_path != e.path)
            .map(|e| e.old_path.clone()),
        seen: Seen(0),
        status: entry.map(|e| e.status.clone()).unwrap_or_default(),
        modes: entry.map(|e| e.modes.clone()).unwrap_or_default(),
        untracked: false,
    };
    // The modes too: they are all that changes when only the executable bit does. And the old
    // name, which the text of a rename without a change does not hold.
    (&diff.modes, &diff.old_path).hash(&mut hasher);
    diff.seen = Seen(hasher.finish());
    let mut in_header = true;
    for line in text.split_inclusive(|&b| b == b'\n') {
        // A change of type has a second file header after the first hunk.
        in_header |= line.starts_with(b"diff --git ");
        if let Some(hunk) = hunk_header(line) {
            in_header = false;
            diff.hunks.push(hunk);
            continue;
        }
        let Some(hunk) = diff.hunks.last_mut().filter(|_| !in_header) else {
            diff.binary |= line.starts_with(b"Binary files ");
            continue;
        };
        let kind = match line.first() {
            Some(b' ') => LineKind::Context,
            Some(b'+') => LineKind::Added,
            Some(b'-') => LineKind::Removed,
            // "\ No newline at end of file"
            Some(b'\\') => {
                if let Some(last) = hunk.lines.last_mut() {
                    last.raw.pop();
                }
                continue;
            }
            _ => continue,
        };
        let raw = line[1..].to_vec();
        let text = String::from_utf8_lossy(&raw);
        let text = text.trim_end_matches(['\r', '\n']).to_string();
        hunk.lines.push(Line { kind, text, raw });
    }
    Ok(diff)
}

/// "@@ -1,3 +1,4 @@", where a count of one is left out.
fn hunk_header(line: &[u8]) -> Option<Hunk> {
    let rest = line.strip_prefix(b"@@ -")?;
    let rest = String::from_utf8_lossy(rest);
    let mut sides = rest.split(' ');
    let range = |side: &str| -> Option<(usize, usize)> {
        let (start, count) = side.split_once(',').unwrap_or((side, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    let (old_start, old_count) = range(sides.next()?)?;
    let (new_start, new_count) = range(sides.next()?.strip_prefix('+')?)?;
    Some(Hunk {
        old_start,
        old_count,
        new_start,
        new_count,
        lines: Vec::new(),
    })
}

/// A file name as a patch header takes it.
fn quoted(side: char, path: &str) -> String {
    let escaped = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
        .replace('\r', "\\r");
    format!("\"{side}/{escaped}\"")
}

/// A patch of the selected lines of one hunk. It is applied forwards to the old side, or with
/// "reverse" backwards to the new side, so an unselected line is kept where it already is.
fn patch(
    path: &str,
    diff: &FileDiff,
    hunk: &Hunk,
    selected: &dyn Fn(usize) -> bool,
    reverse: bool,
) -> Vec<u8> {
    // The side the patch is applied to keeps the lines that were not selected.
    let present = if reverse {
        LineKind::Added
    } else {
        LineKind::Removed
    };
    let lines: Vec<(LineKind, &[u8])> = hunk
        .lines
        .iter()
        .enumerate()
        .filter_map(|(i, line)| match line.kind {
            kind if kind == LineKind::Context || selected(i) => Some((kind, &line.raw[..])),
            kind if kind == present => Some((LineKind::Context, &line.raw[..])),
            _ => None,
        })
        .collect();

    // Only the last line of a side may lack a newline; one that gets a line after it needs one.
    let last = |other: LineKind| lines.iter().rposition(|l| l.0 != other);
    let (last_old, last_new) = (last(LineKind::Added), last(LineKind::Removed));
    let crlf = hunk.lines.iter().any(|l| l.raw.ends_with(b"\r\n"));
    let ending: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    let mut body = Vec::new();
    let mut counts = [0, 0];
    let mut put = |sign: u8, raw: &[u8], followed: bool| {
        counts[0] += usize::from(sign != b'+');
        counts[1] += usize::from(sign != b'-');
        body.push(sign);
        body.extend_from_slice(raw);
        if !raw.ends_with(b"\n") {
            if followed {
                body.extend_from_slice(ending);
            } else {
                body.extend_from_slice(b"\n\\ No newline at end of file\n");
            }
        }
    };
    for (i, &(kind, raw)) in lines.iter().enumerate() {
        let (more_old, more_new) = (Some(i) < last_old, Some(i) < last_new);
        match kind {
            LineKind::Removed => put(b'-', raw, more_old),
            LineKind::Added => put(b'+', raw, more_new),
            LineKind::Context if !raw.ends_with(b"\n") && more_old != more_new => {
                put(b'-', raw, more_old);
                put(b'+', raw, more_new);
            }
            LineKind::Context => put(b' ', raw, more_old),
        }
    }

    // The line the hunk begins at on the side it is applied to.
    let (start, count) = if reverse {
        (hunk.new_start, hunk.new_count)
    } else {
        (hunk.old_start, hunk.old_count)
    };
    let first = start + usize::from(count == 0);
    let at = |count: usize| first - usize::from(count == 0);

    let (old, new) = (quoted('a', path), quoted('b', path));
    let mut head = format!("diff --git {old} {new}\n");
    if diff.status == "A" && counts[0] == 0 {
        head += &format!(
            "new file mode {}\n--- /dev/null\n+++ {new}\n",
            diff.modes[1]
        );
    } else if diff.status == "D" && counts[1] == 0 {
        head += &format!(
            "deleted file mode {}\n--- {old}\n+++ /dev/null\n",
            diff.modes[0]
        );
    } else {
        head += &format!("--- {old}\n+++ {new}\n");
    }
    head += &format!(
        "@@ -{},{} +{},{} @@\n",
        at(counts[0]),
        counts[0],
        at(counts[1]),
        counts[1]
    );
    let mut patch = head.into_bytes();
    patch.extend(body);
    patch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunk_headers_with_and_without_counts_are_read() {
        for (line, want) in [
            ("@@ -1,3 +1,4 @@ fn x()\n", Some((1, 3, 1, 4))),
            ("@@ -0,0 +1 @@\n", Some((0, 0, 1, 1))),
            ("@@ -7 +7 @@\n", Some((7, 1, 7, 1))),
            (" @@ -1 +1 @@\n", None),
            ("@@ nonsense\n", None),
        ] {
            let got = hunk_header(line.as_bytes())
                .map(|h| (h.old_start, h.old_count, h.new_start, h.new_count));
            assert_eq!(got, want, "{line}");
        }
    }
}
