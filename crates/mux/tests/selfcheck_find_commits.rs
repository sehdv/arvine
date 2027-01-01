use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::slice;

use arvine_mux::history::{find_commits, recent_commits};

/// Git in `cwd`, fed `input`, committing at `time`; its output without the last newline.
fn run(cwd: &Path, args: &[&str], input: &[u8], author: &str, time: i64) -> String {
    let date = format!("@{time} +0000");
    let mut child = Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.email=zed@mail.example", "-c", "user.name=Cora"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_NAME", author)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input)
        .expect("write");
    let out = child.wait_with_output().expect("wait");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string()
}

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Repo(tempfile::tempdir().expect("folder"));
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
    fn git(&self, args: &[&str]) -> String {
        run(self.path(), args, b"", "Cora", 1_000)
    }
    fn by(&self, author: &str, time: i64, message: &str) -> String {
        let args = [
            "commit",
            "-q",
            "--allow-empty",
            "--cleanup=verbatim",
            "-F",
            "-",
        ];
        run(self.path(), &args, message.as_bytes(), author, time);
        self.git(&["rev-parse", "HEAD"])
    }
}

fn ids(cwd: &Path, text: &str, limit: usize) -> Vec<String> {
    let found = find_commits(cwd, text, limit);
    let found = found.unwrap_or_else(|e| panic!("{text:?}: {e}"));
    found.into_iter().map(|c| c.id).collect()
}

/// The ids of `recent_commits` that are in `wanted`, in its order.
fn in_log_order(cwd: &Path, wanted: &[&String]) -> Vec<String> {
    let all = recent_commits(cwd, 10_000).expect("list");
    let all = all.into_iter().map(|c| c.id);
    all.filter(|id| wanted.contains(&id)).collect()
}

fn check(cwd: &Path, text: &str, wanted: &[&String]) {
    assert_eq!(ids(cwd, text, 100), in_log_order(cwd, wanted), "{text:?}");
}

#[test]
fn message_and_author_name_are_searched() {
    let repo = Repo::new();
    let subject = repo.by("Ann Author", 10, "fix the parser");
    let body = repo.by(
        "Bo",
        20,
        "two\n\nwalrus in the body\nsecond walrus line otter",
    );
    let both = repo.by("Heron", 30, "about the heron");
    repo.git(&["checkout", "-q", "-b", "side"]);
    let side = repo.by("Bo", 40, "on side");
    repo.git(&["checkout", "-q", "main"]);
    repo.by("Bo", 50, "on main");
    repo.git(&["merge", "-q", "--no-ff", "-m", "join badger", "side"]);
    let merge = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["notes", "add", "-m", "zebra note", &subject]);
    std::fs::write(repo.path().join(".mailmap"), "Mapped <zed@mail.example>\n").expect("mailmap");
    let cases: [(&str, &[&String]); 14] = [
        ("parser", &[&subject]),
        ("  PaRsEr \t\n", &[&subject]),
        ("walrus", &[&body]),
        ("line otter", &[&body]),
        ("ann auth", &[&subject]),
        ("Author", &[&subject]),
        ("heron", &[&both]),
        ("badger", &[&merge]),
        ("on side", &[&side]),
        ("mail.example", &[]),
        ("zed", &[]),
        ("zebra", &[]),
        ("Mapped", &[]),
        ("nothing has this", &[]),
    ];
    for (text, wanted) in cases {
        check(repo.path(), text, wanted);
    }
    let found = find_commits(repo.path(), "badger", 9).expect("found");
    assert_eq!(found, recent_commits(repo.path(), 1).expect("list"));
}

