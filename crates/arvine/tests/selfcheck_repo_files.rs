//! Listing, searching and reading a repository's files.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use arvine::repo_files::{list, read, search, split_line};
use tempfile::TempDir;

const MAX_FILES: usize = 50_000;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_LINES: usize = 20_000;
const MAX_CHARS: usize = 2_000;

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut git = Command::new("git");
    git.arg("-C").arg(dir).args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "protocol.file.allow=always",
    ]);
    git.args(args);
    git
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = command(dir, args).output().expect("run git");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {err}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn put(dir: &Path, name: &str, bytes: &[u8]) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, bytes).expect("write");
}

/// An empty repository on a branch that is not main, apart from the user's own ignore rules.
fn repo() -> TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    git(dir.path(), &["init", "-q", "-b", "work"]);
    git(dir.path(), &["config", "core.excludesFile", "no-such-file"]);
    git(dir.path(), &["config", "core.hooksPath", "no-such-folder"]);
    dir
}

fn commit(dir: &Path) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "c"]);
}

fn files(dir: &Path) -> Vec<String> {
    list(dir).expect("list").files
}

#[test]
fn lists_what_git_does_not_ignore_once_each_in_order() {
    let dir = repo();
    let root = dir.path();
    put(root, ".gitignore", b"*.log\nbuild/\n.env\n");
    for name in ["src/a b.rs", "gone.rs", "d\u{e9}j\u{e0}/\u{6587}.txt"] {
        put(root, name, b"x");
    }
    commit(root);
    std::fs::remove_file(root.join("gone.rs")).expect("remove");
    for name in [
        "new file.rs",
        "src/deep/new.rs",
        "a.log",
        "build/out",
        ".env",
    ] {
        put(root, name, b"x");
    }
    let mut want = vec![
        ".gitignore",
        "d\u{e9}j\u{e0}/\u{6587}.txt",
        "gone.rs",
        "new file.rs",
        "src/a b.rs",
        "src/deep/new.rs",
    ];
    if cfg!(unix) {
        put(root, "two\nlines", b"x");
        want.push("two\nlines");
    }
    want.sort_unstable();
    let got = list(root).expect("list");
    assert_eq!(got.files, want);
    assert!(!got.cut);
    assert!(read(root, "gone.rs").is_err());
}

#[test]
fn a_file_in_a_merge_conflict_is_listed_once() {
    let dir = repo();
    let root = dir.path();
    put(root, "f", b"base\n");
    commit(root);
    git(root, &["checkout", "-q", "-b", "other"]);
    put(root, "f", b"theirs\n");
    commit(root);
    git(root, &["checkout", "-q", "work"]);
    put(root, "f", b"ours\n");
    commit(root);
    let merge = command(root, &["merge", "other"]).output().expect("merge");
    assert!(!merge.status.success());
    assert_eq!(files(root), ["f"]);
}

#[test]
fn submodules_and_nested_repositories_are_not_files() {
    let inner = repo();
    put(inner.path(), "inside", b"x");
    commit(inner.path());
    let dir = repo();
    let root = dir.path();
    let from = inner.path().to_str().expect("utf-8 temp path");
    git(root, &["submodule", "add", "-q", from, "sub"]);
    commit(root);
    put(root, "nested/inside", b"x");
    git(&root.join("nested"), &["init", "-q", "-b", "work"]);
    assert_eq!(files(root), [".gitmodules"]);
    // A submodule's .git is a file that points at git's own data.
    assert!(read(root, "sub/.git").is_err());
    assert!(read(root, "sub/inside").is_ok());
}

#[test]
fn an_empty_repository_has_no_files_and_no_repository_is_an_error() {
    let dir = repo();
    assert!(files(dir.path()).is_empty());
    let plain = tempfile::tempdir().expect("tempdir");
    put(plain.path(), "f", b"x");
    for root in [plain.path().to_path_buf(), plain.path().join("gone")] {
        let why = list(&root).err().expect("an error");
        assert!(!why.is_empty() && !why.contains('\n'), "{why:?}");
    }
}

