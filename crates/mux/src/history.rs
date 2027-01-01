//! The last commits of a folder, and what one of them changed.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::git::{diff_text, output_capped, parse_numstat, FileDiffStat, GIT_TIMED_OUT};

/// For all the git runs of one call together.
const TIMEOUT: Duration = Duration::from_secs(20);
/// The most one git run may print.
const CAP: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub short_id: String,
    pub author: String,
    /// When it was committed, in unix seconds.
    pub time: i64,
    pub subject: String,
    pub merge: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitChanges {
    pub message: String,
    pub files: Vec<FileDiffStat>,
    /// An error when the diff is too large to show; the files are listed all the same.
    pub diff: Result<String, String>,
}

/// Blocking. The newest `limit` commits from HEAD.
pub fn recent_commits(cwd: &Path, limit: usize) -> Result<Vec<Commit>, String> {
    Ok(commits(recent_with_parents(cwd, limit)?))
}

/// Blocking. [`recent_commits`] with the ids of the parents of each, the first parent first.
pub fn recent_with_parents(cwd: &Path, limit: usize) -> Result<Vec<(Commit, Vec<String>)>, String> {
    let deadline = Instant::now() + TIMEOUT;
    if !has_commit(cwd, deadline)? {
        return Ok(Vec::new());
    }
    log(cwd, deadline, &[], &[&count(limit), "HEAD"])
}

/// Blocking. The newest `limit` commits from HEAD that have `text` in the message
/// or in the author's name, or whose id starts with it (4 or more hex digits).
///
/// The text is plain text. Upper and lower case are the same, for non-ASCII
/// letters as git does it, which can depend on the system and its locale.
pub fn find_commits(cwd: &Path, text: &str, limit: usize) -> Result<Vec<Commit>, String> {
    let text = text.trim();
    // git would read a text of several lines as several patterns.
    if text.is_empty() || text.contains(['\n', '\r', '\0']) {
        return Ok(Vec::new());
    }
    let deadline = Instant::now() + TIMEOUT;
    if !has_commit(cwd, deadline)? || limit == 0 {
        return Ok(Vec::new());
    }
    let count = count(limit);
    // git ignores the case of non-ASCII letters only for fixed text. It reads
    // fixed text wrongly after `\E`, so that goes as a regular expression.
    // shortcut: with `\E` the case of such letters counts; drop the rule when
    // no git in use has that fault.
    let fixed = !text.is_ascii() && !text.contains("\\E");
    let (mode, pattern) = if fixed {
        ("--fixed-strings", text.to_string())
    } else {
        ("--basic-regexp", escape(text))
    };
    // In a UTF-8 locale a regular expression does not match over bytes that are
    // not UTF-8. In the C locale it reads bytes, and ASCII case is still ignored.
    let env: &[(&str, &str)] = if fixed { &[] } else { &[("LC_ALL", "C")] };
    let search = |args: &[&str]| {
        let all = [&[&count, "-i", "--no-notes"], args, &["HEAD"]].concat();
        log(cwd, deadline, env, &all).map(commits)
    };
    let mut runs = vec![search(&[mode, &format!("--grep={pattern}")])?];
    // A name has no angle bracket.
    if !text.contains(['<', '>']) {
        // Only a regular expression can stop before the email address.
        let end = if fixed { "" } else { "[^<]*<" };
        let mut found = search(&[mode, &format!("--author={pattern}{end}")])?;
        if fixed {
            // shortcut: an address that has the text takes a place of the
            // limit; ask git for more when such addresses show up.
            let wanted = fold(text);
            found.retain(|c| fold(&c.author).contains(&wanted));
        }
        runs.push(found);
    }
    // No id is longer than 64 digits, and git aborts on a longer start.
    if (4..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        runs.push(find_by_id(
            cwd,
            deadline,
            &text.to_ascii_lowercase(),
            limit,
        )?);
    }
    Ok(newest(runs, limit))
}

