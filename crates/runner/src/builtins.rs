//! In-process versions of the common read-only commands, reading through [`RamCache`].

use std::borrow::Cow;
use std::fs;
use std::io::{self, BufRead, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use regex::{Regex, RegexBuilder};
use walkdir::{DirEntry, WalkDir};

use crate::cache::RamCache;

const MAX_OUTPUT: usize = 100_000;
const MAX_LINES: usize = 2000;
/// Larger files are not loaded whole: `rg` streams them, the other commands refuse them.
const MAX_FILE: u64 = 16 * 1024 * 1024;
/// `rg` searches longer lines in pieces of this many bytes.
const MAX_LINE: usize = 1 << 20;
/// Most unsearched paths named in the `rg` notice.
const MAX_NAMED: usize = 5;
/// Bound on the line-diff table, in cells.
const MAX_DIFF_CELLS: usize = 4_000_000;
const CONTEXT: usize = 3;
const SKIPPED_DIRS: [&str; 3] = [".git", "target", "node_modules"];

/// Runs `name` in process, with relative paths resolved against `cwd`.
/// `None` means `name` is not a built-in.
pub fn run_builtin(
    cache: &RamCache,
    cwd: &Path,
    name: &str,
    args: &[String],
) -> Option<Result<String, String>> {
    let ctx = Ctx { cache, cwd };
    let (command, known): (Command, &str) = match name {
        "rg" => (rg, "il"),
        "fd" => (fd, ""),
        "outline" => (outline, ""),
        "slice" => (slice, ""),
        "cat" => (cat, ""),
        "ls" => (ls, ""),
        "diff" => (diff, ""),
        _ => return None,
    };
    let mut out = Out::default();
    let result = parse(args, known)
        .and_then(|(flags, rest)| command(&ctx, &flags, &rest, &mut out))
        .map(|()| out.text)
        .map_err(|e| format!("{name}: {e}"));
    Some(result)
}

type Command = fn(&Ctx, &str, &[&str], &mut Out) -> Result<(), String>;

/// Splits single-letter flags from operands; anything not in `known` is an error.
fn parse<'a>(args: &'a [String], known: &str) -> Result<(String, Vec<&'a str>), String> {
    let (mut flags, mut rest, mut literal) = (String::new(), Vec::new(), false);
    for arg in args {
        match arg.strip_prefix('-') {
            Some("-") if !literal => literal = true,
            Some(letters) if !literal && !letters.is_empty() => {
                if !letters.chars().all(|c| known.contains(c)) {
                    return Err(format!("unsupported flag {arg}"));
                }
                flags.push_str(letters);
            }
            _ => rest.push(arg.as_str()),
        }
    }
    Ok((flags, rest))
}

/// Output bounded in lines and bytes.
#[derive(Default)]
struct Out {
    text: String,
    lines: usize,
    full: bool,
}

impl Out {
    /// Appends one line; false once nothing more fits.
    fn push(&mut self, line: &str) -> bool {
        if self.full {
            return false;
        }
        // Whole lines only: a cut line can lose the text that marks its secret.
        if self.lines == MAX_LINES || line.len() >= MAX_OUTPUT - self.text.len() {
            self.text.push_str("[output truncated]\n");
            self.full = true;
            return false;
        }
        self.text.push_str(line);
        self.text.push('\n');
        self.lines += 1;
        true
    }
}

struct Ctx<'a> {
    cache: &'a RamCache,
    cwd: &'a Path,
}

