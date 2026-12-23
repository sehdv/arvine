//! Both complete versions of every file a pull request changes, read from git objects.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use crate::barn::flatten_line;
use crate::file_tree::FileStatus;
use crate::git::{output_capped, PullRequestInfo};

const TIMEOUT: Duration = Duration::from_secs(60);
/// One byte more than `text_diff` accepts, so a longer file is reported as too large.
const MAX_READ: u64 = 10 * 1024 * 1024 + 1;
const MISSING: &str = "000000";
const SUBMODULE: &str = "160000";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrFile {
    pub path: String,
    pub status: FileStatus,
    pub added: usize,
    pub removed: usize,
    old: Side,
    new: Side,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Side {
    mode: String,
    id: String,
}

/// Blocking.
pub fn pr_files(cwd: &Path, pr: &PullRequestInfo) -> Result<Vec<PrFile>, String> {
    let number = pr.number.to_string();
    let mut gh = Command::new("gh");
    gh.current_dir(cwd)
        .args(["pr", "view", &number, "--json", "baseRefOid"])
        .args(["--jq", ".baseRefOid"]);
    let base = checked(run(&mut gh, u64::MAX)?)?;
    files_since(cwd, pr, String::from_utf8_lossy(&base).trim())
}

/// Blocking. Both sides' bytes; None where the file does not exist.
#[allow(clippy::type_complexity)]
pub fn read_pr_file(
    cwd: &Path,
    file: &PrFile,
) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), String> {
    let read = |side: &Side| match side.mode.as_str() {
        MISSING => Ok(None),
        SUBMODULE => Ok(Some(
            format!("Subproject commit {}\n", side.id).into_bytes(),
        )),
        _ => {
            let mut show = git(cwd);
            show.args(["cat-file", "blob", &side.id]);
            checked(run(&mut show, MAX_READ)?).map(Some)
        }
    };
    Ok((read(&file.old)?, read(&file.new)?))
}

fn files_since(cwd: &Path, pr: &PullRequestInfo, base: &str) -> Result<Vec<PrFile>, String> {
    let head = pr.head_oid.as_str();
    for (end, id) in [("base", base), ("head", head)] {
        if !matches!(id.len(), 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("the {end} commit of the pull request is not known"));
        }
    }
    if !has_commit(cwd, base)? || !has_commit(cwd, head)? {
        let remotes = checked(run(git(cwd).args(["remote", "-v"]), u64::MAX)?)?;
        let source = fetch_source(&String::from_utf8_lossy(&remotes), &pr.url)?;
        fetch(cwd, &source, base, head)?;
    }

    let found = run(git(cwd).args(["merge-base", base, head]), u64::MAX)?;
    if found.status.code() == Some(1) {
        return Err("the local history is too short to find where the pull request started".into());
    }
    let start = checked(found)?;
    let start = String::from_utf8_lossy(&start);

    // Plumbing still reads some diff settings, the rename limit among them: `-l` pins git's
    // default, and the other flags cover drivers, submodules and color.
    let mut diff = git(cwd);
    diff.args(["-c", "core.attributesFile=/dev/null", "diff-tree", "-r"])
        .args([
            "-z",
            "--raw",
            "--numstat",
            "--no-abbrev",
            "--find-renames",
            "-l1000",
        ])
        .args(["--no-ext-diff", "--no-textconv", "--no-color"])
        .args(["--ignore-submodules=none", start.trim(), head, "--"]);
    parse(&checked(run(&mut diff, u64::MAX)?)?).ok_or_else(|| "unexpected output from git".into())
}