/// `text` as a basic regular expression that means only itself.
fn escape(text: &str) -> String {
    let mut pattern = String::new();
    for c in text.chars() {
        if matches!(c, '.' | '[' | '\\' | '*' | '^' | '$') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern
}

/// One form for all cases of each letter, also of the three Greek sigmas.
fn fold(text: &str) -> String {
    let lower = text.chars().flat_map(char::to_lowercase);
    let upper = lower.flat_map(char::to_uppercase);
    upper.flat_map(char::to_lowercase).collect()
}

/// The most commits of one id search that are checked for being part of HEAD.
const ID_CHECKS: usize = 64;

/// The commits of HEAD whose id starts with `start`, the newest first.
fn find_by_id(
    cwd: &Path,
    deadline: Instant,
    start: &str,
    limit: usize,
) -> Result<Vec<Commit>, String> {
    let disambiguate = format!("--disambiguate={start}");
    let objects = whole(git(cwd, deadline, &["rev-parse", &disambiguate])?)?;
    let objects: Vec<&str> = objects.lines().collect();
    let mut commits = Vec::new();
    // A command line holds only so many ids.
    for some in objects.chunks(300) {
        let found = log(cwd, deadline, &[], &[&["--no-walk"], some].concat())?;
        commits.extend(found.into_iter().map(|(commit, _)| commit));
    }
    // A tag leads to a commit with another id.
    commits.retain(|c| c.id.starts_with(start));
    commits.sort_by_key(|c| std::cmp::Reverse(c.time));
    let mut found = Vec::new();
    // shortcut: one git run for each commit, so only the newest ID_CHECKS are
    // checked; check them in one run when a start of 4 digits fits more.
    for commit in commits.into_iter().take(ID_CHECKS) {
        if found.len() == limit {
            break;
        }
        let args = ["merge-base", "--is-ancestor", &commit.id, "HEAD"];
        match git(cwd, deadline, &args) {
            Ok(_) => found.push(commit),
            Err(e) if e == GIT_TIMED_OUT => return Err(e),
            Err(_) => {}
        }
    }
    Ok(found)
}

/// One list of at most `limit` commits: the newer head of the runs goes first, so
/// that each run keeps git's order.
fn newest(runs: Vec<Vec<Commit>>, limit: usize) -> Vec<Commit> {
    let mut runs: Vec<_> = runs.into_iter().map(VecDeque::from).collect();
    let mut taken = HashSet::new();
    let mut out = Vec::new();
    while out.len() < limit {
        // Of equal times the first run wins.
        let heads = runs.iter_mut().rev().filter(|run| !run.is_empty());
        let Some(run) = heads.max_by_key(|run| run.front().map(|c| c.time)) else {
            break;
        };
        if let Some(commit) = run.pop_front() {
            if taken.insert(commit.id.clone()) {
                out.push(commit);
            }
        }
    }
    out
}

/// Whether HEAD has a commit: not so for a new branch, an error for a broken one
/// or outside a repository.
fn has_commit(cwd: &Path, deadline: Instant) -> Result<bool, String> {
    // Outside a repository the next command fails like one without a commit.
    git(cwd, deadline, &["rev-parse", "--git-dir"])?;
    let head = ["rev-parse", "-q", "--verify", "HEAD^{commit}"];
    match git(cwd, deadline, &head) {
        Err(e) if e == GIT_TIMED_OUT => Err(e),
        Err(_) if unborn(cwd, deadline)? => Ok(false),
        Err(_) => Err("HEAD does not lead to a commit".to_string()),
        Ok(_) => Ok(true),
    }
}

/// git reads the count as a 32-bit number.
fn count(limit: usize) -> String {
    format!("-n{}", limit.min(i32::MAX as usize))
}

fn commits(listed: Vec<(Commit, Vec<String>)>) -> Vec<Commit> {
    listed.into_iter().map(|(commit, _)| commit).collect()
}

/// The commits that `git log` lists for `args`, each with the ids of its parents,
/// with the names as written.
fn log(
    cwd: &Path,
    deadline: Instant,
    env: &[(&str, &str)],
    args: &[&str],
) -> Result<Vec<(Commit, Vec<String>)>, String> {
    let format = "--format=%H%x00%h%x00%an%x00%ct%x00%P%x00%s";
    let args = [&LOG[..], &["--no-mailmap", format], args, &["--"]].concat();
    Ok(parse_log(&whole(git_with(cwd, deadline, env, &args)?)?))
}

/// Records of six NUL-ended fields; one that was cut off is left out.
fn parse_log(out: &str) -> Vec<(Commit, Vec<String>)> {
    let mut fields: Vec<&str> = out.split('\0').collect();
    // What follows the last NUL is no field.
    fields.pop();
    fields
        .as_chunks::<6>()
        .0
        .iter()
        .map(|f| {
            let parents: Vec<String> = f[4].split_whitespace().map(str::to_string).collect();
            let commit = Commit {
                id: f[0].to_string(),
                short_id: f[1].to_string(),
                author: f[2].to_string(),
                // git prints nothing for a date it cannot read.
                time: f[3].parse().unwrap_or(0),
                subject: f[5].to_string(),
                merge: parents.len() > 1,
            };
            (commit, parents)
        })
        .collect()
}

/// Whether HEAD names a branch that has no commit yet, rather than a broken one.
fn unborn(cwd: &Path, deadline: Instant) -> Result<bool, String> {
    let Ok(branch) = git(cwd, deadline, &["symbolic-ref", "-q", "HEAD"]) else {
        return Ok(false);
    };
    let branch = String::from_utf8_lossy(&branch);
    let branch = branch.trim_end();
    // A broken branch can be packed, with no file of its own.
    if git(cwd, deadline, &["rev-parse", "-q", "--verify", branch]).is_ok() {
        return Ok(false);
    }
    let args = ["rev-parse", "--path-format=absolute", "--git-path"];
    let file = git(cwd, deadline, &[&args[..], &[branch]].concat())?;
    // A branch that has a file and leads to no commit is broken.
    Ok(!Path::new(String::from_utf8_lossy(&file).trim_end()).is_file())
}

/// Blocking. What commit `id` changed, compared with its first parent.
pub fn commit_changes(cwd: &Path, id: &str) -> Result<CommitChanges, String> {
    // Nothing else reaches git, so no text can be an option or a range.
    if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("not a full commit id".to_string());
    }
    let deadline = Instant::now() + TIMEOUT;
    let format = "--format=%H%x00%P%x00%B";
    let out = whole(git(
        cwd,
        deadline,
        &[&LOG[..], &["--no-walk", format, id, "--"]].concat(),
    )?)?;
    // A tag, or a ref named like an id, leads to a commit with another name.
    let mut fields = out.splitn(3, '\0');
    let (Some(found), Some(parents), Some(message)) = (fields.next(), fields.next(), fields.next())
    else {
        return Err("not a commit".to_string());
    };
    if !found.eq_ignore_ascii_case(id) {
        return Err("not a commit".to_string());
    }

    let range = match parents.split(' ').next().filter(|p| !p.is_empty()) {
        Some(parent) => [parent, found],
        None => ["--root", found],
    };
    let diff = |format: &[&str]| {
        let args = [&DIFF[..], format, &range, &["--"]].concat();
        git(cwd, deadline, &args)
    };
    let files = parse_numstat(&whole(diff(&["--numstat", "-z"])?)?);
    let patch = diff(&["-p", "--unified=3", "--src-prefix=a/", "--dst-prefix=b/"])?;
    Ok(CommitChanges {
        message: message.strip_suffix('\0').unwrap_or(message).to_string(),
        files,
        diff: diff_text(&patch),
    })
}