#[test]
fn the_list_is_cut_after_fifty_thousand_files() {
    let dir = repo();
    let root = dir.path();
    put(root, "f", b"");
    let blob = git(root, &["hash-object", "-w", "f"]);
    std::fs::remove_file(root.join("f")).expect("remove");
    let mut index = command(root, &["update-index", "--index-info"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn git");
    let entries: String = (0..MAX_FILES)
        .map(|n| format!("100644 {blob}\tf{n:05}\n"))
        .collect();
    let mut stdin = index.stdin.take().expect("stdin");
    stdin.write_all(entries.as_bytes()).expect("write");
    drop(stdin);
    assert!(index.wait().expect("wait").success());

    let full = list(root).expect("list");
    assert_eq!((full.files.len(), full.cut), (MAX_FILES, false));
    let one_more = format!("100644,{blob},g");
    git(root, &["update-index", "--add", "--cacheinfo", &one_more]);
    let over = list(root).expect("list");
    assert_eq!((over.files.len(), over.cut), (MAX_FILES, true));
}

/// The paths that `query` finds, best first.
fn found<'a>(paths: &[&'a str], query: &str, limit: usize) -> Vec<&'a str> {
    let owned: Vec<String> = paths.iter().map(|p| (*p).to_string()).collect();
    let hits = search(&owned, query, limit);
    hits.into_iter().map(|i| paths[i]).collect()
}

#[test]
fn search_puts_the_best_path_first_in_any_input_order() {
    // Each row: a query, then every path it finds, best first.
    let cases: &[(&str, &[&str])] = &[
        ("main", &["src/main.rs", "src/domain.rs", "main/other.rs"]),
        ("gui", &["x/gui.rs", "gui/mod.rs", "graph_ui.rs"]),
        // An unbroken match in a folder beats scattered letters in a name.
        ("abc", &["abc/z.rs", "a_b_c.rs", "a/b/c.rs"]),
        ("lib.rs", &["lib.rs", "a/lib.rs", "bb/lib.rs", "cc/lib.rs"]),
        ("SRC/Main", &["src/main.rs"]),
        ("src\\main", &["src/main.rs"]),
        (" main.rs ", &["src/main.rs"]),
    ];
    for (query, want) in cases {
        let mut paths = want.to_vec();
        paths.push("unrelated.txt");
        for turn in 0..paths.len() {
            paths.rotate_left(1);
            assert_eq!(found(&paths, query, 10), *want, "{query:?} turn {turn}");
        }
        paths.reverse();
        assert_eq!(found(&paths, query, 10), *want, "{query:?} reversed");
    }
}

#[test]
fn search_gives_nothing_for_no_query_no_match_or_no_room() {
    let paths = ["a.rs", "ab.rs", "b/a.rs", "c"];
    for (query, limit) in [("", 9), ("  ", 9), ("zzz", 9), ("a", 0)] {
        assert!(found(&paths, query, limit).is_empty(), "{query:?} {limit}");
    }
    assert!(search(&[], "a", 9).is_empty());
    let all = found(&paths, "a", 9);
    assert_eq!(all.len(), 3);
    for limit in 1..5 {
        let want = &all[..limit.min(all.len())];
        assert_eq!(found(&paths, "a", limit), want, "{limit}");
    }
}

fn read_bytes(bytes: &[u8]) -> (Vec<String>, bool) {
    let dir = tempfile::tempdir().expect("tempdir");
    put(dir.path(), "f", bytes);
    let text = read(dir.path(), "f").expect("read");
    (text.lines, text.cut)
}

#[test]
fn reads_plain_lines_that_hide_nothing() {
    let cases: &[(&[u8], &[&str])] = &[
        (b"", &[]),
        (b"\n", &[""]),
        (b"a\nb\n", &["a", "b"]),
        (b"a\r\nb\r\n", &["a", "b"]),
        (b"a\n\nb", &["a", "", "b"]),
        (b"\xef\xbb\xbfa", &["a"]),
        (b"a\xff\xfeb", &["a\u{fffd}\u{fffd}b"]),
        (b"\ta\tb", &["    a    b"]),
        (
            b"a\rb\x1b[0m\x07\x7f",
            &["a\u{fffd}b\u{fffd}[0m\u{fffd}\u{fffd}"],
        ),
        (b"end\r", &["end\u{fffd}"]),
        (
            "\u{e9} \u{6587} \u{1f600}".as_bytes(),
            &["\u{e9} \u{6587} \u{1f600}"],
        ),
    ];
    for (bytes, want) in cases {
        let (lines, cut) = read_bytes(bytes);
        assert_eq!(lines, *want, "{bytes:?}");
        assert!(!cut, "{bytes:?}");
    }
    let hidden = "\u{85}\u{9b}\u{ad}\u{61c}\u{115f}\u{1160}\u{180e}\u{200b}\u{200c}\u{200d}\
        \u{200e}\u{200f}\u{2028}\u{2029}\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2060}\
        \u{2064}\u{2066}\u{2067}\u{2068}\u{2069}\u{206a}\u{206f}\u{3164}\u{feff}\u{ffa0}\
        \u{fff9}\u{fffb}\u{e0001}\u{e007f}";
    let (lines, _) = read_bytes(format!("x{hidden}").as_bytes());
    let replaced = "\u{fffd}".repeat(hidden.chars().count());
    assert_eq!(lines, [format!("x{replaced}")]);
}