#[test]
fn text_is_never_a_pattern_an_option_or_a_revision() {
    let repo = Repo::new();
    let texts = [
        "a.b",
        "a*b",
        "a?b",
        "[y]",
        "(x)",
        "^top",
        "end$",
        "a|b",
        "c+d",
        "e{2}",
        "back\\slash",
        "\\(g\\)",
        "h\\+",
        "-n1",
        "--all",
        "--author=Cora",
        "-",
        "HEAD",
        "main..main",
        "\"q\"",
        "it's",
        "%H%x00",
        "a<b>c",
        "<",
        "\u{1f680} go",
        "\u{202e}rtl\u{200f}",
        "Über",
        "ΣΟΦΟΣ",
        "straße",
        "İstanbul",
        "* [",
        "x  y",
        "]",
        "\\",
    ];
    let subjects = texts.map(|t| repo.by("Cora", 10, &format!("s {t} e")));
    // What a pattern would also hit.
    for near in [
        "axb", "aab", "y", "x", "top", "end", "ee", "cd", "g", "hh", "xy",
    ] {
        repo.by("Cora", 20, near);
    }
    let authors = [
        "n.m",
        "n*m",
        "[k]",
        "(j)",
        "^v",
        "w$",
        "p|q",
        "r+s",
        "t\\u",
        "-dash",
        "Jürgen \u{1f600}",
    ];
    let named = authors.map(|a| repo.by(a, 30, "by a name"));
    for (at, text) in texts.iter().enumerate() {
        // Some texts are a part of another one, or of a name.
        let every = subjects.iter().zip(texts).chain(named.iter().zip(authors));
        let wanted: Vec<&String> = every
            .filter(|(_, other)| other.contains(text))
            .map(|(id, _)| id)
            .collect();
        let got = ids(repo.path(), text, 100);
        assert!(got.contains(&subjects[at]), "{text:?}");
        assert_eq!(got, in_log_order(repo.path(), &wanted), "{text:?}");
    }
    for (at, name) in authors.iter().enumerate() {
        check(repo.path(), name, &[&named[at]]);
    }
    for text in [
        "nxm",
        "STRASSE",
        "istanbul",
        "Cora <",
        "Cora <zed",
        "a.*b",
        "s .* e",
    ] {
        check(repo.path(), text, &[]);
    }
}

#[test]
fn an_address_with_other_letters_is_no_name() {
    let repo = Repo::new();
    let address = "--author=Bo <wärme@mail.example>";
    repo.git(&["commit", "-q", "--allow-empty", "-m", "x", address]);
    let named = repo.by("Jörg Ωmega", 2_000, "y");
    check(repo.path(), "wärme", &[]);
    check(repo.path(), "Jörg", &[&named]);
    check(repo.path(), "Ωmega", &[&named]);
}

#[cfg(windows)]
#[test]
fn case_is_ignored_beyond_ascii_on_windows() {
    let repo = Repo::new();
    let message = repo.by("Cora", 10, "Über ΣΟΦΟΣ école");
    let author = repo.by("Änne Ölander", 20, "other");
    for text in ["über", "ÜBER", "σοφοσ", "ÉCOLE"] {
        check(repo.path(), text, &[&message]);
    }
    for text in ["änne", "ÖLANDER"] {
        check(repo.path(), text, &[&author]);
    }
}

#[test]
fn nothing_to_search_for_or_in() {
    let repo = Repo::new();
    let outside = tempfile::tempdir().expect("folder");
    for blank in ["", " ", " \t\r\n "] {
        assert_eq!(find_commits(outside.path(), blank, 9), Ok(Vec::new()));
    }
    assert!(find_commits(outside.path(), "one", 9).is_err());
    assert!(find_commits(outside.path(), "one", 0).is_err());
    assert_eq!(find_commits(repo.path(), "one", 9), Ok(Vec::new()));
    assert_eq!(find_commits(repo.path(), "abcd", 9), Ok(Vec::new()));
    let id = repo.by("Cora", 10, "one\ntwo");
    for text in ["one\ntwo", "one\rtwo", "one\0two", "nope\none", "one\n\nx"] {
        assert_eq!(ids(repo.path(), text, 9), [""; 0], "{text:?}");
    }
    assert_eq!(ids(repo.path(), "one", 0), [""; 0]);
    assert_eq!(ids(repo.path(), "one", usize::MAX), [id]);
    std::fs::write(repo.path().join(".git/refs/heads/main"), "broken\n").expect("write");
    assert!(find_commits(repo.path(), "one", 9).is_err());
}