const LOG: [&str; 5] = [
    "log",
    "-z",
    "--no-show-signature",
    "--no-decorate",
    "--encoding=UTF-8",
];

/// Plumbing, with every option pinned that it still takes from the user's settings.
const DIFF: [&str; 13] = [
    "diff-tree",
    "-r",
    "--no-commit-id",
    "--find-renames",
    "-l1000",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--ignore-submodules=none",
    "--submodule=short",
    "--diff-algorithm=myers",
    "--inter-hunk-context=0",
    "-O/dev/null",
];

/// Git's output, at most one byte over [`CAP`]. It fails with git's short reason.
pub(crate) fn git(cwd: &Path, deadline: Instant, args: &[&str]) -> Result<Vec<u8>, String> {
    git_with(cwd, deadline, &[], args)
}

/// [`git`] with `env` added to what it inherits.
fn git_with(
    cwd: &Path,
    deadline: Instant,
    env: &[(&str, &str)],
    args: &[&str],
) -> Result<Vec<u8>, String> {
    let mut git = Command::new("git");
    git.arg("--no-optional-locks")
        .arg("-C")
        .arg(cwd)
        .args(["-c", "core.abbrev=auto", "-c", "core.quotepath=false"])
        .args(["-c", "core.attributesFile=/dev/null"])
        .args(["-c", "core.bigFileThreshold=512m"])
        .args(["-c", "diff.suppressBlankEmpty=false"])
        // The driver of files without an attribute could call every file binary.
        .args(["-c", "diff.default.binary=auto"])
        .args(args)
        .envs(env.iter().copied())
        // It would change the lines of context.
        .env_remove("GIT_DIFF_OPTS")
        // A partial clone would download the missing files into the repository.
        .env("GIT_NO_LAZY_FETCH", "1");
    let left = deadline.saturating_duration_since(Instant::now());
    let out = output_capped(&mut git, left, CAP as u64 + 1)
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let fatal = stderr.lines().find(|l| l.starts_with("fatal:"));
        let reason = fatal.or(stderr.lines().next());
        return Err(
            reason.map_or_else(|| format!("git exited with {}", out.status), str::to_string)
        );
    }
    Ok(out.stdout)
}

