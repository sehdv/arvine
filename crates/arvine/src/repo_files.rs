//! A repository's files: list them, search them by name and read one as text, within limits.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path};
use std::process::Command;
use std::time::Duration;

use arvine_mux::git::output_with_timeout;

use crate::opener::text_file;
use crate::palette::fuzzy_score;

const GIT_LIMIT: Duration = Duration::from_secs(30);
const MAX_FILES: usize = 50_000;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_LINES: usize = 20_000;
const MAX_CHARS: usize = 2_000;

pub struct Listing {
    pub files: Vec<String>,
    pub cut: bool,
}

pub struct Text {
    pub lines: Vec<String>,
    pub cut: bool,
}

/// What git prints for `args` in `root`, or its first complaint.
fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut git = Command::new("git");
    git.arg("-C").arg(root).args(args);
    let out =
        output_with_timeout(&mut git, GIT_LIMIT).map_err(|e| format!("git did not run: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let first = stderr.lines().next().unwrap_or("git failed");
    Err(first.trim_start_matches("fatal: ").to_string())
}

/// The files of the repository at `root` that git does not ignore, by name. Blocks.
pub fn list(root: &Path) -> Result<Listing, String> {
    let found = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--deduplicate",
        ],
    )?;
    // A submodule is a folder; only the index says which names are one (mode 160000).
    let index = git(root, &["ls-files", "-z", "--stage"]).unwrap_or_default();
    let submodules: HashSet<&[u8]> = index
        .split(|b| *b == 0)
        .filter(|entry| entry.starts_with(b"160000 "))
        .filter_map(|entry| entry.splitn(2, |b| *b == b'\t').nth(1))
        .collect();
    // Git follows a junction as a folder, so one into ".git" would put git's own files in the list.
    let real_root = std::fs::canonicalize(root).map_err(|_| "the folder could not be read")?;
    let mut folders: HashMap<&str, bool> = HashMap::new();
    let mut open = |folder| {
        *folders.entry(folder).or_insert_with(|| {
            !std::fs::canonicalize(real_root.join(folder))
                .is_ok_and(|real| in_git_data(real.strip_prefix(&real_root).unwrap_or(&real)))
        })
    };
    let mut names = found
        .split(|b| *b == 0)
        // A repository inside this one that git does not track ends in "/".
        .filter(|name| !name.is_empty() && !name.ends_with(b"/") && !submodules.contains(name))
        .filter_map(|name| std::str::from_utf8(name).ok())
        .filter(|name| name.rsplit_once('/').is_none_or(|(folder, _)| open(folder)));
    let mut files: Vec<String> = names.by_ref().take(MAX_FILES).map(str::to_string).collect();
    let cut = names.next().is_some();
    files.sort_unstable();
    Ok(Listing { files, cut })
}

/// The group and score of `path`, lower groups first: the query unbroken in the file's name, then
/// in the path, then its letters scattered over the name, then over the path.
fn rank(path: &str, query: &str) -> Option<(u8, i32)> {
    // Letters found in the name are found in the path too, so this drops every other file at once.
    let whole = fuzzy_score(path, query)?;
    let name = path.rsplit('/').next().unwrap_or(path);
    let unbroken = |text: &str| text.to_ascii_lowercase().contains(query);
    Some(if unbroken(name) {
        (0, fuzzy_score(name, query)?)
    } else if unbroken(path) {
        (1, whole)
    } else {
        fuzzy_score(name, query).map_or((3, whole), |score| (2, score))
    })
}

/// The indices of at most `limit` of `files` that match `query`, best first.
pub fn search(files: &[String], query: &str, limit: usize) -> Vec<usize> {
    let query = query.trim().replace('\\', "/").to_ascii_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<_> = files
        .iter()
        .enumerate()
        .filter_map(|(index, path)| {
            let (group, score) = rank(path, &query)?;
            Some((group, Reverse(score), path.len(), path, index))
        })
        .collect();
    hits.sort_unstable();
    hits.into_iter().take(limit).map(|hit| hit.4).collect()
}

fn in_git_data(path: &Path) -> bool {
    path.components()
        .any(|part| matches!(part, Component::Normal(n) if n.eq_ignore_ascii_case(".git")))
}

