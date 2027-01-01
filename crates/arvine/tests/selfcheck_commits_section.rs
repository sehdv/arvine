//! The recent commits section, driven without a window.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use arvine::gui::commits::{Commits, Job, Line, Loaded};
use arvine_mux::git::FileDiffStat;
use arvine_mux::history::{Commit, CommitChanges};

fn id(n: usize) -> String {
    format!("{n:040x}")
}

fn commit(n: usize) -> Commit {
    Commit {
        id: id(n),
        short_id: format!("s{n}"),
        author: "ann".into(),
        time: 1_700_000_000,
        subject: format!("subject {n}"),
        merge: false,
    }
}

fn listed(ns: impl IntoIterator<Item = usize>) -> Loaded {
    Loaded::List(Ok(ns.into_iter().map(commit).collect()))
}

fn changes(message: &str, files: usize) -> Loaded {
    Loaded::Changes(Ok(CommitChanges {
        message: message.into(),
        files: (0..files)
            .map(|n| FileDiffStat {
                path: format!("f{n}"),
                insertions: n,
                deletions: 1,
            })
            .collect(),
        diff: Ok(String::new()),
    }))
}

struct Tab {
    ws: u64,
    dir: PathBuf,
    at: Instant,
}

impl Tab {
    fn new(ws: u64, dir: &str) -> Self {
        Self {
            ws,
            dir: dir.into(),
            at: Instant::now(),
        }
    }

    fn sync(&self, c: &mut Commits) -> Vec<Job> {
        c.sync(
            Some((self.ws, self.dir.as_path())),
            Some((self.ws, self.at)),
            true,
        )
    }

    fn refresh(&mut self) {
        self.at += std::time::Duration::from_secs(30);
    }
}

fn one(mut jobs: Vec<Job>) -> Job {
    assert_eq!(jobs.len(), 1, "one job expected");
    jobs.remove(0)
}

fn shown(c: &Commits, expanded: bool) -> Vec<String> {
    c.lines(expanded)
        .into_iter()
        .filter_map(|l| match l {
            Line::Commit(row) => Some(row.subject),
            _ => None,
        })
        .collect()
}