impl Ctx<'_> {
    fn read(&self, file: &str) -> Result<Arc<[u8]>, String> {
        self.read_path(&self.cwd.join(file))
            .map_err(|e| format!("{file}: {e}"))
    }

    /// Regular files only, so a device or pipe cannot hang the runner.
    fn size(path: &Path) -> Result<u64, String> {
        let meta = fs::metadata(path).map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("not a regular file".into());
        }
        Ok(meta.len())
    }

    fn read_path(&self, path: &Path) -> Result<Arc<[u8]>, String> {
        if Self::size(path)? > MAX_FILE {
            return Err("file too large".into());
        }
        self.cache.read(path).map_err(|e| e.to_string())
    }

    /// A reader over a file of any size, cached when small enough.
    fn open(&self, path: &Path) -> Result<Box<dyn BufRead>, String> {
        if Self::size(path)? > MAX_FILE {
            let file = fs::File::open(path).map_err(|e| e.to_string())?;
            return Ok(Box::new(BufReader::new(file)));
        }
        Ok(Box::new(Cursor::new(self.read_path(path)?)))
    }

    fn text(&self, file: &str) -> Result<String, String> {
        Ok(decode(&self.read(file)?).into_owned())
    }

    /// Entries under `root` (itself included) in name order, symlinks not followed,
    /// each with the path to print for it; `Err` is a path that could not be listed.
    fn walk(
        &self,
        root: &str,
    ) -> Result<impl Iterator<Item = Result<(DirEntry, String), String>>, String> {
        let base: PathBuf = self.cwd.join(root);
        fs::metadata(&base).map_err(|e| format!("{root}: {e}"))?;
        let prefix = match root.trim_end_matches(['/', '\\']) {
            "." => String::new(),
            // Nothing but separators: the filesystem root.
            "" if !root.is_empty() => "/".into(),
            trimmed => trimmed.replace('\\', "/"),
        };
        let entries = WalkDir::new(&base)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| {
                e.depth() == 0
                    || !e.file_type().is_dir()
                    || !SKIPPED_DIRS.iter().any(|d| e.file_name() == *d)
            });
        Ok(entries.map(move |entry| {
            let entry = entry.map_err(|e| {
                let path = e.path().unwrap_or(&base);
                path.display().to_string()
            })?;
            let relative = entry.path().strip_prefix(&base).unwrap_or(entry.path());
            let relative = relative.to_string_lossy().replace('\\', "/");
            let shown = match (prefix.is_empty(), relative.is_empty()) {
                (true, _) => relative,
                (false, true) => prefix.clone(),
                (false, false) if prefix.ends_with('/') => format!("{prefix}{relative}"),
                (false, false) => format!("{prefix}/{relative}"),
            };
            Ok((entry, shown))
        }))
    }
}

type Unit = fn([u8; 2]) -> u16;

/// The UTF-16 byte order named by a BOM.
fn bom(bytes: &[u8]) -> Option<Unit> {
    match bytes {
        [0xff, 0xfe, ..] => Some(u16::from_le_bytes),
        [0xfe, 0xff, ..] => Some(u16::from_be_bytes),
        _ => None,
    }
}

fn utf16(bytes: &[u8], unit: Unit) -> String {
    let units = bytes
        .chunks(2)
        .map(|c| unit([c[0], c.get(1).copied().unwrap_or(0)]));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Text as it must be redacted: UTF-16 with a BOM decoded, and NULs dropped so that
/// UTF-16 without one, or after other text, cannot hide a secret between them.
pub fn decode(bytes: &[u8]) -> Cow<'_, str> {
    let text = match bom(bytes) {
        Some(unit) => Cow::Owned(utf16(&bytes[2..], unit)),
        None => String::from_utf8_lossy(bytes),
    };
    if text.contains('\0') {
        text.replace('\0', "").into()
    } else {
        text
    }
}

/// Whether `path` names a file that holds nothing but credentials.
pub fn is_credentials_file(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    // Windows opens `auth.json.` as `auth.json`.
    let name = name.trim_end_matches(['.', ' ']);
    name.eq_ignore_ascii_case("auth.json") || name.eq_ignore_ascii_case(".credentials.json")
}

fn regex(pattern: &str, ignore_case: bool) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .case_insensitive(ignore_case)
        .build()
        .map_err(|e| e.to_string())
}