#[test]
fn reading_stops_at_each_limit_and_says_so() {
    for (chars, over) in [(MAX_CHARS, false), (MAX_CHARS + 1, true)] {
        let (lines, cut) = read_bytes("\u{6587}".repeat(chars).as_bytes());
        assert_eq!(lines, ["\u{6587}".repeat(MAX_CHARS)], "{chars}");
        assert_eq!(cut, over, "{chars}");
    }
    // A tab that crosses the limit is cut like any other characters.
    let tab = format!("{}\t\nnext", "a".repeat(MAX_CHARS - 1));
    let (lines, cut) = read_bytes(tab.as_bytes());
    assert_eq!(lines[0].len(), MAX_CHARS);
    assert_eq!((lines.len(), cut), (2, true));

    for (count, over) in [(MAX_LINES, false), (MAX_LINES + 1, true)] {
        let (lines, cut) = read_bytes("a\n".repeat(count).as_bytes());
        assert_eq!((lines.len(), cut), (MAX_LINES, over), "{count}");
    }

    // Lines of 1,024 bytes, so that 2,048 of them are exactly the limit.
    let full = format!("{}\n", "a".repeat(1023)).repeat(MAX_BYTES / 1024);
    let (lines, cut) = read_bytes(full.as_bytes());
    assert_eq!((lines.len(), cut), (2048, false));
    let (lines, cut) = read_bytes(format!("{full}z").as_bytes());
    assert_eq!((lines.len(), cut), (2048, true));

    // What lies across the limit: a character of several bytes, or a CRLF.
    let head = &full[..full.len() - 1024];
    for (tail, kept) in [
        ("\u{e9}", 1023),
        ("\u{6587}", 1022),
        ("\u{6587}", 1023),
        ("\u{1f600}", 1021),
        ("\r\n", 1023),
    ] {
        let last = "b".repeat(kept);
        let (lines, cut) = read_bytes(format!("{head}{last}{tail}more").as_bytes());
        assert_eq!(lines.last(), Some(&last), "{tail:?} after {kept}");
        assert!(cut);
    }
}

/// A link to the folder `to` that needs no special right.
fn link_folder(to: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, link).expect("symlink");
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([link, to])
            .output()
            .expect("mklink");
        assert!(made.status.success(), "{made:?}");
    }
}

#[test]
fn refuses_what_is_not_a_text_file_of_the_repository() {
    let dir = repo();
    let root = dir.path().join("in");
    let outside = dir.path().join("out");
    put(&outside, "secret", b"s");
    put(&root, "src/a", b"a");
    put(&root, "bin", b"a\0b");
    link_folder(&outside, &root.join("away"));
    let mut bad: Vec<String> = [
        "",
        "gone",
        "src",
        "bin",
        "../out/secret",
        "src/../../out/secret",
        "away/secret",
        "a\0b",
        "NUL",
    ]
    .map(str::to_string)
    .to_vec();
    bad.push(outside.join("secret").to_string_lossy().into_owned());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/dev/null", root.join("null")).expect("symlink");
        let made = Command::new("mkfifo").arg(root.join("pipe")).status();
        assert!(made.expect("mkfifo").success());
        bad.extend(["null", "pipe"].map(str::to_string));
    }
    for path in bad {
        let why = read(&root, &path).err();
        assert!(why.is_some_and(|w| !w.is_empty()), "{path:?}");
    }
    assert!(read(&root, "src/a").is_ok());
}