fn notes(c: &Commits) -> Vec<String> {
    c.lines(false)
        .into_iter()
        .filter_map(|l| match l {
            Line::Note { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn files(c: &Commits) -> usize {
    c.lines(false)
        .iter()
        .filter(|l| matches!(l, Line::File(_)))
        .count()
}

fn loaded_list(tab: &Tab, ns: impl IntoIterator<Item = usize>) -> Commits {
    let mut c = Commits::default();
    let job = one(tab.sync(&mut c));
    c.finish(&job, listed(ns));
    c
}

/// Opens commit `n` and answers its load.
fn open(c: &mut Commits, tab: &Tab, n: usize, loaded: Loaded) {
    c.toggle(&id(n));
    let job = one(tab.sync(c));
    c.finish(&job, loaded);
}

#[test]
fn loads_only_when_visible_and_once_per_signal() {
    let tab = Tab::new(1, "a");
    let mut c = Commits::default();
    let signal = Some((1, tab.at));
    assert!(c.sync(Some((1, Path::new("a"))), signal, false).is_empty());
    assert!(c.sync(None, None, true).is_empty());
    let job = one(tab.sync(&mut c));
    for _ in 0..3 {
        assert!(tab.sync(&mut c).is_empty());
    }
    c.finish(&job, listed([1]));
    assert!(tab.sync(&mut c).is_empty());
    assert_eq!(shown(&c, false), ["subject 1"]);
}

#[test]
fn a_new_signal_reloads_and_keeps_the_old_list_meanwhile() {
    let mut tab = Tab::new(1, "a");
    let mut c = loaded_list(&tab, [1]);
    tab.refresh();
    let job = one(tab.sync(&mut c));
    assert_eq!(shown(&c, false), ["subject 1"]);
    tab.refresh();
    tab.refresh();
    assert!(tab.sync(&mut c).is_empty(), "two list loads at once");
    c.finish(&job, listed([2, 1]));
    let again = one(tab.sync(&mut c));
    assert_eq!(shown(&c, false), ["subject 2", "subject 1"]);
    c.finish(&again, Loaded::List(Err("fatal: boom".into())));
    assert!(tab.sync(&mut c).is_empty(), "an error loops");
    assert!(shown(&c, false).is_empty() && !notes(&c).is_empty());
    tab.refresh();
    let retry = one(tab.sync(&mut c));
    c.finish(&retry, listed([3]));
    assert_eq!(shown(&c, false), ["subject 3"]);
}

#[test]
fn another_tab_or_folder_drops_the_list_and_late_results() {
    for (ws, dir) in [(2, "a"), (1, "b"), (2, "b")] {
        let first = Tab::new(1, "a");
        let other = Tab::new(ws, dir);
        let mut c = loaded_list(&first, [1]);
        c.toggle(&id(1));
        let late = one(first.sync(&mut c));
        assert!(other.sync(&mut c).len() == 1, "only the list is new");
        assert!(shown(&c, false).is_empty());
        c.finish(&late, changes("m", 2));
        assert_eq!(files(&c), 0);
    }

    // A result asked for before going away and back is late too.
    let (a, b) = (Tab::new(1, "a"), Tab::new(2, "b"));
    let mut c = Commits::default();
    let late = one(a.sync(&mut c));
    assert!(b.sync(&mut c).is_empty());
    assert!(a.sync(&mut c).is_empty(), "the old load still runs");
    c.finish(&late, listed([9]));
    assert!(shown(&c, false).is_empty());
    let fresh = one(a.sync(&mut c));
    c.finish(&fresh, listed([1]));
    assert_eq!(shown(&c, false), ["subject 1"]);
}

#[test]
fn one_commit_is_open_and_one_load_runs() {
    let tab = Tab::new(1, "a");
    let mut c = loaded_list(&tab, [1, 2]);
    c.toggle(&id(1));
    let first = one(tab.sync(&mut c));
    c.toggle(&id(2));
    assert!(tab.sync(&mut c).is_empty(), "two commit loads at once");
    c.finish(&first, changes("m", 1));
    assert_eq!(files(&c), 0, "the files of commit 1 under commit 2");
    let second = one(tab.sync(&mut c));
    c.finish(&second, changes("m", 3));
    assert_eq!(files(&c), 3);
    c.toggle(&id(1));
    assert_eq!(files(&c), 1, "cached");
    assert!(tab.sync(&mut c).is_empty());
    c.toggle(&id(1));
    assert_eq!(files(&c), 0);
}

#[test]
fn the_cache_is_bounded_and_failures_are_not_kept() {
    let mut tab = Tab::new(1, "a");
    let mut c = loaded_list(&tab, 0..20);
    for n in 0..9 {
        open(&mut c, &tab, n, changes("m", 1));
    }
    c.toggle(&id(1));
    assert!(tab.sync(&mut c).is_empty(), "the eight newest are kept");
    c.toggle(&id(0));
    one(tab.sync(&mut c));

    let mut c = loaded_list(&tab, [1]);
    open(&mut c, &tab, 1, Loaded::Changes(Err("fatal: boom".into())));
    assert!(tab.sync(&mut c).is_empty(), "an error loops");
    assert!(notes(&c).iter().any(|n| n.contains("boom")));
    tab.refresh();
    let jobs = tab.sync(&mut c);
    assert_eq!(jobs.len(), 2, "list and the failed commit");
    c.toggle(&id(1));
    c.toggle(&id(1));
    for job in &jobs {
        if matches!(job, Job::Changes { .. }) {
            c.finish(job, changes("m", 2));
        }
    }
    assert_eq!(files(&c), 2);
}

#[test]
fn an_open_commit_that_left_the_list_closes() {
    let mut tab = Tab::new(1, "a");
    let mut c = loaded_list(&tab, [1]);
    open(&mut c, &tab, 1, changes("m", 2));
    tab.refresh();
    let job = one(tab.sync(&mut c));
    c.finish(&job, listed([2]));
    assert_eq!(files(&c), 0);
    tab.refresh();
    let job = one(tab.sync(&mut c));
    c.finish(&job, listed([2, 1]));
    assert_eq!(files(&c), 0);
}

#[test]
fn five_rows_until_all_are_asked_for() {
    let tab = Tab::new(1, "a");
    let c = loaded_list(&tab, 0..50);
    assert_eq!(c.count(), 50);
    assert_eq!(shown(&c, false).len(), 5);
    assert_eq!(shown(&c, true).len(), 50);
}

#[test]
fn texts_from_git_are_one_line_and_bounded() {
    let tab = Tab::new(1, "a");
    let mut c = Commits::default();
    let job = one(tab.sync(&mut c));
    let mut bad = commit(1);
    bad.subject = "a\x1b[31m\nb\u{202e}c".into();
    bad.author = "x\x07y".into();
    let mut empty = commit(2);
    empty.subject = String::new();
    empty.merge = true;
    c.finish(&job, Loaded::List(Ok(vec![bad, empty])));
    let rows: Vec<_> = c
        .lines(false)
        .into_iter()
        .filter_map(|l| match l {
            Line::Commit(row) => Some(row),
            _ => None,
        })
        .collect();
    assert!(!rows[0]
        .subject
        .chars()
        .any(|c| c.is_control() || c == '\u{202e}'));
    assert!(rows[0].tip.contains("x y"));
    assert!(!rows[1].subject.is_empty());
    assert!(rows[1].merge && !rows[0].merge);

    let long = "w".repeat(5000);
    let message = format!("sub\nject\n\n{long}\n{}", "line\r\n".repeat(20));
    open(&mut c, &tab, 1, changes(&message, 105));
    let lines = c.lines(false);
    let body: Vec<&String> = lines
        .iter()
        .filter_map(|l| match l {
            Line::Message(text) => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(body.len(), 8);
    assert!(body.iter().all(|l| l.len() < 1000 && !l.contains("ject")));
    assert_eq!(files(&c), 100);
    assert!(notes(&c).iter().any(|n| n.contains("13")), "lines left out");
    assert!(notes(&c).iter().any(|n| n.contains('5')), "files left out");

    for message in ["", "only a subject", "two\nlines of subject\n\n  \n"] {
        let mut c = loaded_list(&tab, [1]);
        open(&mut c, &tab, 1, changes(message, 0));
        assert!(!c.lines(false).iter().any(|l| matches!(l, Line::Message(_))));
        assert_eq!(notes(&c), ["No changed files"]);
    }
}

#[test]
fn errors_are_redacted_onto_one_line() {
    let tab = Tab::new(1, "a");
    let mut c = Commits::default();
    let job = one(tab.sync(&mut c));
    assert!(!notes(&c).is_empty(), "loading is said");
    let secret = format!("{}{}", "ghp_", "abcdefghijklmnopqrstuvwxyz0123456789");
    c.finish(
        &job,
        Loaded::List(Err(format!("fatal: token={secret}\nmore"))),
    );
    match &c.lines(false)[..] {
        [Line::Note {
            text,
            tip: Some(tip),
        }] => {
            assert!(!text.contains(&secret) && !tip.contains(&secret));
            assert!(!text.contains('\n'));
        }
        _ => panic!("one note with the whole reason"),
    }
}

#[test]
fn any_commit_time_is_shown() {
    let tab = Tab::new(1, "a");
    let now = std::time::UNIX_EPOCH.elapsed().expect("clock").as_secs() as i64;
    let cases = [
        (i64::MIN, None),
        (-1, None),
        (0, None),
        (1, Some("1970-01-01 00:00 UTC")),
        (951_827_696, Some("2000-02-29 12:34 UTC")),
        (1_709_251_199, Some("2024-02-29 23:59 UTC")),
        (now - 120, None),
        (now + 100_000, None),
        (i64::MAX, None),
    ];
    for (time, date) in cases {
        let mut c = Commits::default();
        let job = one(tab.sync(&mut c));
        let mut old = commit(1);
        old.time = time;
        c.finish(&job, Loaded::List(Ok(vec![old])));
        let lines = c.lines(false);
        let [Line::Commit(row)] = &lines[..] else {
            panic!("one row")
        };
        assert!(!row.age.is_empty() || time <= 0);
        if let Some(date) = date {
            assert!(row.tip.contains(date), "{}", row.tip);
        }
        if time <= 0 {
            assert!(!row.tip.contains("UTC"));
        }
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=ann", "-c", "user.email=a@b.c"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {err}");
}

fn run(c: &mut Commits, tab: &Tab) {
    for job in tab.sync(c) {
        let loaded = job.run();
        c.finish(&job, loaded);
    }
}

#[test]
fn real_repositories() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path();
    let mut tab = Tab::new(1, path.to_str().expect("utf-8 path"));
    let mut c = Commits::default();
    run(&mut c, &tab);
    assert_eq!(notes(&c), ["Not a git repository"]);

    git(path, &["init", "-q", "-b", "main"]);
    tab.refresh();
    run(&mut c, &tab);
    assert_eq!(notes(&c), ["No commits yet"]);

    std::fs::write(path.join("a.txt"), "one\n").expect("write");
    git(path, &["add", "a.txt"]);
    git(path, &["commit", "-qm", "root", "-m", "why it is"]);
    git(path, &["checkout", "-qb", "side"]);
    git(
        path,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "--allow-empty-message",
            "-m",
            "",
        ],
    );
    git(path, &["checkout", "-q", "main"]);
    git(path, &["merge", "-q", "--no-ff", "side", "-m", "join"]);
    tab.refresh();
    run(&mut c, &tab);
    let rows: Vec<_> = c
        .lines(false)
        .into_iter()
        .filter_map(|l| match l {
            Line::Commit(row) => Some(row),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 3);
    assert!(rows[0].merge && rows[0].subject == "join");

    let root = rows.iter().find(|r| r.subject == "root").expect("root");
    c.toggle(&root.id);
    run(&mut c, &tab);
    assert_eq!(files(&c), 1);
    assert!(c
        .lines(false)
        .iter()
        .any(|l| matches!(l, Line::Message(t) if t == "why it is")));

    let empty = rows.iter().find(|r| !r.merge && r.subject != "root");
    c.toggle(&empty.expect("empty commit").id);
    run(&mut c, &tab);
    assert_eq!(notes(&c), ["No changed files"]);
}

fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=ann", "-c", "user.email=a@b.c"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {err}");
    String::from_utf8(out.stdout).expect("utf-8")
}

/// The body shown for `id` of the repository at `tab`, read by the real engine.
fn real_body(tab: &Tab, commit_id: &str) -> Vec<String> {
    let mut c = Commits::default();
    let job = one(tab.sync(&mut c));
    let mut fake = commit(1);
    fake.id = commit_id.to_string();
    c.finish(&job, Loaded::List(Ok(vec![fake])));
    c.toggle(commit_id);
    let job = one(tab.sync(&mut c));
    let loaded = job.run();
    c.finish(&job, loaded);
    c.lines(false)
        .into_iter()
        .filter_map(|l| match l {
            Line::Message(text) => Some(text.trim_end().to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_body_is_what_git_calls_the_body() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path();
    git(path, &["init", "-q"]);
    let tree = git_out(path, &["write-tree"]);
    let tab = Tab::new(1, path.to_str().expect("utf-8 path"));
    // The last one is a subject to git, and blank to Unicode.
    let subjects = ["one\ntwo", "\n\n\u{a0}"];
    let separators = [
        "\n",
        "\n\n",
        "\n\n\n\n",
        "\n \n",
        "\n\t\n",
        "\r\n\r\n",
        "\n\u{a0}\n",
        "\n\u{c}\n",
        "\n\u{b}\n",
        "\n\u{3000}\n",
    ];
    let bodies = ["", "  in\nsecond", "a\n\né漢\n\n\n", "x\r\ny"];
    let mut cases = 0;
    let mut bad = Vec::new();
    for subject in subjects {
        for separator in separators {
            for body in bodies {
                let message = format!("{subject}{separator}{body}");
                std::fs::write(path.join("msg"), &message).expect("write");
                let made = git_out(path, &["commit-tree", tree.trim(), "-F", "msg"]);
                let made = made.trim();
                let oracle = git_out(path, &["log", "-1", "--format=%b", made]);
                let mut want: Vec<String> = oracle
                    .split('\n')
                    .map(|l| {
                        let l = l.strip_suffix('\r').unwrap_or(l);
                        l.replace(|c: char| c.is_control(), " ")
                            .trim_end()
                            .to_string()
                    })
                    .collect();
                while want.last().is_some_and(String::is_empty) {
                    want.pop();
                }
                let got = real_body(&tab, made);
                if got != want {
                    bad.push(format!("{message:?}: {got:?}, git {want:?}"));
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 80);
    assert!(
        bad.is_empty(),
        "{} differ: {:#?}",
        bad.len(),
        &bad[..bad.len().min(8)]
    );
}

#[test]
fn every_date_until_2500_is_right() {
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let (mut y, mut m, mut d) = (1970u64, 1u64, 1u64);
    let mut dates = Vec::new();
    let mut commits = Vec::new();
    let mut days = 0i64;
    while y < 2500 {
        let mut c = commit(dates.len());
        c.time = days * 86_400 + 86_399;
        commits.push(c);
        dates.push(format!("{y:04}-{m:02}-{d:02} 23:59 UTC"));
        let feb = if leap(y) { 29 } else { 28 };
        let len = [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m as usize - 1];
        d += 1;
        days += 1;
        if d > len {
            (d, m) = (1, m + 1);
        }
        if m > 12 {
            (m, y) = (1, y + 1);
        }
    }
    let tab = Tab::new(1, "a");
    let mut c = Commits::default();
    let job = one(tab.sync(&mut c));
    c.finish(&job, Loaded::List(Ok(commits)));
    let lines = c.lines(true);
    assert_eq!(lines.len(), dates.len());
    assert!(dates.len() > 190_000);
    for (line, date) in lines.iter().zip(&dates) {
        let Line::Commit(row) = line else {
            panic!("a row")
        };
        assert!(row.tip.ends_with(date), "{} is not {date}", row.tip);
    }
}

#[test]
fn a_long_path_keeps_its_file_name() {
    let tab = Tab::new(1, "a");
    for (depth, part) in [(1, "d/"), (40, "folder/"), (200, "é漢字/"), (900, "x/")] {
        let path = format!("{}the_name.rs", part.repeat(depth));
        let mut c = loaded_list(&tab, [1]);
        let answer = Loaded::Changes(Ok(CommitChanges {
            message: String::new(),
            files: vec![FileDiffStat {
                path: path.clone(),
                insertions: 1,
                deletions: 2,
            }],
            diff: Ok(String::new()),
        }));
        open(&mut c, &tab, 1, answer);
        let lines = c.lines(false);
        let [_, Line::File(file)] = &lines[..] else {
            panic!("one file")
        };
        assert!(file.path.ends_with("the_name.rs"), "depth {depth}");
        assert!(file.path.chars().count() <= 301, "depth {depth}");
        if path.chars().count() <= 300 {
            assert_eq!(file.path, path);
        }
    }
}

#[test]
fn nothing_hidden_is_drawn_anywhere() {
    // Line breaks, and what reorders or hides text.
    let drawn_wrong = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    let all: String = (0..=0xe_007f)
        .filter_map(char::from_u32)
        .filter(|c| drawn_wrong(*c))
        .collect();
    let chars: Vec<char> = all.chars().collect();
    assert!(chars.len() > 200);
    let tab = Tab::new(1, "a");
    for chunk in chars.chunks(40) {
        let text: String = chunk.iter().flat_map(|c| ['a', *c]).collect();
        let mut c = Commits::default();
        let job = one(tab.sync(&mut c));
        let mut hostile = commit(1);
        hostile.subject = text.clone();
        hostile.author = text.clone();
        c.finish(&job, Loaded::List(Ok(vec![hostile])));
        let answer = CommitChanges {
            message: format!("s\n\n{}", text.replace(['\n', '\r'], "")),
            files: vec![FileDiffStat {
                path: text.clone(),
                insertions: 0,
                deletions: 0,
            }],
            diff: Ok(String::new()),
        };
        open(&mut c, &tab, 1, Loaded::Changes(Ok(answer)));
        let mut seen: Vec<String> = Vec::new();
        for line in c.lines(false) {
            match line {
                Line::Commit(row) => seen.extend([row.subject, row.tip.replacen('\n', "", 1)]),
                Line::Message(t) => seen.push(t),
                Line::File(f) => seen.push(f.path),
                Line::Note { text, .. } => seen.push(text),
            }
        }
        let mut failed = loaded_list(&tab, [1]);
        let why = format!("fatal: {text}");
        open(&mut failed, &tab, 1, Loaded::Changes(Err(why)));
        for line in failed.lines(false) {
            if let Line::Note { text, tip } = line {
                seen.push(text);
                // The whole reason may have lines.
                seen.extend(tip.map(|t| t.replace('\n', "")));
            }
        }
        assert!(seen.len() >= 6, "{seen:?}");
        for shown in &seen {
            assert!(!shown.chars().any(drawn_wrong), "{shown:?} from {chunk:?}");
        }
    }
}

/// Random orders of everything that can happen, checked after every step.
#[test]
fn no_order_of_events_shows_another_folder_or_commit() {
    let folder_ids = |dir: &str| if dir == "a" { 0..12 } else { 100..112 };
    let mut steps = 0;
    for seed in 1..=1500u64 {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut random = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let mut tabs = [Tab::new(1, "a"), Tab::new(2, "b"), Tab::new(3, "a")];
        let mut now = 0;
        let mut visible = true;
        let mut running: Vec<Job> = Vec::new();
        let mut c = Commits::default();
        for _ in 0..80 {
            steps += 1;
            match random(6) {
                0 => now = random(3),
                1 => tabs[now].refresh(),
                2 => visible = random(3) != 0,
                3 => c.toggle(&id(
                    folder_ids(if now == 1 { "b" } else { "a" }).start + random(10)
                )),
                _ if !running.is_empty() => {
                    let job = running.remove(random(running.len()));
                    let loaded = match &job {
                        _ if random(5) == 0 => match &job {
                            Job::List { .. } => Loaded::List(Err("fatal: x".into())),
                            Job::Changes { .. } => Loaded::Changes(Err("fatal: y".into())),
                        },
                        Job::List { cwd, .. } => {
                            listed(folder_ids(cwd.to_str().expect("dir")).skip(random(3)))
                        }
                        Job::Changes { id, .. } => Loaded::Changes(Ok(CommitChanges {
                            message: String::new(),
                            files: vec![FileDiffStat {
                                path: id.clone(),
                                insertions: 0,
                                deletions: 0,
                            }],
                            diff: Ok(String::new()),
                        })),
                    };
                    c.finish(&job, loaded);
                }
                _ => {}
            }
            let tab = &tabs[now];
            let started = c.sync(
                Some((tab.ws, tab.dir.as_path())),
                Some((tab.ws, tab.at)),
                visible,
            );
            assert!(
                visible || started.is_empty(),
                "seed {seed}: loads while hidden"
            );
            running.extend(started);
            let lists = running
                .iter()
                .filter(|j| matches!(j, Job::List { .. }))
                .count();
            assert!(
                lists <= 1 && running.len() - lists <= 1,
                "seed {seed}: two loads"
            );
            let own = folder_ids(tab.dir.to_str().expect("dir"));
            let mut open = None;
            for line in c.lines(true) {
                match line {
                    Line::Commit(row) => {
                        let n = usize::from_str_radix(&row.id, 16).expect("id");
                        assert!(own.contains(&n), "seed {seed}: commit of another folder");
                        if row.open {
                            open = Some(row.id);
                        }
                    }
                    Line::File(f) => {
                        assert_eq!(Some(&f.path), open.as_ref(), "seed {seed}: wrong files");
                    }
                    _ => {}
                }
            }
        }
        // Once all is answered, nothing is left loading.
        for _ in 0..5 {
            for job in running.drain(..) {
                let loaded = match &job {
                    Job::List { cwd, .. } => listed(folder_ids(cwd.to_str().expect("dir"))),
                    Job::Changes { .. } => changes("", 1),
                };
                c.finish(&job, loaded);
            }
            running = tabs[now].sync(&mut c);
        }
        assert!(running.is_empty(), "seed {seed}: never settles");
        assert!(
            !notes(&c).iter().any(|n| n.starts_with("Loading")),
            "seed {seed}: stuck loading"
        );
    }
    assert_eq!(steps, 120_000);
}

#[test]
fn a_real_history_is_listed_and_counted_like_git_does() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path();
    git(path, &["init", "-q", "-b", "main"]);
    let body = "1\n2\n3\n4\n5\n6\n7\n8\n";
    std::fs::write(path.join("old name.txt"), body).expect("write");
    git(path, &["add", "-A"]);
    git(path, &["commit", "-qm", "first"]);
    for n in 0..52 {
        git(
            path,
            &["commit", "-q", "--allow-empty", "-m", &format!("c{n}")],
        );
    }
    git(path, &["checkout", "-qb", "side"]);
    std::fs::write(path.join("side é.bin"), [0u8, 1, 2]).expect("write");
    git(path, &["add", "-A"]);
    git(path, &["commit", "-qm", "binary"]);
    git(path, &["checkout", "-q", "main"]);
    git(path, &["mv", "old name.txt", "new name.txt"]);
    git(path, &["commit", "-qm", "rename"]);
    git(path, &["merge", "-q", "--no-ff", "side", "-m", "join"]);

    let tab = Tab::new(1, path.to_str().expect("utf-8 path"));
    let mut c = Commits::default();
    run(&mut c, &tab);
    assert_eq!(c.count(), 50);
    let newest = git_out(path, &["log", "-50", "--format=%s"]);
    assert_eq!(shown(&c, true), newest.lines().collect::<Vec<_>>());

    for (rev, name) in [("HEAD", "side é.bin"), ("HEAD^1", "new name.txt")] {
        let commit_id = git_out(path, &["rev-parse", rev]);
        c.toggle(commit_id.trim());
        run(&mut c, &tab);
        let got: Vec<_> = c
            .lines(false)
            .into_iter()
            .filter_map(|l| match l {
                Line::File(f) => Some((f.path, f.insertions, f.deletions)),
                _ => None,
            })
            .collect();
        assert_eq!(got, [(name.to_string(), 0, 0)], "{rev}");
    }

    let gone = Tab::new(2, path.join("gone").to_str().expect("utf-8 path"));
    run(&mut c, &gone);
    assert_eq!(c.count(), 0);
    assert_eq!(notes(&c).len(), 1);
}