/// Output that was not cut off, as text.
pub(crate) fn whole(out: Vec<u8>) -> Result<String, String> {
    if out.len() > CAP {
        return Err("git printed too much to show (over 8 MiB)".to_string());
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(id: &str, author: &str, time: i64, subject: &str, merge: bool) -> Commit {
        Commit {
            id: id.to_string(),
            short_id: format!("s{id}"),
            author: author.to_string(),
            time,
            subject: subject.to_string(),
            merge,
        }
    }

    #[test]
    fn parse_log_reads_whole_records_in_order() {
        // As git prints them with -z: a NUL after every field and every record.
        let first = "a\0sa\0Ann\x007\0p q\0one\0";
        let second = "b\0sb\0Bob\x005\0p\0two\0";
        let one = (
            commit("a", "Ann", 7, "one", true),
            vec!["p".to_string(), "q".to_string()],
        );
        let two = (commit("b", "Bob", 5, "two", false), vec!["p".to_string()]);
        let both = format!("{first}{second}");
        assert_eq!(parse_log(&both), [one.clone(), two]);
        // A record cut off anywhere before its last NUL.
        for cut in [
            "c",
            "c\0sc",
            "c\0sc\0Cy\x003\0p",
            "c\0sc\0Cy\x003\0p\0",
            "c\0sc\0Cy\x003\0p\0thr",
        ] {
            let got = parse_log(&format!("{first}{cut}"));
            assert_eq!(got, std::slice::from_ref(&one), "{cut:?}");
            assert_eq!(parse_log(cut), [], "{cut:?}");
        }
        assert_eq!(parse_log(""), []);
    }

    #[test]
    fn parse_log_keeps_empty_fields_in_their_place() {
        // No author, unreadable time, no parent, no subject; then a full one.
        let out = "a\0sa\0\0\0\0\0b\0sb\0Bob\x00soon\0\0two\0";
        let empty = commit("a", "", 0, "", false);
        let next = commit("b", "Bob", 0, "two", false);
        assert_eq!(parse_log(out), [(empty, vec![]), (next, vec![])]);
    }

    #[test]
    fn parse_log_gives_no_empty_parent_id() {
        let cases: [(&str, &[&str]); 7] = [
            ("", &[]),
            (" ", &[]),
            ("   ", &[]),
            (" p", &["p"]),
            ("p ", &["p"]),
            ("p  q", &["p", "q"]),
            (" p q r ", &["p", "q", "r"]),
        ];
        for (field, parents) in cases {
            let got = parse_log(&format!("a\0sa\0Ann\x007\0{field}\0one\0"));
            let merge = parents.len() > 1;
            let wanted = commit("a", "Ann", 7, "one", merge);
            let parents = parents.iter().map(|p| p.to_string()).collect();
            assert_eq!(got, [(wanted, parents)], "{field:?}");
        }
    }
}