#[test]
fn never_reads_git_data_but_reads_ignored_files() {
    let dir = repo();
    let root = dir.path();
    put(root, ".gitignore", b".env\n");
    put(root, ".env", b"KEY=1");
    put(root, ".github/ci.yml", b"on: push");
    put(root, "a.git/f", b"x");
    commit(root);
    put(root, "deep/.GiT/f", b"x");
    link_folder(&root.join(".git"), &root.join("alias"));
    link_folder(&root.join(".git").join("info"), &root.join("info"));
    for path in [
        ".git/config",
        ".GIT/config",
        "./.git/HEAD",
        "src/../.git/config",
        "deep/.GiT/f",
        "alias/config",
        "info/exclude",
    ] {
        assert!(read(root, path).is_err(), "{path}");
    }
    let absolute = root.join(".git/config");
    assert!(read(root, &absolute.to_string_lossy()).is_err());
    for path in [".env", ".gitignore", ".github/ci.yml", "a.git/f"] {
        assert!(read(root, path).is_ok(), "{path}");
    }
}

#[test]
fn a_line_number_is_split_off_only_when_it_is_one() {
    let split: &[(&str, &str, u32)] = &[
        ("a/b.rs:12", "a/b.rs", 12),
        ("a/b.rs:12:5", "a/b.rs", 12),
        ("a.rs:12:0", "a.rs", 12),
        ("C:/x.rs:3", "C:/x.rs", 3),
        ("C:\\x.rs:3:4", "C:\\x.rs", 3),
        ("a b:c.rs:4294967295", "a b:c.rs", u32::MAX),
    ];
    for (text, path, line) in split {
        assert_eq!(split_line(text), (*path, Some(*line)), "{text}");
    }
    for text in [
        "",
        "a.rs",
        "C:/x.rs",
        "C:\\x.rs",
        "a:b",
        "a.rs:0",
        "a.rs:0:5",
        "a.rs:",
        "a.rs:12:",
        ":12",
        ":12:5",
        "a.rs:+5",
        "a.rs:-5",
        "a.rs: 5",
        "a.rs:4294967296",
        "a.rs:12:99999999999",
        "a.rs:99999999999:3",
        "a.rs:\u{663}",
    ] {
        assert_eq!(split_line(text), (text, None), "{text}");
    }
}

/// Names that a shell, git or a path parser could take for something else.
#[test]
fn every_listed_name_reads_back_as_its_own_file() {
    let dir = repo();
    let root = dir.path();
    git(root, &["config", "submodule.recurse", "true"]);
    git(root, &["config", "core.quotePath", "true"]);
    let names = [
        "-z",
        "--cached",
        "#a",
        "[a]",
        "a",
        "!b",
        "c;d&e",
        "f'g",
        "h%i",
        " lead",
        "x.rs:12",
        "a.git",
        "d/.gitkeep",
        "\u{e9}/e\u{301}",
        "UPPER/lower",
    ];
    // A colon names a data stream on Windows.
    let names: Vec<&str> = names
        .into_iter()
        .filter(|n| cfg!(unix) || !n.contains(':'))
        .collect();
    for (turn, name) in names.iter().enumerate() {
        put(root, name, name.as_bytes());
        // Half of them tracked, half not.
        if turn % 2 == 0 {
            git(root, &["add", "--", &format!(":(literal){name}")]);
        }
    }
    let listed = files(root);
    assert_eq!(listed.len(), names.len(), "{listed:?}");
    for name in &listed {
        let text = read(root, name).unwrap_or_else(|why| panic!("{name:?}: {why}"));
        assert_eq!(text.lines, [name.as_str()], "{name:?}");
    }
}