#[test]
fn ids_are_found_by_their_start() {
    let repo = Repo::new();
    let first = repo.by("Cora", 10, "first");
    repo.git(&["tag", "-a", "-m", "t", "v1"]);
    let tag = repo.git(&["rev-parse", "v1"]);
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let blob = run(
        repo.path(),
        &["hash-object", "-w", "--stdin"],
        b"blob",
        "Cora",
        1,
    );
    repo.git(&["checkout", "-q", "-b", "side"]);
    let unreachable = repo.by("Cora", 20, "not on main");
    repo.git(&["checkout", "-q", "main"]);
    // A message that holds the start of another commit's id.
    let start = &first[..8];
    let mention = repo.by("Cora", 30, &format!("reverts {start}"));
    let upper = first[..12].to_uppercase();
    let short = repo.git(&["rev-parse", "--short", &first]);
    for text in [&first[..], &first[..4], &first[..5], &upper, &short] {
        assert!(ids(repo.path(), text, 9).contains(&first), "{text}");
    }
    assert_eq!(ids(repo.path(), start, 9), [mention.clone(), first.clone()]);
    assert_eq!(ids(repo.path(), start, 1), slice::from_ref(&mention));
    assert_eq!(ids(repo.path(), &first, 9), slice::from_ref(&first));
    // Too short, inside the id, past its end, and no commit of HEAD.
    let past = format!("{first}0");
    let none = [&first[8..20], &past, &unreachable, &tree, &blob, &tag];
    // Three digits are only a text, here one of the message that names the id.
    assert_eq!(ids(repo.path(), &first[..3], 9), slice::from_ref(&mention));
    for text in none {
        assert_eq!(ids(repo.path(), text, 9), [""; 0], "{text}");
    }
}

/// `count` commits in a line on `branch`, the newest last.
fn import(repo: &Repo, branch: &str, count: i64) -> Vec<String> {
    let mut stream = String::new();
    for n in 1..=count {
        let message = format!("{branch} {n}");
        stream += &format!(
            "commit refs/heads/{branch}\nauthor Cora <zed@mail.example> {n} +0000\ncommitter c <c@d> {n} +0000\ndata {}\n{message}\n",
            message.len()
        );
    }
    let args = ["fast-import", "--quiet"];
    run(repo.path(), &args, stream.as_bytes(), "Cora", 1);
    let log = repo.git(&["log", "--format=%H", branch]);
    log.lines().map(str::to_string).collect()
}

#[test]
fn many_commits_and_ambiguous_starts() {
    let repo = Repo::new();
    let main = import(&repo, "main", 3000);
    let other = import(&repo, "other", 3000);
    let mut starts: HashMap<&str, Vec<&String>> = HashMap::new();
    for id in &main {
        starts.entry(&id[..4]).or_default().push(id);
    }
    // 3000 ids of 65536 starts give dozens of starts that are used twice.
    let shared = starts.iter().filter(|(_, of)| of.len() > 1).take(5);
    let mut ran = 0;
    for (start, of) in shared {
        let got = ids(repo.path(), start, 100);
        let wanted: Vec<String> = of.iter().map(|id| id.to_string()).collect();
        assert_eq!(got, wanted, "{start}");
        assert_eq!(ids(repo.path(), start, 1), wanted[..1], "{start}");
        ran += 1;
    }
    assert_eq!(ran, 5);
    // A start that an id of each branch has.
    let reachable: HashSet<&str> = main.iter().map(|id| &id[..4]).collect();
    let twin = other.iter().find(|id| reachable.contains(&id[..4]));
    let start = &twin.expect("a shared start")[..4];
    let wanted: Vec<String> = starts[start].iter().map(|id| id.to_string()).collect();
    assert_eq!(ids(repo.path(), start, 100), wanted);
    assert_eq!(ids(repo.path(), "main", 5000), main);
    assert_eq!(ids(repo.path(), "main", 7), main[..7]);
    // The author's name is searched, the committer and the address are not.
    assert_eq!(ids(repo.path(), "Cora", 3), main[..3]);
    assert_eq!(ids(repo.path(), "c@d", 3), [""; 0]);
    assert_eq!(ids(repo.path(), "zed@mail", 3), [""; 0]);
}