/// `rg [-i] [-l] PATTERN [PATH...]`
fn rg(ctx: &Ctx, flags: &str, rest: &[&str], out: &mut Out) -> Result<(), String> {
    let Some((pattern, roots)) = rest.split_first() else {
        return Err("usage: rg [-i] [-l] PATTERN [PATH...]".into());
    };
    let pattern = regex(pattern, flags.contains('i'))?;
    let roots = if roots.is_empty() { &["."] } else { roots };
    let mut skipped = Vec::new();
    'search: for root in roots {
        for item in ctx.walk(root)? {
            let (entry, shown) = match item {
                Ok(found) => found,
                Err(path) => {
                    skipped.push(format!("{path} (unreadable)"));
                    continue;
                }
            };
            if entry.file_type().is_dir() {
                continue;
            }
            // A symlink is only read when the caller named it.
            if entry.depth() > 0 && !entry.file_type().is_file() {
                continue;
            }
            let mut reader = match ctx.open(entry.path()) {
                Ok(reader) => reader,
                Err(e) if entry.depth() == 0 => return Err(format!("{root}: {e}")),
                Err(_) => {
                    skipped.push(format!("{shown} (unreadable)"));
                    continue;
                }
            };
            let list = flags.contains('l');
            match search(&mut reader, &pattern, &shown, list, out) {
                Ok(None) => {}
                Ok(Some(why)) => skipped.push(format!("{shown} ({why})")),
                Err(_) => skipped.push(format!("{shown} (unreadable)")),
            }
            if out.full {
                break 'search;
            }
        }
    }
    if !skipped.is_empty() {
        let named = skipped.len().min(MAX_NAMED);
        let more = match skipped.len() - named {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        // Past the output limits on purpose: the notice must not be cut.
        let names = skipped[..named].join(", ");
        out.text
            .push_str(&format!("[not fully searched: {names}{more}]\n"));
    }
    Ok(())
}

/// Pushes the matches in one file. `Some` says why part of it was not searched as written.
fn search(
    reader: &mut dyn BufRead,
    pattern: &Regex,
    shown: &str,
    list: bool,
    out: &mut Out,
) -> io::Result<Option<&'static str>> {
    let unit = bom(reader.fill_buf()?);
    if unit.is_some() {
        reader.consume(2);
    }
    let (mut raw, mut number, mut cut) = (Vec::new(), 1, None);
    let mut continued = false;
    loop {
        raw.clear();
        let line = match unit {
            None => {
                (&mut *reader)
                    .take(MAX_LINE as u64)
                    .read_until(b'\n', &mut raw)?;
                String::from_utf8_lossy(&raw)
            }
            Some(unit) => {
                while raw.len() < MAX_LINE && (&mut *reader).take(2).read_to_end(&mut raw)? == 2 {
                    if unit([raw[raw.len() - 2], raw[raw.len() - 1]]) == u16::from(b'\n') {
                        break;
                    }
                }
                utf16(&raw, unit).into()
            }
        };
        if raw.is_empty() {
            return Ok(cut);
        }
        if line.contains('\0') {
            return Ok(Some("binary"));
        }
        let ended = line.ends_with('\n');
        let text = match line.strip_suffix('\n') {
            Some(text) => text.strip_suffix('\r').unwrap_or(text),
            None => &line,
        };
        if pattern.is_match(text) {
            if list {
                out.push(shown);
                return Ok(cut);
            }
            // The rest of a cut line may start inside a secret.
            let text = if is_credentials_file(shown) {
                "[redacted]"
            } else if continued {
                "[truncated]"
            } else {
                text
            };
            if !out.push(&format!("{shown}:{number}:{text}")) {
                return Ok(cut);
            }
        }
        continued = !ended;
        if ended {
            number += 1;
        } else if raw.len() >= MAX_LINE {
            cut = Some("long line searched in pieces");
        }
    }
}

