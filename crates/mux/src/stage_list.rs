//! Lists the files of a repository that have changes: staged, unstaged and untracked.
//! Paths are relative to the top of the repository, as `crate::stage` takes them.

use std::collections::HashSet;
use std::path::Path;

use crate::stage::{checked, command};

/// How many files of one side are listed at most.
const LIMIT: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Added,
    Deleted,
    Modified,
    Renamed,
    TypeChanged,
    Untracked,
    Conflicted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    /// Set for a rename only.
    pub old_path: Option<String>,
    pub kind: Kind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changed {
    /// Sorted by path, as is "unstaged", which also holds untracked and conflicted files.
    pub staged: Vec<ChangedFile>,
    pub unstaged: Vec<ChangedFile>,
    /// The numbers before the lists were cut.
    pub staged_total: usize,
    pub unstaged_total: usize,
}

/// The changed files of the repository "cwd" is in. Writes nothing, not even the index.
pub fn changed_files(cwd: &Path) -> Result<Changed, String> {
    let mut git = command(cwd);
    // A user's config must not turn renames off or add copies.
    git.args(["-c", "status.renames=true", "-c", "status.renameLimit=1000"]);
    git.args(["--no-optional-locks", "status", "--porcelain=v2", "-z"]);
    git.args(["--untracked-files=all", "--ignore-submodules=none"]);
    let (mut changed, mut unsure) = parse(&checked(&mut git)?);
    if !unsure.is_empty() {
        // "status" takes a file of another size for modified without reading it, also when
        // only its line endings differ and the diff is empty. "diff-files" reads it and,
        // unlike "diff", never writes the index.
        let mut git = command(cwd);
        git.args(["--no-optional-locks", "diff-files", "--numstat", "-z"]);
        git.arg("--ignore-submodules=none");
        for line in checked(&mut git)?.split(|&b| b == 0) {
            // "added<tab>removed<tab>path", for files with a real change only.
            if let Some(path) = String::from_utf8_lossy(line).splitn(3, '\t').nth(2) {
                unsure.remove(path);
            }
        }
        changed.unstaged.retain(|f| !unsure.contains(&f.path));
    }
    changed.staged_total = cut(&mut changed.staged);
    changed.unstaged_total = cut(&mut changed.unstaged);
    Ok(changed)
}

/// Every entry of the status, and the paths whose unstaged change may be an empty one.
fn parse(status: &[u8]) -> (Changed, HashSet<String>) {
    // shortcut: a name that is not UTF-8 is changed here, so "crate::stage" cannot find the
    // file; keep the bytes once paths are no longer passed around as text.
    let mut records = status
        .split(|&b| b == 0)
        .map(|r| String::from_utf8_lossy(r).into_owned());
    let mut changed = Changed::default();
    let mut unsure = HashSet::new();
    while let Some(record) = records.next() {
        // The number of space separated fields; the path is the last and may hold spaces.
        let fields = match record.split(' ').next() {
            Some("1") => 9,
            Some("2") => 10,
            Some("u") => 11,
            Some("?") => 2,
            _ => continue,
        };
        let parts: Vec<&str> = record.splitn(fields, ' ').collect();
        let Some(&path) = parts.get(fields - 1) else {
            continue;
        };
        let entry = |kind| ChangedFile {
            path: path.to_string(),
            old_path: None,
            kind,
        };
        match fields {
            // A nested repository ends in a slash; it is not a file, so it is left out.
            2 if path.ends_with('/') => {}
            2 => changed.unstaged.push(entry(Kind::Untracked)),
            11 => changed.unstaged.push(entry(Kind::Conflicted)),
            _ => {
                // A record of a rename is followed by the old name.
                let old = if fields == 10 { records.next() } else { None };
                let mut letters = parts[1].chars();
                let (index, tree) = (letters.next(), letters.next());
                if let Some(kind) = index.and_then(kind) {
                    let mut file = entry(kind);
                    file.old_path = old.clone().filter(|_| kind == Kind::Renamed);
                    changed.staged.push(file);
                }
                // A file, not a submodule, that is modified and has the same mode.
                if tree == Some('M') && parts[2].starts_with('N') && parts[4] == parts[5] {
                    unsure.insert(path.to_string());
                }
                match tree.and_then(kind) {
                    // Only an intent-to-add file makes git pair names here, and the
                    // unstaged diff of "crate::stage" shows them apart.
                    Some(Kind::Renamed) => {
                        changed.unstaged.push(entry(Kind::Added));
                        changed.unstaged.extend(old.map(|path| ChangedFile {
                            path,
                            old_path: None,
                            kind: Kind::Deleted,
                        }));
                    }
                    Some(kind) => changed.unstaged.push(entry(kind)),
                    None => {}
                }
            }
        }
    }
    (changed, unsure)
}

fn kind(letter: char) -> Option<Kind> {
    match letter {
        'A' => Some(Kind::Added),
        'D' => Some(Kind::Deleted),
        'M' => Some(Kind::Modified),
        'R' => Some(Kind::Renamed),
        'T' => Some(Kind::TypeChanged),
        _ => None,
    }
}

/// Sorts and cuts one side, and returns how long it was.
fn cut(files: &mut Vec<ChangedFile>) -> usize {
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let total = files.len();
    files.truncate(LIMIT);
    total
}