#[test]
fn runs_are_merged_newest_first_without_repeats() {
    let repo = Repo::new();
    let oldest = repo.by("Kiwi", 100, "plain one");
    let second = repo.by("Cora", 200, "kiwi two");
    let third = repo.by("Kiwi", 300, "plain three");
    // A clock that was wrong: newer in the history, older by its time.
    let skewed = repo.by("Cora", 50, "kiwi skewed");
    let fifth = repo.by("Kiwi", 400, "kiwi five");
    let all = [&oldest, &second, &third, &skewed, &fifth];
    let got = ids(repo.path(), "kiwi", 100);
    assert_eq!(got.len(), 5);
    for id in all {
        assert!(got.contains(id));
    }
    assert_eq!(got[0], fifth);
    // Each run keeps git's order, also where the times do not.
    let at = |id: &String| got.iter().position(|g| g == id);
    assert!(at(&skewed) < at(&second));
    assert!(at(&third) < at(&oldest));
    for limit in 1..=5 {
        assert_eq!(ids(repo.path(), "kiwi", limit), got[..limit], "{limit}");
    }
    // Equal times: the order is free, the set is not.
    let twin = Repo::new();
    let one = twin.by("Cora", 7, "lime");
    let two = twin.by("Lime", 7, "plain");
    let mut got = ids(twin.path(), "lime", 9);
    got.sort();
    let mut wanted = [one, two];
    wanted.sort();
    assert_eq!(got, wanted);
}

#[test]
fn shallow_clone_is_searched_to_its_edge() {
    let repo = Repo::new();
    let old = repo.by("Cora", 10, "plum old");
    let new = repo.by("Cora", 20, "plum new");
    let to = tempfile::tempdir().expect("folder");
    let at = to.path().join("shallow");
    let path = repo.path().to_string_lossy().replace('\\', "/");
    let source = format!("file:///{}", path.trim_start_matches('/'));
    let target = at.to_string_lossy();
    repo.git(&["clone", "-q", "--depth", "1", &source, &target]);
    assert_eq!(ids(&at, "plum", 9), slice::from_ref(&new));
    assert_eq!(ids(&at, &new[..10], 9), [new]);
    assert_eq!(ids(&at, &old, 9), [""; 0]);
}