/// `fd [PATTERN] [PATH]`, matching the regex against each name.
fn fd(ctx: &Ctx, _: &str, rest: &[&str], out: &mut Out) -> Result<(), String> {
    let (pattern, root) = match *rest {
        [] => ("", "."),
        [pattern] => (pattern, "."),
        [pattern, root] => (pattern, root),
        _ => return Err("usage: fd [PATTERN] [PATH]".into()),
    };
    let pattern = regex(pattern, false)?;
    for (entry, shown) in ctx.walk(root)?.flatten() {
        if entry.depth() > 0
            && pattern.is_match(&entry.file_name().to_string_lossy())
            && !out.push(&shown)
        {
            break;
        }
    }
    Ok(())
}

/// `outline FILE`: unindented definition lines, with their numbers.
fn outline(ctx: &Ctx, _: &str, rest: &[&str], out: &mut Out) -> Result<(), String> {
    let [file] = rest else {
        return Err("usage: outline FILE".into());
    };
    let definition = regex(
        r#"^(pub(\([^)]*\))?\s+)?(export\s+)?(default\s+)?((async|unsafe|const|abstract|static|declare|extern(\s+"[^"]*")?)\s+)*(fn|func|function|def|class|struct|enum|trait|impl|interface|type|mod|const|static|let)\b|^(pub(\([^)]*\))?\s+)?macro_rules!"#,
        false,
    )?;
    for (number, line) in ctx.text(file)?.lines().enumerate() {
        if definition.is_match(line) && !out.push(&format!("{}:{line}", number + 1)) {
            break;
        }
    }
    Ok(())
}

/// `slice FILE START END`, 1-based and inclusive.
fn slice(ctx: &Ctx, _: &str, rest: &[&str], out: &mut Out) -> Result<(), String> {
    let usage = || "usage: slice FILE START END".to_string();
    let [file, start, end] = rest else {
        return Err(usage());
    };
    let start: usize = start.parse().map_err(|_| usage())?;
    let end: usize = end.parse().map_err(|_| usage())?;
    if start == 0 || end < start {
        return Err("START must be at least 1 and at most END".into());
    }
    let text = ctx.text(file)?;
    for line in text.lines().take(end).skip(start - 1) {
        if !out.push(line) {
            break;
        }
    }
    Ok(())
}