/// Characters that control the display, or that reverse or hide the text around them.
fn hides(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// Whether the joiner (U+200D) at byte `i` of `line` builds an emoji: it stands between two
/// emoji, U+FE0F may stand before it. In a run of joiners none does: it could hide data.
/// The diff view decides the same in `marked_as_hidden`, gui/edits_diff/colour.rs.
fn joins_emoji(line: &str, i: usize) -> bool {
    // Emoji and skin tones, by block.
    // shortcut: a joiner between two plain symbols of these blocks stays unmarked; take
    // Unicode's emoji list if one ever hides there.
    let emoji = |c: Option<char>| {
        matches!(
            c,
            Some(
                '\u{2194}'..='\u{2195}'
                | '\u{2600}'..='\u{27bf}'
                | '\u{2b00}'..='\u{2bff}'
                | '\u{1f300}'..='\u{1faff}',
            )
        )
    };
    let mut before = line[..i].chars().rev();
    let last = match before.next() {
        Some('\u{fe0f}') => before.next(),
        c => c,
    };
    emoji(last) && emoji(line[i..].chars().nth(1))
}

/// `line` as it is shown; `cut` is set when it is too long.
fn shown(line: &str, cut: &mut bool) -> String {
    let mut chars = line.char_indices().flat_map(|(i, c)| match c {
        '\t' => std::iter::repeat_n(' ', 4),
        '\u{200d}' if joins_emoji(line, i) => std::iter::repeat_n(c, 1),
        c if hides(c) => std::iter::repeat_n(char::REPLACEMENT_CHARACTER, 1),
        c => std::iter::repeat_n(c, 1),
    });
    let mut text: String = chars.by_ref().take(MAX_CHARS).collect();
    *cut |= chars.next().is_some();
    // Only the length limit can leave a kept joiner last: what it joined is not shown.
    if text.ends_with('\u{200d}') {
        text.pop();
        text.push(char::REPLACEMENT_CHARACTER);
    }
    text
}

/// The text of the file at `path` in the repository at `root`, or why it is not shown. Blocks.
pub fn read(root: &Path, path: &str) -> Result<Text, String> {
    const GIT_DATA: &str = "it is part of git's own data";
    const UNREADABLE: &str = "it could not be read";
    let asked = root.join(path);
    // Only the part inside the repository counts: the root may itself lie under such a folder.
    if in_git_data(asked.strip_prefix(root).unwrap_or(Path::new(""))) {
        return Err(GIT_DATA.into());
    }
    let file = text_file(root, &asked)?;
    // Again on where links lead.
    let real_root = std::fs::canonicalize(root).map_err(|_| UNREADABLE)?;
    if in_git_data(file.strip_prefix(&real_root).map_err(|_| UNREADABLE)?) {
        return Err(GIT_DATA.into());
    }
    let mut bytes = Vec::new();
    File::open(&file)
        .and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| UNREADABLE)?;
    let mut cut = bytes.len() > MAX_BYTES;
    if cut {
        let mut end = MAX_BYTES;
        // Back to the start of the character that lies across the limit.
        while end > MAX_BYTES - 3 && bytes[end] & 0xC0 == 0x80 {
            end -= 1;
        }
        bytes.truncate(end);
        // Half of a CRLF.
        if bytes.ends_with(b"\r") {
            bytes.pop();
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut all = text.split_inclusive('\n');
    let lines = all
        .by_ref()
        .take(MAX_LINES)
        .map(|line| match line.strip_suffix('\n') {
            Some(line) => shown(line.strip_suffix('\r').unwrap_or(line), &mut cut),
            None => shown(line, &mut cut),
        })
        .collect();
    cut |= all.next().is_some();
    Ok(Text { lines, cut })
}

/// `text` without its last ":digits", and those digits.
fn last_number(text: &str) -> Option<(&str, &str)> {
    let (head, digits) = text.rsplit_once(':')?;
    let number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    number.then_some((head, digits))
}

/// Splits "path:line" or "path:line:column" into the path and the line. Anything else is all path.
pub fn split_line(text: &str) -> (&str, Option<u32>) {
    let split = || {
        let (head, last) = last_number(text)?;
        let last: u32 = last.parse().ok()?;
        let (path, line) = match last_number(head) {
            Some((path, line)) => (path, line.parse().ok()?),
            None => (head, last),
        };
        (!path.is_empty() && line > 0).then_some((path, line))
    };
    match split() {
        Some((path, line)) => (path, Some(line)),
        None => (text, None),
    }
}