#[test]
fn settings_and_replace_refs_change_nothing() {
    let repo = Repo::new();
    let one = repo.by("Cora", 10, "fig (one) a.b\n\n# hash line\nauto line");
    let two = repo.by("Jürgen", 20, "fig two axb");
    repo.git(&["notes", "add", "-m", "quince", &one]);
    let texts = [
        "fig",
        "a.b",
        "(one)",
        "# hash",
        "auto",
        "quince",
        "Jürgen",
        "Mapped",
        "cora",
        &one[..9],
    ];
    let before = texts.map(|t| find_commits(repo.path(), t, 9).expect(t));
    let mailmap = repo.path().join("map");
    std::fs::write(&mailmap, "Mapped <zed@mail.example>\n").expect("mailmap");
    std::fs::write(repo.path().join(".mailmap"), "Mapped <zed@mail.example>\n").expect("mailmap");
    let mailmap = mailmap.to_string_lossy();
    for (key, value) in [
        ("mailmap.file", &*mailmap),
        ("log.mailmap", "true"),
        ("log.decorate", "full"),
        ("log.date", "relative"),
        ("log.showSignature", "true"),
        ("log.follow", "true"),
        ("log.showRoot", "false"),
        ("log.abbrevCommit", "true"),
        ("log.diffMerges", "on"),
        ("grep.patternType", "perl"),
        ("grep.extendedRegexp", "true"),
        ("grep.lineNumber", "true"),
        ("i18n.logOutputEncoding", "ISO-8859-1"),
        ("i18n.commitEncoding", "ISO-8859-1"),
        ("core.commentChar", "a"),
        ("notes.displayRef", "refs/notes/*"),
    ] {
        repo.git(&["config", key, value]);
    }
    for (text, wanted) in texts.iter().zip(before) {
        assert_eq!(find_commits(repo.path(), text, 9), Ok(wanted), "{text}");
    }
    // A replaced commit is searched as recent_commits shows it, under its own id.
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let args = ["commit-tree", "-p", &one, "-m", "mango", &tree];
    let other = run(repo.path(), &args, b"", "Nora", 20);
    repo.git(&["replace", &two, &other]);
    assert_eq!(ids(repo.path(), "mango", 9), slice::from_ref(&two));
    assert_eq!(ids(repo.path(), "Nora", 9), slice::from_ref(&two));
    assert_eq!(ids(repo.path(), "axb", 9), [""; 0]);
    assert_eq!(ids(repo.path(), &two[..10], 9), [two]);
}

#[test]
fn a_message_in_another_encoding_is_read() {
    let repo = Repo::new();
    let tree = repo.git(&["write-tree"]);
    let mut text = format!(
        "tree {tree}\nauthor A <a@b> 5 +0000\ncommitter c <c@d> 7 +0000\nencoding ISO-8859-1\n\n"
    )
    .into_bytes();
    text.extend(b"gr\xfcn\n");
    let args = ["hash-object", "-t", "commit", "-w", "--stdin"];
    let id = run(repo.path(), &args, &text, "Cora", 1);
    repo.git(&["update-ref", "HEAD", &id]);
    assert_eq!(ids(repo.path(), "grün", 9), [id]);
}

/// Text of up to `most` pieces, picked by a fixed sequence.
fn pieces(seed: &mut u64, most: u64) -> String {
    const PIECES: [&str; 40] = [
        "a",
        "B",
        "7",
        " ",
        "  ",
        ".",
        "*",
        "[",
        "]",
        "\\",
        "^",
        "$",
        "(",
        ")",
        "|",
        "+",
        "?",
        "{",
        "}",
        "-",
        "\"",
        "'",
        "<",
        ">",
        "=",
        "%",
        "~",
        "@",
        "#",
        "&",
        "/",
        ":",
        "é",
        "ü",
        "ß",
        "\u{1f680}",
        "\t",
        "\\E",
        "\\Q",
        "[^<]*",
    ];
    let mut next = |of: u64| {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (*seed >> 33) % of
    };
    let count = 1 + next(most);
    (0..count).map(|_| PIECES[next(40) as usize]).collect()
}