/// Reads the raw records, then the line counts that follow them.
fn parse(raw: &[u8]) -> Option<Vec<PrFile>> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let mut files: Vec<PrFile> = Vec::new();
    // By exact bytes: two names can look the same once shown lossily.
    let mut by_path = HashMap::new();
    let mut fields = raw.split(|b| *b == 0).filter(|field| !field.is_empty());
    while let Some(field) = fields.next() {
        if let Some(meta) = field.strip_prefix(b":") {
            let meta = text(meta);
            let mut meta = meta.split(' ').map(String::from);
            let (old_mode, new_mode) = (meta.next()?, meta.next()?);
            let (old_id, new_id, letter) = (meta.next()?, meta.next()?, meta.next()?);
            let mut path = fields.next()?;
            let status = match letter.as_bytes().first()? {
                b'A' => FileStatus::Added,
                b'D' => FileStatus::Deleted,
                b'R' => {
                    let from = text(path);
                    path = fields.next()?;
                    FileStatus::Renamed { from }
                }
                _ => FileStatus::Modified,
            };
            by_path.insert(path, files.len());
            files.push(PrFile {
                path: text(path),
                status,
                added: 0,
                removed: 0,
                old: Side {
                    mode: old_mode,
                    id: old_id,
                },
                new: Side {
                    mode: new_mode,
                    id: new_id,
                },
            });
        } else {
            let mut parts = field.splitn(3, |b| *b == b'\t');
            // Binary files have "-" for both counts.
            let mut count = || Some(text(parts.next()?).parse().unwrap_or(0));
            let (added, removed) = (count()?, count()?);
            let mut path = parts.next()?;
            // A rename has an empty path here, followed by the old and new names.
            if path.is_empty() {
                path = fields.nth(1)?;
            }
            let file = files.get_mut(*by_path.get(path)?)?;
            (file.added, file.removed) = (added, removed);
        }
    }
    Some(files)
}

fn has_commit(cwd: &Path, id: &str) -> Result<bool, String> {
    let commit = format!("{id}^{{commit}}");
    let out = run(git(cwd).args(["cat-file", "-e", &commit]), u64::MAX)?;
    Ok(out.status.success())
}

/// The remote that is the pull request's repository, else that repository's https URL.
fn fetch_source(remotes: &str, pr_url: &str) -> Result<String, String> {
    let wanted = pr_url
        .rsplit_once("/pull/")
        .filter(|_| pr_url.starts_with("https://"))
        .and_then(|(url, _)| repository(url))
        .ok_or("the address of the pull request is not usable")?;
    let named = remotes.lines().find_map(|line| {
        let (name, rest) = line.split_once('\t')?;
        let (url, _) = rest.split_once(" (fetch)")?;
        repository(url)?
            .eq_ignore_ascii_case(&wanted)
            .then(|| name.to_string())
    });
    Ok(named.unwrap_or_else(|| format!("https://{wanted}.git")))
}

/// `host/owner/name` of an https, ssh or scp-like URL.
fn repository(url: &str) -> Option<String> {
    let (authority, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = rest.split_once('/')?;
            let port = match scheme.to_ascii_lowercase().as_str() {
                "https" => ":443",
                // The ssh port says nothing about which web host it is.
                "ssh" => authority.rfind(':').map_or("", |at| &authority[at..]),
                _ => return None,
            };
            (authority.strip_suffix(port).unwrap_or(authority), path)
        }
        None => url.split_once(':')?,
    };
    let host = authority.rsplit('@').next()?;
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    let usable = |part: &str| !part.is_empty() && !part.contains(['/', '\\']);
    (usable(host) && usable(owner) && usable(name)).then(|| format!("{host}/{owner}/{name}"))
}

/// Adds both commits to the object store and changes nothing else.
fn fetch(cwd: &Path, source: &str, base: &str, head: &str) -> Result<(), String> {
    let mut fetch = git(cwd);
    let env = |name| std::env::var_os(name).is_some();
    if !env("GIT_SSH_COMMAND")
        && !env("GIT_SSH")
        && !run(git(cwd).args(["config", "core.sshCommand"]), u64::MAX)?
            .status
            .success()
    {
        fetch.env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes");
    }
    fetch
        .args(["-c", "fetch.writeCommitGraph=false", "fetch", "--quiet"])
        .args(["--no-write-fetch-head", "--no-tags", "--no-prune"])
        .args(["--recurse-submodules=no", "--refmap=", "--"])
        .args([source, base, head]);
    checked(run(&mut fetch, u64::MAX)?).map(drop)
}