#[test]
fn names_that_are_not_utf8_are_left_out() {
    let dir = repo();
    let root = dir.path();
    put(root, "f", b"");
    let blob = git(root, &["hash-object", "-w", "f"]);
    let mut index = command(root, &["update-index", "--index-info"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn git");
    let mut entries = Vec::new();
    for name in [&b"a\xff"[..], b"ok", b"z\xc3"] {
        entries.extend_from_slice(format!("100644 {blob}\t").as_bytes());
        entries.extend_from_slice(name);
        entries.push(b'\n');
    }
    let mut stdin = index.stdin.take().expect("stdin");
    stdin.write_all(&entries).expect("write");
    drop(stdin);
    assert!(index.wait().expect("wait").success());
    assert_eq!(files(root), ["f", "ok"]);
}

#[test]
fn a_link_into_git_data_shows_none_of_it() {
    let dir = repo();
    let root = dir.path();
    put(root, "f", b"x");
    commit(root);
    link_folder(&root.join(".git"), &root.join("alias"));
    link_folder(&root.join(".git").join("info"), &root.join("info"));
    put(root, "kept/f", b"x");
    link_folder(&root.join("kept"), &root.join("same"));
    let listed = files(root);
    let git_data = |n: &&String| n.starts_with("alias/") || n.starts_with("info/");
    assert_eq!(listed.iter().find(git_data), None);
    for name in ["f", "kept/f"] {
        assert!(listed.iter().any(|n| n == name), "{name}: {listed:?}");
    }
}

#[test]
fn git_data_stays_closed_however_its_name_is_written() {
    let dir = repo();
    let root = dir.path();
    put(root, "f", b"x");
    commit(root);
    for path in [
        ".git",
        ".git/config",
        ".git\\config",
        "./.git//config",
        ".Git/./config",
        "GIT~1/config",
        ".git./config",
        ".git /config",
        ".git::$INDEX_ALLOCATION/config",
        ".git/config::$DATA",
        "f/../.git/config",
    ] {
        assert!(read(root, path).is_err(), "{path:?}");
    }
    // A repository whose own folder lies under one named .git is still read.
    let inner = root.join(".git").join("kept");
    put(&inner, "g", b"y");
    assert!(read(&inner, "g").is_ok());
    assert!(read(&inner, &inner.join("g").to_string_lossy()).is_ok());
    // A bare repository has no files to list.
    assert!(list(&root.join(".git")).is_err());
    for device in ["\\\\.\\NUL", "CON", "/dev/null", "C:f", "\\f", "."] {
        assert!(read(root, device).is_err(), "{device:?}");
    }
}

/// The characters that may not reach the screen, besides the control characters.
const HIDING: &[(u32, u32)] = &[
    (0xad, 0xad),
    (0x61c, 0x61c),
    (0x115f, 0x1160),
    (0x180e, 0x180e),
    (0x200b, 0x200f),
    (0x2028, 0x202e),
    (0x2060, 0x206f),
    (0x3164, 0x3164),
    (0xfeff, 0xfeff),
    (0xffa0, 0xffa0),
    (0xfff9, 0xfffb),
    (0xe0000, 0xe007f),
];

#[test]
fn every_character_is_kept_or_replaced_by_the_rule() {
    // Tab, line ends and NUL have rules of their own.
    let all: Vec<char> = ('\u{1}'..=char::MAX)
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let mut seen = 0;
    for part in all.chunks(250 * MAX_CHARS) {
        let lines: Vec<String> = part
            .chunks(MAX_CHARS)
            .map(|line| line.iter().collect())
            .collect();
        let (got, cut) = read_bytes(lines.join("\n").as_bytes());
        assert!(!cut);
        let got: Vec<char> = got.iter().flat_map(|line| line.chars()).collect();
        assert_eq!(got.len(), part.len());
        for (c, shown) in part.iter().zip(got) {
            let code = u32::from(*c);
            let hidden = c.is_control() || HIDING.iter().any(|(a, b)| (*a..=*b).contains(&code));
            let want = if hidden { '\u{fffd}' } else { *c };
            assert_eq!(shown, want, "U+{code:04X}");
            seen += 1;
        }
    }
    assert_eq!(seen, 0x10FFFF - 0x800 - 3);
    // A NUL after the first 8 KiB does not make the file binary, and a late mark is not dropped.
    let late = ["a\n".repeat(5000).as_bytes(), b"\0\n\xef\xbb\xbf"].concat();
    let (lines, _) = read_bytes(&late);
    assert_eq!(lines[5000..], ["\u{fffd}", "\u{fffd}"]);
    assert_eq!(read_bytes(b"\xef\xbb\xbf"), (Vec::new(), false));
    assert_eq!(read_bytes(b"\xef\xbb\xbf\xef\xbb\xbf").0, ["\u{fffd}"]);
}

#[test]
fn broken_bytes_at_the_size_limit_do_no_harm() {
    let odd = [0x80, 0xc3, 0xf0, b'\r', b'\n'];
    let head = format!("{}\n", "a".repeat(1023)).repeat(MAX_BYTES / 1024);
    let mut cases = 0;
    for before in odd {
        for after in odd {
            let mut bytes = head.clone().into_bytes();
            bytes.truncate(MAX_BYTES - 1);
            bytes.extend([before, after, b'z']);
            let (lines, cut) = read_bytes(&bytes);
            let name = (before, after);
            assert!(cut, "{name:?}");
            assert_eq!(lines.len(), 2048, "{name:?}");
            assert!(lines.iter().all(|l| !l.contains(['\r', '\n'])), "{name:?}");
            let last = &lines[2047];
            assert!(last.starts_with(&"a".repeat(1018)), "{name:?}: {last}");
            if (before, after) == (b'\r', b'\n') {
                assert_eq!(last, &"a".repeat(1023), "{name:?}");
            }
            cases += 1;
        }
    }
    assert_eq!(cases, 25);
}

/// Whether the letters of `query` occur in `text` in their order.
fn scattered(text: &str, query: &str) -> bool {
    let mut letters = text.chars();
    query.chars().all(|q| letters.any(|c| c == q))
}

#[test]
fn search_finds_exactly_the_paths_that_hold_the_letters() {
    let parts = ["a", "B", "ab", "\u{e9}", "x_y", "main.rs", ".b"];
    let mut paths: Vec<String> = parts.iter().map(|p| (*p).to_string()).collect();
    for first in parts {
        for second in parts {
            paths.push(format!("{first}/{second}"));
            paths.push(format!("{first}/{second}/{first}"));
        }
    }
    let letters = ["a", "B", "m", "/", "\\", "\u{e9}", ".", "_", " "];
    let mut queries = Vec::new();
    for a in letters {
        for b in letters {
            queries.push(format!("{a}{b}"));
            for c in letters {
                queries.push(format!("{a}{b}{c}"));
            }
        }
        queries.push(a.to_string());
    }
    assert_eq!((paths.len(), queries.len()), (105, 819));
    let backwards: Vec<String> = paths.iter().rev().cloned().collect();
    for query in &queries {
        let plain = query.trim().replace('\\', "/").to_ascii_lowercase();
        let hits = search(&paths, query, paths.len());
        let got: Vec<&String> = hits.iter().map(|i| &paths[*i]).collect();
        let again = search(&backwards, query, paths.len());
        let again: Vec<&String> = again.iter().map(|i| &backwards[*i]).collect();
        assert_eq!(got, again, "{query:?}");
        let want = paths
            .iter()
            .filter(|p| !plain.is_empty() && scattered(&p.to_ascii_lowercase(), &plain))
            .count();
        assert_eq!(got.len(), want, "{query:?}");
        let groups: Vec<u8> = got
            .iter()
            .map(|path| {
                let path = path.to_ascii_lowercase();
                let name = path.rsplit('/').next().expect("a name");
                assert!(scattered(&path, &plain), "{query:?}: {path}");
                if name.contains(&plain) {
                    0
                } else if path.contains(&plain) {
                    1
                } else if scattered(name, &plain) {
                    2
                } else {
                    3
                }
            })
            .collect();
        assert!(groups.is_sorted(), "{query:?}: {got:?}");
    }
}

#[test]
fn a_split_line_always_accounts_for_the_whole_text() {
    let letters = ['a', ':', '0', '1', '/', ' '];
    let mut texts = vec![String::new()];
    let mut longest = texts.clone();
    for _ in 0..6 {
        longest = longest
            .iter()
            .flat_map(|text| letters.map(|letter| format!("{text}{letter}")))
            .collect();
        texts.extend_from_slice(&longest);
    }
    assert_eq!(texts.len(), 55_987);
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    for text in &texts {
        let (path, line) = split_line(text);
        let parts: Vec<&str> = text.rsplitn(3, ':').collect();
        // What the text ends in decides: ":line:column", else ":line".
        let want = match parts[..] {
            [column, line, path] if number(column) && number(line) => Some((path, line)),
            [line, _, ..] if number(line) => Some((&text[..text.len() - line.len() - 1], line)),
            _ => None,
        };
        let want = want.and_then(|(path, line)| {
            let line: u32 = line.parse().expect("short");
            (line > 0 && !path.is_empty()).then_some((path, Some(line)))
        });
        assert_eq!((path, line), want.unwrap_or((text, None)), "{text:?}");
    }
}