#[test]
fn any_text_is_found_where_it_stands_and_nowhere_else() {
    let repo = Repo::new();
    let mut seed = 7;
    let mut messages = HashMap::new();
    for time in 10..50 {
        let name = format!("n{}z", pieces(&mut seed, 5).replace(['<', '>'], ""));
        let message = format!("m{}\n{}", pieces(&mut seed, 6), pieces(&mut seed, 6));
        messages.insert(repo.by(&name, time, &message), message);
    }
    let commits = recent_commits(repo.path(), 100).expect("list");
    assert_eq!(commits.len(), 40);
    let mut texts: Vec<String> = (0..80).map(|_| pieces(&mut seed, 3)).collect();
    for (at, commit) in commits.iter().enumerate() {
        let from = if at % 2 == 0 {
            &commit.author
        } else {
            &messages[&commit.id]
        };
        let line = from.lines().last().expect("a line");
        let tail: String = line.chars().skip(at % 3).take(1 + at % 7).collect();
        texts.push(
            tail.to_ascii_uppercase()
                .replace('É', "é")
                .replace('Ü', "ü"),
        );
    }
    let mut ran = 0;
    for text in &texts {
        let wanted = text.trim().to_ascii_lowercase();
        if wanted.is_empty() {
            continue;
        }
        let hex = wanted.len() >= 4 && wanted.bytes().all(|b| b.is_ascii_hexdigit());
        let has = |s: &str| s.to_ascii_lowercase().contains(&wanted);
        let expected: Vec<&String> = commits
            .iter()
            .filter(|c| {
                has(&c.author)
                    || messages[&c.id].split('\n').any(has)
                    || (hex && c.id.starts_with(&wanted))
            })
            .map(|c| &c.id)
            .collect();
        check(repo.path(), text, &expected);
        ran += 1;
    }
    assert!(ran > 100, "{ran}");
}

#[test]
fn names_with_odd_letters_after_the_match_are_found() {
    let repo = Repo::new();
    let tree = repo.git(&["write-tree"]);
    let tails: [&[u8]; 7] = [
        b" \xf0\x9f\x9a\x80",
        b" \xc3\x96",
        b"e\xcc\x81",
        b" \xe2\x80\xae x",
        b" \xff\xfe",
        b" J\xfcrgen",
        b"\x01\x7f",
    ];
    for tail in tails {
        let mut text = format!("tree {tree}\nauthor Quokka").into_bytes();
        text.extend(tail);
        text.extend(b" <a@b> 5 +0000\ncommitter c <c@d> 7 +0000\n\nm\n");
        let args = [
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--stdin",
            "--literally",
        ];
        let id = run(repo.path(), &args, &text, "Cora", 1);
        repo.git(&["update-ref", "HEAD", &id]);
        for wanted in ["Quokka", "quok"] {
            assert_eq!(
                ids(repo.path(), wanted, 9),
                slice::from_ref(&id),
                "{tail:?}"
            );
        }
    }
}

#[test]
fn a_name_is_searched_like_a_message() {
    let pairs = [
        ("Νίκος", "ΝΊΚΟΣ"),
        ("Νίκος", "νίκοσ"),
        ("ΝΊΚΟΣ", "νίκος"),
        ("Οδός Ένα", "ΟΔΌΣ"),
        ("Jürgen", "JÜRGEN"),
        ("Straße", "STRAẞE"),
        ("Straße", "STRASSE"),
        ("İrem", "irem"),
        ("İrem", "İREM"),
        ("µm Ünit", "Μm"),
        ("Ǆan", "ǆan"),
        ("Ǆan", "ǅan"),
        ("Åsa", "åsa"),
        ("Ωhm", "ωHM"),
    ];
    for (held, text) in pairs {
        let repo = Repo::new();
        let message = repo.by("Cora", 10, held);
        let name = repo.by(held, 20, "plain");
        let got = ids(repo.path(), text, 9);
        assert_eq!(got.contains(&name), got.contains(&message), "{held} {text}");
    }
}