/// `cat FILE...`
fn cat(ctx: &Ctx, _: &str, rest: &[&str], out: &mut Out) -> Result<(), String> {
    if rest.is_empty() {
        return Err("usage: cat FILE...".into());
    }
    for file in rest {
        for line in ctx.text(file)?.lines() {
            if !out.push(line) {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// `ls [PATH]`: names in order, directories with a trailing slash.
fn ls(ctx: &Ctx, _: &str, rest: &[&str], out: &mut Out) -> Result<(), String> {
    let path = match *rest {
        [] => ".",
        [path] => path,
        _ => return Err("usage: ls [PATH]".into()),
    };
    let full = ctx.cwd.join(path);
    let error = |e: std::io::Error| format!("{path}: {e}");
    if !fs::metadata(&full).map_err(error)?.is_dir() {
        out.push(path);
        return Ok(());
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(&full).map_err(error)? {
        let entry = entry.map_err(error)?;
        let slash = if entry.file_type().map_err(error)?.is_dir() {
            "/"
        } else {
            ""
        };
        names.push(format!("{}{slash}", entry.file_name().to_string_lossy()));
    }
    names.sort();
    for name in names {
        if !out.push(&name) {
            break;
        }
    }
    Ok(())
}

/// `diff A B`: unified diff, empty only when the bytes are identical.
fn diff(ctx: &Ctx, _: &str, rest: &[&str], out: &mut Out) -> Result<(), String> {
    let [a, b] = rest else {
        return Err("usage: diff A B".into());
    };
    let (old, new) = (ctx.read(a)?, ctx.read(b)?);
    if old == new {
        return Ok(());
    }
    // Lossy decoding could make different bytes look equal.
    let text = |bytes| match std::str::from_utf8(bytes) {
        Err(_) if bom(bytes).is_none() => None,
        _ => Some(decode(bytes)),
    };
    let binary = format!("Binary files {a} and {b} differ");
    let (Some(old), Some(new)) = (text(&old), text(&new)) else {
        out.push(&binary);
        return Ok(());
    };
    let ops = line_ops(&lines(&old), &lines(&new))?;
    let changed: Vec<usize> = (0..ops.len()).filter(|&i| ops[i].0 != ' ').collect();
    // The bytes differ, so equal text must not read as identical files.
    if changed.is_empty() {
        out.push(&binary);
        return Ok(());
    }
    out.push(&format!("--- {a}"));
    out.push(&format!("+++ {b}"));
    for group in changed.chunk_by(|x, y| y - x <= 2 * CONTEXT + 1) {
        let from = group[0].saturating_sub(CONTEXT);
        let to = ops.len().min(group[group.len() - 1] + CONTEXT + 1);
        let range = |skip: char| {
            let before = ops[..from].iter().filter(|op| op.0 != skip).count();
            let count = ops[from..to].iter().filter(|op| op.0 != skip).count();
            format!("{},{count}", before + usize::from(count > 0))
        };
        out.push(&format!("@@ -{} +{} @@", range('+'), range('-')));
        for (tag, line) in &ops[from..to] {
            let body = line.strip_suffix('\n');
            out.push(&format!("{tag}{}", body.unwrap_or(line)));
            if body.is_none() && !out.push("\\ No newline at end of file") {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// Longest-common-subsequence edit script, tagged ` `, `-` or `+`.
fn line_ops<'a>(old: &[&'a str], new: &[&'a str]) -> Result<Vec<(char, &'a str)>, String> {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let a = &old[head..old.len() - tail];
    let b = &new[head..new.len() - tail];
    let width = b.len() + 1;
    let cells = (a.len() + 1).saturating_mul(width);
    if cells > MAX_DIFF_CELLS {
        return Err("files differ too much to diff".into());
    }
    // lcs[i * width + j] is the common length of a[i..] and b[j..].
    let mut lcs = vec![0u32; cells];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * width + j] = if a[i] == b[j] {
                lcs[(i + 1) * width + j + 1] + 1
            } else {
                lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
            };
        }
    }
    let mut ops: Vec<_> = old[..head].iter().map(|&line| (' ', line)).collect();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            ops.push((' ', a[i]));
            (i, j) = (i + 1, j + 1);
        } else if i < a.len()
            && (j == b.len() || lcs[(i + 1) * width + j] >= lcs[i * width + j + 1])
        {
            ops.push(('-', a[i]));
            i += 1;
        } else {
            ops.push(('+', b[j]));
            j += 1;
        }
    }
    ops.extend(old[old.len() - tail..].iter().map(|&line| (' ', line)));
    Ok(ops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::TempDir;

    fn tree(files: &[(&str, &str)]) -> TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        for (name, content) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(path, content).expect("write");
        }
        dir
    }

    fn run(dir: &TempDir, name: &str, args: &[&str]) -> Result<String, String> {
        let cache = RamCache::new(1 << 20, Duration::from_secs(60));
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        run_builtin(&cache, dir.path(), name, &args).expect("built-in")
    }

    fn ok(dir: &TempDir, name: &str, args: &[&str]) -> String {
        run(dir, name, args).expect("success")
    }

    fn project() -> TempDir {
        tree(&[
            ("a.txt", "one\nTwo\nthree\n"),
            ("src/b.rs", "two\n"),
            (".git/c", "two\n"),
            ("target/d", "two\n"),
            ("src/node_modules/e", "two\n"),
            ("bin", "two\0"),
        ])
    }

    #[test]
    fn unknown_name_is_not_a_builtin() {
        let cache = RamCache::new(0, Duration::ZERO);
        assert!(run_builtin(&cache, Path::new("."), "git", &[]).is_none());
    }

    #[test]
    fn unknown_flags_are_rejected() {
        let dir = project();
        for name in ["rg", "fd", "outline", "slice", "cat", "ls", "diff"] {
            let error = run(&dir, name, &["--hidden", "a.txt"]).expect_err(name);
            assert_eq!(error, format!("{name}: unsupported flag --hidden"));
        }
        assert!(run(&dir, "rg", &["-iv", "x"]).is_err());
    }

    #[test]
    fn rg_searches_the_tree_and_skips_ignored_dirs_and_binaries() {
        let dir = project();
        let note = "[not fully searched: bin (binary)]\n";
        assert_eq!(ok(&dir, "rg", &["two"]), format!("src/b.rs:1:two\n{note}"));
        assert_eq!(
            ok(&dir, "rg", &["-i", "two", "."]),
            format!("a.txt:2:Two\nsrc/b.rs:1:two\n{note}")
        );
        assert_eq!(
            ok(&dir, "rg", &["-il", "t", "a.txt", "src/"]),
            "a.txt\nsrc/b.rs\n"
        );
        assert_eq!(ok(&dir, "rg", &["absent"]), note);
        assert_eq!(ok(&dir, "rg", &["absent", "src"]), "");
    }

    #[test]
    fn rg_streams_large_files_and_reports_split_lines() {
        let mut big = "x".repeat(MAX_FILE as usize);
        big.push_str("\nneedle\r\n");
        let dir = tree(&[("big", &big)]);
        assert_eq!(
            ok(&dir, "rg", &["needle"]),
            "big:2:needle\n[not fully searched: big (long line searched in pieces)]\n"
        );
    }

    #[test]
    fn rg_decodes_utf16_with_a_bom() {
        let dir = tree(&[]);
        for order in [u16::to_le_bytes, u16::to_be_bytes] {
            let bytes: Vec<u8> = "\u{feff}one\r\nné 😀\r\n"
                .encode_utf16()
                .flat_map(order)
                .collect();
            fs::write(dir.path().join("f"), bytes).expect("write");
            assert_eq!(ok(&dir, "rg", &["é 😀$"]), "f:2:né 😀\n");
        }
    }

    #[test]
    fn rg_names_only_a_few_unsearched_files() {
        let names = ["a", "b", "c", "d", "e", "f", "g"];
        let dir = tree(&names.map(|name| (name, "\0")));
        let shown = ok(&dir, "rg", &["x"]);
        assert!(shown.ends_with("e (binary) and 2 more]\n"), "{shown}");
    }

    #[test]
    fn rg_takes_a_dash_pattern_after_double_dash() {
        let dir = tree(&[("f", "a -x\n")]);
        assert_eq!(ok(&dir, "rg", &["--", "-x"]), "f:1:a -x\n");
    }

    #[test]
    fn rg_reports_bad_pattern_and_missing_path() {
        let dir = project();
        assert!(run(&dir, "rg", &["("]).is_err());
        assert!(run(&dir, "rg", &["x", "nope"]).is_err());
        assert!(run(&dir, "rg", &[]).is_err());
    }

    #[test]
    fn rg_stops_at_the_match_limit() {
        let dir = tree(&[("f", &"x\n".repeat(MAX_LINES + 5))]);
        let found = ok(&dir, "rg", &["x"]);
        assert_eq!(found.lines().count(), MAX_LINES + 1);
        assert!(found.ends_with("[output truncated]\n"));
    }

    #[test]
    fn one_huge_line_is_dropped_whole() {
        let dir = tree(&[("f", &"é".repeat(MAX_OUTPUT))]);
        assert_eq!(ok(&dir, "cat", &["f"]), "[output truncated]\n");
    }

    #[test]
    fn fd_matches_names() {
        let dir = project();
        assert_eq!(ok(&dir, "fd", &[r"\.rs$"]), "src/b.rs\n");
        assert_eq!(ok(&dir, "fd", &["b", "src"]), "src/b.rs\n");
        assert_eq!(ok(&dir, "fd", &[]), "a.txt\nbin\nsrc\nsrc/b.rs\n");
        assert!(run(&dir, "fd", &["x", "nope"]).is_err());
    }

    #[test]
    fn outline_lists_unindented_definitions() {
        let source =
            "use x;\npub(crate) async fn a() {}\nstruct B;\nimpl B {\n    fn inner() {}\n}\n\
                      export default class C {}\ndef d():\nconst fn e() {}\nclassic();\n";
        let dir = tree(&[("s", source)]);
        assert_eq!(
            ok(&dir, "outline", &["s"]),
            "2:pub(crate) async fn a() {}\n3:struct B;\n4:impl B {\n\
             7:export default class C {}\n8:def d():\n9:const fn e() {}\n"
        );
    }

    #[test]
    fn slice_returns_the_inclusive_range() {
        let dir = project();
        assert_eq!(ok(&dir, "slice", &["a.txt", "2", "3"]), "Two\nthree\n");
        assert_eq!(ok(&dir, "slice", &["a.txt", "3", "99"]), "three\n");
        assert_eq!(ok(&dir, "slice", &["a.txt", "9", "9"]), "");
        for range in [["0", "1"], ["2", "1"], ["x", "1"]] {
            assert!(run(&dir, "slice", &["a.txt", range[0], range[1]]).is_err());
        }
    }

    #[test]
    fn cat_joins_files_and_rejects_missing_or_directory() {
        let dir = project();
        assert_eq!(
            ok(&dir, "cat", &["src/b.rs", "a.txt"]),
            "two\none\nTwo\nthree\n"
        );
        assert!(run(&dir, "cat", &["nope"]).is_err());
        assert!(run(&dir, "cat", &["src"]).is_err());
    }

    #[test]
    fn ls_lists_sorted_names() {
        let dir = project();
        assert_eq!(ok(&dir, "ls", &[]), ".git/\na.txt\nbin\nsrc/\ntarget/\n");
        assert_eq!(ok(&dir, "ls", &["a.txt"]), "a.txt\n");
        assert!(run(&dir, "ls", &["nope"]).is_err());
    }

    #[test]
    fn diff_is_unified_with_separate_hunks() {
        let old: String = (1..=20).map(|n| format!("{n}\n")).collect();
        let new = old.replace("2\n3\n", "2\nthree\n").replace("18\n", "");
        let dir = tree(&[("a", &old), ("b", &new)]);
        assert_eq!(
            ok(&dir, "diff", &["a", "b"]),
            "--- a\n+++ b\n@@ -1,6 +1,6 @@\n 1\n 2\n-3\n+three\n 4\n 5\n 6\n\
             @@ -15,6 +15,5 @@\n 15\n 16\n 17\n-18\n 19\n 20\n"
        );
        assert_eq!(ok(&dir, "diff", &["a", "a"]), "");
    }

    #[test]
    fn diff_handles_empty_sides_and_missing_newline() {
        let dir = tree(&[("empty", ""), ("one", "x")]);
        assert_eq!(
            ok(&dir, "diff", &["empty", "one"]),
            "--- empty\n+++ one\n@@ -0,0 +1,1 @@\n+x\n\\ No newline at end of file\n"
        );
    }

    #[test]
    fn diff_refuses_files_too_different_to_compare() {
        let dir = tree(&[("a", &"a\n".repeat(2100)), ("b", &"b\n".repeat(2100))]);
        assert!(run(&dir, "diff", &["a", "b"]).is_err());
    }
}