/// Git in `cwd` that never prompts and never starts maintenance, also when it fetches lazily.
fn git(cwd: &Path) -> Command {
    let mut git = Command::new("git");
    git.arg("-C")
        .arg(cwd)
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .args(["-c", "core.askPass=", "-c", "credential.interactive=false"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "");
    git
}

fn run(command: &mut Command, cap: u64) -> Result<Output, String> {
    output_capped(command, TIMEOUT, cap)
        .map_err(|e| format!("failed to run {}: {e}", command.get_program().display()))
}

/// Untrimmed output, or what the program said in one line.
fn checked(out: Output) -> Result<Vec<u8>, String> {
    if out.status.success() {
        return Ok(out.stdout);
    }
    let said = one_line(&String::from_utf8_lossy(&out.stderr));
    Err(if said.is_empty() {
        format!("the command ended with {}", out.status)
    } else {
        said
    })
}

/// Joins the lines and drops `user:password@` from URLs.
fn one_line(text: &str) -> String {
    let mut urls = text.split("://");
    let mut line = urls.next().unwrap_or_default().to_string();
    for url in urls {
        let end = url.find(|c: char| c == '/' || c.is_whitespace());
        let authority = &url[..end.unwrap_or(url.len())];
        let host = authority.rfind('@').map_or(0, |at| at + 1);
        line.push_str("://");
        line.push_str(&url[host..]);
    }
    let words = flatten_line(&line);
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::CheckState;
    use crate::text_diff::{diff, FileDiff};
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::path::PathBuf;
    use std::process::Stdio;
    use tempfile::TempDir;

    const FILE: &str = "100644";
    const LINK: &str = "120000";
    const LINES: &[u8] = b"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";

    type Entry<'a> = (&'a str, &'a [u8], &'a [u8]);

    fn say(cwd: &Path, args: &[&str]) -> String {
        let out = checked(run(git(cwd).args(args), u64::MAX).unwrap()).unwrap();
        String::from_utf8(out).unwrap().trim().to_string()
    }

    fn repo() -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        say(dir.path(), &["init", "-q", "-b", "main"]);
        dir
    }

    /// Commits exactly `files` without a work tree, so any name and mode works on any system.
    fn commit(cwd: &Path, branch: &str, parent: Option<&str>, files: &[Entry]) -> String {
        let mut stream =
            format!("commit refs/heads/{branch}\ncommitter t <t@t> 1 +0000\ndata 0\n").into_bytes();
        if let Some(parent) = parent {
            stream.extend(format!("from {parent}\n").bytes());
        }
        stream.extend(b"deleteall\n");
        for (mode, path, data) in files {
            let submodule = *mode == SUBMODULE;
            let id = if submodule { *data } else { b"inline" };
            stream.extend([b"M ", mode.as_bytes(), b" ", id, b" \""].concat());
            for byte in *path {
                if matches!(byte, b'"' | b'\\') {
                    stream.push(b'\\');
                }
                stream.push(*byte);
            }
            stream.extend(b"\"\n");
            if !submodule {
                stream.extend(format!("data {}\n", data.len()).bytes());
                stream.extend(*data);
                stream.push(b'\n');
            }
        }
        let mut import = git(cwd);
        import.args(["-c", "core.protectNTFS=false"]);
        import.args(["fast-import", "--quiet", "--force"]);
        let mut child = import.stdin(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(&stream).unwrap();
        assert!(child.wait().unwrap().success());
        say(cwd, &["rev-parse", &format!("refs/heads/{branch}")])
    }

    fn pr(head: &str) -> PullRequestInfo {
        PullRequestInfo {
            number: 1,
            title: String::new(),
            state: "OPEN".into(),
            url: "https://example.invalid/Owner/Name/pull/1".into(),
            head_ref: "topic".into(),
            head_oid: head.into(),
            is_draft: false,
            changed_files: None,
            review_decision: None,
            checks_state: CheckState::None,
        }
    }

    /// The files between two trees, in a repository of their own.
    fn changed(old: &[Entry], new: &[Entry]) -> (TempDir, Vec<PrFile>) {
        let dir = repo();
        let base = commit(dir.path(), "main", None, old);
        let head = commit(dir.path(), "topic", Some(&base), new);
        let files = files_since(dir.path(), &pr(&head), &base).unwrap();
        (dir, files)
    }

    /// One changed file: its status, counts and both sides.
    fn check(
        old: &[Entry],
        new: &[Entry],
        status: FileStatus,
        counts: (usize, usize),
        sides: (Option<&[u8]>, Option<&[u8]>),
    ) {
        let (dir, files) = changed(old, new);
        let [file] = files.as_slice() else {
            panic!("one file expected: {files:?}");
        };
        assert_eq!(file.status, status);
        assert_eq!((file.added, file.removed), counts, "{file:?}");
        let (old, new) = read_pr_file(dir.path(), file).unwrap();
        assert_eq!((old.as_deref(), new.as_deref()), sides);
    }

    #[test]
    fn each_kind_of_change_has_its_status_counts_and_exact_bytes() {
        use FileStatus::{Added, Deleted, Modified};
        let crlf: &[u8] = b"\xef\xbb\xbfone\r\ntwo \r\n\r\nlast";
        let edited: &[u8] = b"1\n2\n3\n4\n5\n6\n7\n8\n9\nten\n";
        let renamed = FileStatus::Renamed { from: "a".into() };
        let a = |data| (FILE, &b"a"[..], data);
        let b = |data| (FILE, &b"b"[..], data);
        check(&[], &[a(crlf)], Added, (4, 0), (None, Some(crlf)));
        check(&[a(crlf)], &[], Deleted, (0, 4), (Some(crlf), None));
        check(&[], &[a(b"")], Added, (0, 0), (None, Some(b"")));
        let sides = (Some(LINES), Some(edited));
        check(&[a(LINES)], &[a(edited)], Modified, (1, 1), sides);
        check(&[a(LINES)], &[b(edited)], renamed, (1, 1), sides);
        // A copy is a new file.
        let copy = [a(LINES), b(LINES)];
        check(&[a(LINES)], &copy, Added, (10, 0), (None, Some(LINES)));
        let (zero, one): (&[u8], &[u8]) = (b"\0\n0\n", b"\0\n1\n\n");
        let sides = (Some(zero), Some(one));
        check(&[a(zero)], &[a(one)], Modified, (0, 0), sides);
        let sides = (Some(LINES), Some(LINES));
        let run = ("100755", &b"a"[..], LINES);
        check(&[a(LINES)], &[run], Modified, (0, 0), sides);
    }

    #[test]
    fn links_and_submodules_read_as_text() {
        use FileStatus::Modified;
        let link = |to| -> Entry { (LINK, b"a", to) };
        let sides: (Option<&[u8]>, Option<&[u8]>) = (Some(b"x"), Some(b"y/z"));
        check(&[link(b"x")], &[link(b"y/z")], Modified, (1, 1), sides);
        let sides = (Some(LINES), Some(&b"x"[..]));
        let file = (FILE, &b"a"[..], LINES);
        check(&[file], &[link(b"x")], Modified, (1, 10), sides);

        let ids = ["1".repeat(40), "2".repeat(40)];
        let [old, new] = ids
            .each_ref()
            .map(|id| (SUBMODULE, &b"a"[..], id.as_bytes()));
        let [was, is] = ids.each_ref().map(|id| format!("Subproject commit {id}\n"));
        let sides = (Some(was.as_bytes()), Some(is.as_bytes()));
        check(&[old], &[new], Modified, (1, 1), sides);
    }

    #[test]
    fn any_file_name_works() {
        let names: [&[u8]; 6] = [
            b"a b/ c ",
            b"tab\there",
            b"\"quoted\" 'name'",
            "\u{4e2d}\u{6587}/\u{6587}\u{4ef6}.txt".as_bytes(),
            b":100644 -x",
            b"raw\xff",
        ];
        let new = names.map(|name| (FILE, name, name));
        let (dir, files) = changed(&[], &new);
        assert_eq!(files.len(), names.len());
        for name in names {
            let shown = String::from_utf8_lossy(name);
            let file = files.iter().find(|file| file.path == shown).unwrap();
            assert_eq!(file.added, 1);
            let (_, new) = read_pr_file(dir.path(), file).unwrap();
            assert_eq!(new.as_deref(), Some(name));
        }
        let old: Entry = (FILE, b"old\t\"n\"", LINES);
        let (_dir, files) = changed(&[old], &[(FILE, b"new\t\"n\"", LINES)]);
        assert_eq!(files[0].path, "new\t\"n\"");
        let from = "old\t\"n\"".into();
        assert_eq!(files[0].status, FileStatus::Renamed { from });
    }

    #[test]
    fn only_the_pull_requests_own_files_are_listed() {
        let dir = repo();
        let root = dir.path();
        let kept: Entry = (FILE, b"kept", b"1\n");
        let start = commit(root, "main", None, &[kept]);
        let head = commit(
            root,
            "topic",
            Some(&start),
            &[kept, (FILE, b"mine", b"m\n")],
        );
        let theirs = [(FILE, &b"kept"[..], &b"2\n"[..]), (FILE, b"theirs", b"t\n")];
        let base = commit(root, "main", Some(&start), &theirs);
        let files = files_since(root, &pr(&head), &base).unwrap();
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["mine"]);
    }

    #[test]
    fn user_settings_change_nothing() {
        let dir = repo();
        let root = dir.path();
        let (one, two) = ("1".repeat(40), "2".repeat(40));
        let old: [Entry; 3] = [
            (FILE, b"a.txt", LINES),
            (FILE, b"sub/c.txt", b"x\n"),
            (SUBMODULE, b"module", one.as_bytes()),
        ];
        let new: [Entry; 3] = [
            (FILE, b"b.txt", LINES),
            (FILE, b"sub/c.txt", b"x \n"),
            (SUBMODULE, b"module", two.as_bytes()),
        ];
        let base = commit(root, "main", None, &old);
        let head = commit(root, "topic", Some(&base), &new);
        let sub = root.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let files = || files_since(&sub, &pr(&head), &base).unwrap();
        let before = files();
        assert_eq!(before.len(), 3, "{before:?}");

        let attributes = root.join("user-attributes");
        std::fs::write(&attributes, "*.txt -diff\n").unwrap();
        let modules = "[submodule \"module\"]\npath = module\nurl = x\nignore = all\n";
        std::fs::write(root.join(".gitmodules"), modules).unwrap();
        std::fs::write(root.join(".gitattributes"), "*.txt diff=own\n").unwrap();
        for (key, value) in [
            ("diff.noprefix", "true"),
            ("diff.external", "false"),
            ("diff.renames", "false"),
            ("diff.relative", "true"),
            ("diff.ignoreSubmodules", "all"),
            ("diff.own.textconv", "false"),
            ("diff.own.command", "false"),
            ("submodule.module.ignore", "all"),
            ("color.ui", "always"),
            ("core.attributesFile", attributes.to_str().unwrap()),
        ] {
            say(root, &["config", key, value]);
        }
        assert_eq!(files(), before);
        std::fs::remove_file(root.join(".gitattributes")).unwrap();
        assert_eq!(files(), before, "user attributes");
    }

    /// Lists files that are renamed and edited, so git compares contents to pair them.
    fn assert_renames_are_paired(count: usize, settings: &[(&str, &str)]) {
        let side = |folder: &str, last: &str| -> Vec<(String, String)> {
            let body = |i: usize| -> String {
                let lines = (0..20).map(|n| format!("file {i} line {n}\n"));
                lines.chain([last.to_string()]).collect()
            };
            let file = |i| (format!("{folder}{i}.txt"), body(i));
            (0..count).map(file).collect()
        };
        let (old, new) = (side("old", "x\n"), side("new", "y\n"));
        let [old, new] = [&old, &new].map(|side| -> Vec<Entry> {
            side.iter()
                .map(|(path, data)| (FILE, path.as_bytes(), data.as_bytes()))
                .collect()
        });
        let dir = repo();
        let base = commit(dir.path(), "main", None, &old);
        let head = commit(dir.path(), "topic", Some(&base), &new);
        for (key, value) in settings {
            say(dir.path(), &["config", key, value]);
        }
        let files = files_since(dir.path(), &pr(&head), &base).unwrap();
        let renamed = |f: &&PrFile| matches!(f.status, FileStatus::Renamed { .. });
        let found = files.iter().filter(renamed).count();
        assert_eq!((found, files.len()), (count, count), "{settings:?}");
    }

    #[test]
    fn a_users_rename_limit_does_not_split_a_rename() {
        assert_renames_are_paired(2, &[]);
        assert_renames_are_paired(2, &[("diff.renameLimit", "1")]);
    }

    #[test]
    fn no_rename_setting_changes_the_listed_files() {
        for (count, limit) in [(2, "1"), (5, "1"), (5, "2"), (5, "4")] {
            for renames in ["true", "false", "copies"] {
                let settings = [("diff.renameLimit", limit), ("diff.renames", renames)];
                assert_renames_are_paired(count, &settings);
            }
        }
    }

    /// Every file outside the object store.
    fn state(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut folders = vec![root.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if !path.is_dir() {
                    files.insert(path.clone(), std::fs::read(path).unwrap());
                } else if path != root.join(".git").join("objects") {
                    folders.push(path);
                }
            }
        }
        files
    }

    #[test]
    fn missing_commits_are_fetched_and_only_the_object_store_changes() {
        let remote = repo();
        let from = remote.path().to_str().unwrap();
        let kept: Entry = (FILE, b"kept", b"1\n");
        let start = commit(remote.path(), "main", None, &[kept]);
        commit(remote.path(), "gone", Some(&start), &[kept]);
        let parent = tempfile::tempdir().unwrap();
        for name in ["named", "url"] {
            say(parent.path(), &["clone", "-q", from, name]);
            let root = parent.path().join(name);
            for (key, value) in [
                ("fetch.prune", "true"),
                ("fetch.pruneTags", "true"),
                ("fetch.writeCommitGraph", "true"),
                ("remote.origin.tagOpt", "--tags"),
                ("remote.origin.followRemoteHEAD", "always"),
                ("gc.auto", "1"),
            ] {
                say(&root, &["config", key, value]);
            }
            // Stands in for the network.
            let key = format!("url.{from}.insteadOf");
            say(
                &root,
                &["config", &key, "https://example.invalid/Owner/Name.git"],
            );
        }

        let base = commit(
            remote.path(),
            "main",
            Some(&start),
            &[kept, (FILE, b"b", b"b\n")],
        );
        let head = commit(
            remote.path(),
            "topic",
            Some(&start),
            &[kept, (FILE, b"h", b"h\n")],
        );
        say(remote.path(), &["tag", "v1", &head]);
        say(remote.path(), &["branch", "-q", "-D", "gone"]);
        say(remote.path(), &["symbolic-ref", "HEAD", "refs/heads/topic"]);

        for name in ["named", "url"] {
            let root = parent.path().join(name);
            let before = state(&root);
            assert!(!has_commit(&root, &head).unwrap());
            if name == "named" {
                fetch(&root, "origin", &base, &head).unwrap();
            }
            let files = files_since(&root, &pr(&head), &base).unwrap();
            assert_eq!(files.len(), 1);
            let sides = read_pr_file(&root, &files[0]).unwrap();
            assert_eq!(sides, (None, Some(b"h\n".to_vec())));
            assert!(state(&root) == before, "{name}: more than objects changed");
        }
    }

    #[test]
    fn the_users_own_ssh_command_is_kept() {
        let dir = repo();
        say(
            dir.path(),
            &["config", "core.sshCommand", "echo own-ssh >&2; false"],
        );
        let id = "1".repeat(40);
        let error = fetch(dir.path(), "ssh://example.invalid/o/n", &id, &id).unwrap_err();
        assert!(error.contains("own-ssh"), "{error}");
        assert!(!error.contains('\n'));
    }

    #[test]
    fn unrelated_histories_say_the_local_history_is_too_short() {
        let dir = repo();
        let base = commit(dir.path(), "main", None, &[(FILE, b"a", b"a")]);
        let head = commit(dir.path(), "topic", None, &[(FILE, b"b", b"b")]);
        let error = files_since(dir.path(), &pr(&head), &base).unwrap_err();
        assert!(error.contains("too short"), "{error}");
    }

    #[test]
    fn ids_that_are_not_full_hex_are_refused() {
        let dir = repo();
        let good = commit(dir.path(), "main", None, &[]);
        assert_eq!(files_since(dir.path(), &pr(&good), &good), Ok(Vec::new()));
        for bad in [
            "",
            "HEAD",
            "--all",
            &good[1..],
            &"g".repeat(40),
            &"a".repeat(41),
        ] {
            let error = files_since(dir.path(), &pr(bad), &good).unwrap_err();
            assert!(error.contains("head commit"), "{bad}: {error}");
            let error = files_since(dir.path(), &pr(&good), bad).unwrap_err();
            assert!(error.contains("base commit"), "{bad}: {error}");
        }
    }

    #[test]
    fn the_remote_is_chosen_by_its_url() {
        let pr = "https://github.com/Owner/Name/pull/7";
        for url in [
            "https://github.com/owner/name",
            "HTTPS://GitHub.com/Owner/Name.git",
            "https://user:secret@github.com:443/Owner/Name.git/",
            "ssh://git@github.com/Owner/Name.git",
            "ssh://git@github.com:22/owner/name",
            "git@github.com:Owner/Name.git",
            "github.com:/owner/name",
        ] {
            let remotes = format!(
                "fork\tgit@github.com:me/name.git (fetch)\nup\t{url} (fetch)\nup\tx (push)\n"
            );
            assert_eq!(fetch_source(&remotes, pr).as_deref(), Ok("up"), "{url}");
        }
        for url in [
            "https://gitlab.com/owner/name",
            "https://github.com:8443/owner/name",
            "https://github.com/owner/name2",
            "https://github.com/x/owner/name",
            "http://github.com/owner/name",
            "file:///github.com/owner/name",
            "/github.com/owner/name",
            "",
        ] {
            let remotes = format!("other\t{url} (fetch)\n");
            let source = fetch_source(&remotes, pr);
            assert_eq!(source.as_deref(), Ok("https://github.com/Owner/Name.git"));
        }
        // Only the push address matches.
        assert_ne!(
            fetch_source("p\tgit@github.com:owner/name (push)\n", pr).as_deref(),
            Ok("p")
        );
        for bad in [
            "",
            "u",
            "http://github.com/o/n/pull/1",
            "--upload-pack=x",
            "https://h/o",
        ] {
            assert!(fetch_source("", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_huge_file_is_cut_and_shown_as_too_large() {
        let full = vec![b'x'; MAX_READ as usize - 1];
        let huge = vec![b'x'; MAX_READ as usize + 9];
        let old: Entry = (FILE, b"a", &full);
        let (dir, files) = changed(&[old], &[(FILE, b"a", &huge)]);
        let (old, new) = read_pr_file(dir.path(), &files[0]).unwrap();
        assert!(
            old.as_deref() == Some(&full[..]),
            "the largest file is whole"
        );
        assert_eq!(new.as_ref().map(Vec::len), Some(MAX_READ as usize));
        assert!(!matches!(diff(old.as_deref(), None), FileDiff::TooLarge));
        assert!(matches!(diff(None, new.as_deref()), FileDiff::TooLarge));
    }

    #[test]
    fn errors_are_one_line_without_credentials() {
        assert_eq!(
            one_line("fatal: 'https://me:p@ss@host/o/n.git/': no\r\n\nsee ssh://git@host x@y\n"),
            "fatal: 'https://host/o/n.git/': no see ssh://host x@y"
        );
        assert_eq!(one_line("://tok@"), "://");
    }
}