#[test]
fn long_texts_and_other_folders() {
    let repo = Repo::new();
    let long = "w.".repeat(3000);
    let first = repo.by("Cora", 10, &long);
    let second = repo.by("Cora", 20, "kiwi");
    assert_eq!(ids(repo.path(), &long, 9), slice::from_ref(&first));
    for count in [41, 64, 65, 500] {
        assert_eq!(ids(repo.path(), &"a".repeat(count), 9), [""; 0], "{count}");
    }
    repo.git(&["gc", "-q"]);
    repo.git(&["checkout", "-q", "--detach"]);
    let under = repo.path().join("under");
    std::fs::create_dir(&under).expect("folder");
    let to = tempfile::tempdir().expect("folder");
    let linked = to.path().join("linked");
    let bare = to.path().join("bare");
    let (linked_at, bare_at) = (linked.to_string_lossy(), bare.to_string_lossy());
    repo.git(&["worktree", "add", "-q", "--detach", &linked_at]);
    repo.git(&["clone", "-q", "--bare", ".", &bare_at]);
    for folder in [repo.path(), &under, &linked, &bare] {
        assert_eq!(
            ids(folder, "kiwi", 9),
            slice::from_ref(&second),
            "{folder:?}"
        );
        assert_eq!(
            ids(folder, &first[..12], 9),
            slice::from_ref(&first),
            "{folder:?}"
        );
    }
    repo.git(&["checkout", "-q", "--orphan", "empty"]);
    for text in ["kiwi", &first[..12]] {
        assert_eq!(find_commits(repo.path(), text, 9), Ok(Vec::new()), "{text}");
    }
}

#[test]
fn a_cut_off_parent_is_not_found_and_more_settings_change_nothing() {
    let repo = Repo::new();
    let old = repo.by("Cora", 10, "fig old");
    let new = repo.by("Cora", 20, "fig new");
    for (key, value) in [
        ("color.ui", "always"),
        ("color.grep", "always"),
        ("core.disambiguate", "blob"),
        ("grep.column", "true"),
        ("grep.patternType", "fixed"),
        ("format.pretty", "oneline"),
    ] {
        repo.git(&["config", key, value]);
    }
    assert_eq!(ids(repo.path(), "fig", 9), [new.clone(), old.clone()]);
    assert_eq!(ids(repo.path(), &old[..10], 9), slice::from_ref(&old));
    repo.git(&["branch", &old[..10], &new]);
    assert_eq!(ids(repo.path(), &old[..10], 9), slice::from_ref(&old));
    repo.git(&["replace", "--graft", &new]);
    for text in ["fig", &old[..10], &old] {
        let got = ids(repo.path(), text, 9);
        assert!(!got.contains(&old), "{text}");
    }
}

#[test]
fn sha256_ids_are_found() {
    let repo = Repo(tempfile::tempdir().expect("folder"));
    repo.git(&["init", "-q", "-b", "main", "--object-format=sha256"]);
    let id = repo.by("Cora", 10, "one");
    assert_eq!(id.len(), 64);
    for text in [&id[..4], &id[..40], &id[..41], &id] {
        assert_eq!(ids(repo.path(), text, 9), slice::from_ref(&id), "{text}");
    }
}

#[test]
fn a_broken_history_is_an_error() {
    let repo = Repo::new();
    let old = repo.by("Cora", 10, "fig old");
    repo.by("Cora", 20, "fig new");
    let loose = repo
        .path()
        .join(".git/objects")
        .join(&old[..2])
        .join(&old[2..]);
    let away = tempfile::tempdir().expect("folder");
    std::fs::rename(loose, away.path().join("gone")).expect("rename");
    assert!(recent_commits(repo.path(), 9).is_err());
    for text in ["fig", "Cora", &old[..10]] {
        assert!(find_commits(repo.path(), text, 9).is_err(), "{text}");
    }
}

#[test]
fn a_backslash_e_is_read_as_itself() {
    let repo = Repo::new();
    let plain = repo.by("Cora", 10, "é* only");
    let held = repo.by("Cora", 20, "x é*\\E( y");
    let named = repo.by("Nö\\Ea", 30, "plain");
    for (text, wanted) in [
        ("\\E", vec![&held, &named]),
        ("é*\\E", vec![&held]),
        ("é*\\E(", vec![&held]),
        ("\\E.*", vec![]),
        ("ö\\E", vec![&named]),
        ("é*", vec![&plain, &held]),
    ] {
        check(repo.path(), text, &wanted);
    }
}
