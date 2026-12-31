//! The branches section, driven without a window.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use arvine::gui::branches::{Branches, Job, Line, Loaded, Question, Row, PREVIEW};
use arvine_mux::branches::Branch;

fn branch(name: &str) -> Branch {
    Branch {
        name: name.into(),
        current: false,
        elsewhere: None,
        upstream: None,
        gone: false,
        ahead: 0,
        behind: 0,
        time: 1_700_000_000,
        subject: "s".into(),
    }
}

fn current(name: &str) -> Branch {
    Branch {
        current: true,
        ..branch(name)
    }
}

fn taken(name: &str, dir: &str) -> Branch {
    Branch {
        elsewhere: Some(dir.into()),
        ..branch(name)
    }
}

struct Tab {
    ws: u64,
    dir: PathBuf,
    at: Instant,
}

impl Tab {
    fn new(ws: u64, dir: impl Into<PathBuf>) -> Self {
        Self {
            ws,
            dir: dir.into(),
            at: Instant::now(),
        }
    }

    fn sync(&self, b: &mut Branches) -> Option<Job> {
        let tab = Some((self.ws, self.dir.as_path()));
        b.sync(tab, Some((self.ws, self.at)), true)
    }
}

fn load(b: &mut Branches, tab: &Tab, list: Vec<Branch>) {
    let job = tab.sync(b).expect("a list load");
    b.finish(&job, Loaded::List(Ok(list)));
}

fn loaded(tab: &Tab, list: Vec<Branch>) -> Branches {
    let mut b = Branches::default();
    load(&mut b, tab, list);
    b
}

fn usual() -> Vec<Branch> {
    vec![
        branch("topic"),
        current("main"),
        taken("other", "/x/wt-other"),
    ]
}

fn rows_of(b: &Branches, expanded: bool) -> Vec<Row> {
    let lines = b.lines(expanded).into_iter();
    lines
        .filter_map(|line| match line {
            Line::Branch(row) => Some(row),
            _ => None,
        })
        .collect()
}

fn names(b: &Branches, expanded: bool) -> Vec<String> {
    rows_of(b, expanded).into_iter().map(|r| r.name).collect()
}

/// The text and tooltip of every line that is no branch.
fn notes(b: &Branches) -> Vec<(String, String)> {
    let lines = b.lines(false).into_iter();
    lines
        .filter_map(|line| match line {
            Line::Note { text, tip } => Some((text, tip.unwrap_or_default())),
            _ => None,
        })
        .collect()
}

fn switching(b: &Branches) -> Vec<String> {
    let rows = rows_of(b, true).into_iter();
    rows.filter(|r| r.switching).map(|r| r.name).collect()
}

fn ask(b: &mut Branches, name: &str) -> Question {
    b.click(name).expect("a question")
}

fn switch(b: &mut Branches, name: &str) -> Job {
    let question = ask(b, name);
    b.answer(question, true).expect("a switch")
}

fn target(job: &Job) -> (&Path, &str) {
    match job {
        Job::Switch { cwd, name } => (cwd, name),
        Job::List { .. } => panic!("not a switch"),
    }
}

fn failed(why: &str) -> Loaded {
    Loaded::Switch(Err(why.into()))
}

#[test]
fn only_a_free_branch_asks() {
    let tab = Tab::new(1, "a");
    for name in ["main", "other", "nothing", ""] {
        let mut b = loaded(&tab, usual());
        assert!(b.click(name).is_none(), "{name}");
    }
    let mut b = loaded(&tab, usual());
    assert_eq!(ask(&mut b, "topic").cwd, Path::new("a"));
    assert!(b.click("topic").is_none(), "a double click asks once");
    // On a detached HEAD no branch is current, so both ask.
    for name in ["one", "two"] {
        let mut b = loaded(&tab, vec![branch("one"), branch("two")]);
        assert!(b.click(name).is_some(), "{name}");
    }
    assert!(Branches::default().click("main").is_none());
}

#[test]
fn cancel_does_nothing_and_yes_switches_the_asked_folder() {
    let (a, other) = (Tab::new(1, "a"), Tab::new(2, "z"));
    let mut b = loaded(&a, usual());
    let question = ask(&mut b, "topic");
    assert!(b.answer(question, false).is_none());
    assert!(switching(&b).is_empty());
    let question = ask(&mut b, "topic");
    load(&mut b, &other, usual());
    let job = b.answer(question, true).expect("a switch");
    assert_eq!(target(&job), (Path::new("a"), "topic"));
    assert!(
        switching(&b).is_empty(),
        "the other folder is not switching"
    );
}

#[test]
fn one_switch_at_a_time() {
    let (a, other) = (Tab::new(1, "a"), Tab::new(2, "z"));
    let list = || vec![current("main"), branch("x"), branch("y")];
    let mut b = loaded(&a, list());
    let job = switch(&mut b, "x");
    assert_eq!(switching(&b), ["x"]);
    for name in ["x", "y", "main"] {
        assert!(b.click(name).is_none(), "{name}");
    }
    load(&mut b, &other, list());
    assert!(b.click("y").is_none());
    assert!(switching(&b).is_empty());
    load(&mut b, &a, list());
    assert_eq!(switching(&b), ["x"]);
    b.finish(&job, Loaded::Switch(Ok(())));
    assert!(switching(&b).is_empty());
    assert!(b.click("y").is_some());
}

#[test]
fn every_try_loads_the_list_again() {
    for result in [Ok(()), Err("error: no".to_string())] {
        let tab = Tab::new(1, "a");
        let mut b = loaded(&tab, usual());
        let job = switch(&mut b, "topic");
        assert!(tab.sync(&mut b).is_none());
        b.finish(&job, Loaded::Switch(result));
        load(&mut b, &tab, vec![current("topic"), branch("main")]);
        assert_eq!(names(&b, false), ["topic", "main"]);
        assert!(tab.sync(&mut b).is_none());
    }
}

#[test]
fn a_list_started_before_the_switch_ended_is_dropped() {
    let mut tab = Tab::new(1, "a");
    let mut b = loaded(&tab, usual());
    let job = switch(&mut b, "topic");
    tab.at += Duration::from_secs(30);
    let early = tab.sync(&mut b).expect("a reload");
    b.finish(&job, Loaded::Switch(Ok(())));
    b.finish(&early, Loaded::List(Ok(vec![current("stale")])));
    assert!(!names(&b, true).contains(&"stale".to_string()));
    assert!(tab.sync(&mut b).is_some());
}

#[test]
fn the_error_stays_until_the_next_try_or_another_folder() {
    let (a, other) = (Tab::new(1, "a"), Tab::new(2, "z"));
    let secret = format!("{}{}", "ghp_", "abcdefghijklmnopqrstuvwxyz0123456789");
    let why = format!("error: \u{202e}token={secret}\nsecond line");
    let mut b = loaded(&a, usual());
    let job = switch(&mut b, "topic");
    b.finish(&job, failed(&why));
    let shown = notes(&b);
    assert_eq!(shown.len(), 1);
    let (text, tip) = &shown[0];
    assert!(text.starts_with("error:") && !text.contains('\n'));
    assert!(tip.contains("second line"));
    for part in [text, tip] {
        assert!(!part.contains(&secret) && !part.contains('\u{202e}'));
    }
    assert!(matches!(b.lines(false).first(), Some(Line::Note { .. })));
    // A reload and a cancelled question keep it.
    load(&mut b, &a, usual());
    let question = ask(&mut b, "topic");
    assert!(b.answer(question, false).is_none());
    assert_eq!(notes(&b).len(), 1);
    let job = switch(&mut b, "topic");
    assert!(notes(&b).is_empty(), "the next try clears it");
    b.finish(&job, failed("error: again"));
    load(&mut b, &other, usual());
    assert!(notes(&b).is_empty());
    load(&mut b, &a, usual());
    assert!(notes(&b).is_empty(), "another folder cleared it for good");
    // A failure for a folder that is not shown is dropped.
    let job = switch(&mut b, "topic");
    load(&mut b, &other, usual());
    b.finish(&job, failed("error: late"));
    assert!(notes(&b).is_empty());
}

#[test]
fn loads_only_when_visible_once_per_signal_and_for_this_folder() {
    let mut tab = Tab::new(1, "a");
    let mut b = Branches::default();
    let signal = Some((1, tab.at));
    assert!(b.sync(Some((1, Path::new("a"))), signal, false).is_none());
    assert!(b.sync(None, None, true).is_none());
    assert_eq!(notes(&b).len(), 1, "no open tab");
    let first = tab.sync(&mut b).expect("a load");
    assert_eq!(notes(&b).len(), 1, "loading");
    tab.at += Duration::from_secs(30);
    assert!(tab.sync(&mut b).is_none(), "one at a time");
    b.finish(&first, Loaded::List(Ok(usual())));
    assert!(tab.sync(&mut b).is_some(), "the newer signal");

    for other in [Tab::new(1, "z"), Tab::new(2, "a")] {
        let mut b = Branches::default();
        let old = Tab::new(1, "a").sync(&mut b).expect("a load");
        assert!(other.sync(&mut b).is_none());
        b.finish(&old, Loaded::List(Ok(usual())));
        assert!(names(&b, true).is_empty());
        assert_eq!(b.count(), 0);
        assert!(other.sync(&mut b).is_some());
    }
}

#[test]
fn empty_and_broken_folders_give_a_note() {
    let tab = Tab::new(1, "a");
    let empty = loaded(&tab, Vec::new());
    assert_eq!(notes(&empty).len(), 1);
    assert_eq!(empty.count(), 0);
    for why in ["fatal: not a git repository", "fatal: boom\nmore"] {
        let mut b = Branches::default();
        let job = tab.sync(&mut b).expect("a load");
        b.finish(&job, Loaded::List(Err(why.into())));
        let shown = notes(&b);
        assert_eq!(shown.len(), 1, "{why}");
        assert!(!shown[0].0.contains('\n'));
        assert!(names(&b, true).is_empty());
    }
}

#[test]
fn a_row_tells_what_git_knows() {
    let tab = Tab::new(1, "a");
    let tracked = |name: &str, ahead, behind| Branch {
        ahead,
        behind,
        ..branch(name)
    };
    let at = |name: &str, time| Branch {
        time,
        ..branch(name)
    };
    let gone = Branch {
        gone: true,
        ..branch("gone")
    };
    let b = loaded(
        &tab,
        vec![
            tracked("both", 2, 1),
            tracked("ahead", 3, 0),
            tracked("behind", 0, 4),
            gone,
            taken("away", "/x/wt-away"),
            at("unknown", 0),
            at("negative", -5),
            at("future", i64::MAX),
            current("main"),
        ],
    );
    let rows = rows_of(&b, true);
    let row = |name: &str| rows.iter().find(|r| r.name == name).expect("a row");
    assert_eq!(rows[0].name, "main", "the current branch stands first");
    assert_eq!(rows[1].name, "both");
    assert_eq!(rows[2].name, "ahead");
    assert!(row("main").current && !row("both").current);
    for (name, track) in [
        ("both", "↑2 ↓1"),
        ("ahead", "↑3"),
        ("behind", "↓4"),
        ("main", ""),
    ] {
        assert_eq!(row(name).track, track, "{name}");
    }
    assert!(row("gone").gone && !row("both").gone);
    assert_eq!(row("away").elsewhere.as_deref(), Some("wt-away"));
    assert!(row("away")
        .why
        .as_deref()
        .is_some_and(|w| w.contains("wt-away")));
    assert!(row("both").elsewhere.is_none() && row("both").why.is_none());
    assert!(row("unknown").age.is_empty() && row("negative").age.is_empty());
    assert_eq!(row("future").age, "Just now");
    assert!(row("both").age.ends_with("ago"));
}

#[test]
fn texts_from_git_are_one_bounded_line_with_nothing_hidden() {
    let tab = Tab::new(1, "a");
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{e0000}'..='\u{e007f}')
    };
    let long = "n".repeat(5000);
    for bad in [
        "a\x1b[31m\nb\u{202e}c",
        "x\u{200b}\u{e0041}y",
        long.as_str(),
    ] {
        let mut b = loaded(&tab, vec![taken("t", &format!("/x/{bad}")), branch(bad)]);
        for row in rows_of(&b, true) {
            let texts = [Some(row.label), row.elsewhere, row.why];
            for text in texts.into_iter().flatten() {
                assert!(!text.chars().any(hidden), "{text:?}");
                assert!(text.chars().count() < 1000);
            }
        }
        let question = ask(&mut b, bad);
        assert!(!question.label.chars().any(hidden));
        let job = b.answer(question, true).expect("a switch");
        assert_eq!(target(&job).1, bad, "git gets the name as it is");
    }
}

#[test]
fn five_rows_until_all_are_asked_for() {
    let tab = Tab::new(1, "a");
    assert_eq!(PREVIEW, 5);
    for n in [0, 5, 6, 200] {
        // The current branch is last in git's order.
        let mut list: Vec<Branch> = (1..n).map(|i| branch(&format!("b{i}"))).collect();
        list.extend((n > 0).then(|| current("main")));
        let b = loaded(&tab, list);
        assert_eq!(b.count(), n);
        assert_eq!(names(&b, false).len(), n.min(5));
        assert_eq!(names(&b, true).len(), n);
        let first = (n > 0).then(|| "main".to_string());
        assert_eq!(names(&b, false).first().cloned(), first);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir);
    command.args(["-c", "user.name=t", "-c", "user.email=t@t"]);
    command.args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"]);
    let out = command.args(args).output().expect("git runs");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn run(b: &mut Branches, job: &Job) {
    let done = job.run();
    b.finish(job, done);
}

#[test]
fn a_real_repository() {
    let root = tempfile::tempdir().expect("a folder");
    let dir = root.path().join("repo");
    std::fs::create_dir(&dir).expect("a folder");
    let file = dir.join("f");
    let write = |text: &str| std::fs::write(&file, text).expect("written");
    git(&dir, &["init", "-q", "-b", "main"]);
    write("one");
    git(&dir, &["add", "f"]);
    git(&dir, &["commit", "-qm", "one"]);
    git(&dir, &["switch", "-qc", "changed"]);
    write("two");
    git(&dir, &["commit", "-qam", "two"]);
    git(&dir, &["switch", "-q", "main"]);
    git(&dir, &["branch", "plain"]);
    git(&dir, &["worktree", "add", "-q", "../away", "-b", "away"]);
    let head = || {
        git(&dir, &["symbolic-ref", "--short", "HEAD"])
            .trim()
            .to_string()
    };
    let branches = || git(&dir, &["for-each-ref", "--format=%(refname)"]);
    let before = branches();

    let mut tab = Tab::new(1, dir.clone());
    let mut b = Branches::default();
    let reload = |b: &mut Branches, tab: &Tab| {
        let job = tab.sync(b).expect("a load");
        run(b, &job);
    };
    reload(&mut b, &tab);
    assert_eq!(b.count(), 4);
    assert!(b.click("away").is_none());

    write("mine");
    let job = switch(&mut b, "changed");
    run(&mut b, &job);
    assert_eq!(head(), "main");
    assert_eq!(std::fs::read_to_string(&file).expect("read"), "mine");
    assert_eq!(notes(&b).len(), 1, "git's refusal is shown");

    let job = switch(&mut b, "plain");
    run(&mut b, &job);
    assert_eq!(head(), "plain");
    assert_eq!(std::fs::read_to_string(&file).expect("read"), "mine");
    assert!(notes(&b).is_empty());
    tab.at += Duration::from_secs(1);
    reload(&mut b, &tab);
    assert_eq!(names(&b, false)[0], "plain");
    assert_eq!(branches(), before, "nothing is created or deleted");
    assert!(git(&dir, &["stash", "list"]).is_empty());
}

#[test]
fn ordinary_names_are_shown_as_they_are() {
    let tab = Tab::new(1, "a");
    let all = [
        "main",
        "feat/token-refresh",
        "fix/password-reset",
        "chore/secret-scan",
        "feat/api-key-rotation",
        "dependabot/npm_and_yarn/lodash-4.17.21",
        "release/v1.2.3+build.7",
        "fix/authorization-bearer",
        "revert-9f1c2d3e4a5b6c7d8e9f0a1b2c3d4e5f6a7b8c9d",
        "ghp_cleanup",
        "user@host",
        "läuft/ünï-日本",
        "feature/JIRA-1234_add-OAuth2-login-for-the-admin-dashboard-page",
    ];
    for name in all {
        let b = loaded(&tab, vec![branch(name)]);
        assert_eq!(rows_of(&b, true)[0].label, name, "{name}");
    }
}

#[test]
fn every_kind_of_row_in_every_state() {
    let tab = Tab::new(1, "a");
    let mut cases = 0;
    for is_current in [false, true] {
        for is_taken in [false, true] {
            for (gone, ahead) in [(false, 0), (true, 0), (false, 7)] {
                for state in ["free", "asked", "switching"] {
                    let subject = Branch {
                        current: is_current,
                        elsewhere: is_taken.then(|| PathBuf::from("/x/w")),
                        gone,
                        ahead,
                        ..branch("subject")
                    };
                    let mut b = loaded(&tab, vec![subject, branch("spare")]);
                    let asked = (state != "free").then(|| ask(&mut b, "spare"));
                    if state == "switching" {
                        let question = asked.expect("a question");
                        assert!(b.answer(question, true).is_some());
                    }
                    let asks = b.click("subject").is_some();
                    let free = state == "free" && !is_current && !is_taken;
                    assert_eq!(asks, free, "{is_current} {is_taken} {gone} {ahead} {state}");
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 36);
}

/// Two folders, lists and switches that end at any time, in every order.
struct World {
    b: Branches,
    a: Tab,
    z: Tab,
    /// The folder shown.
    at_z: bool,
    list: Option<(Job, String)>,
    question: Option<Question>,
    switch: Option<Job>,
    done: usize,
    loads: usize,
}

impl World {
    fn new() -> Self {
        Self {
            b: Branches::default(),
            a: Tab::new(1, "a"),
            z: Tab::new(2, "z"),
            at_z: false,
            list: None,
            question: None,
            switch: None,
            done: 0,
            loads: 0,
        }
    }

    fn folder(&self) -> &'static str {
        if self.at_z {
            "z"
        } else {
            "a"
        }
    }

    fn sync(&mut self) {
        let tab = if self.at_z { &self.z } else { &self.a };
        if let Some(job) = tab.sync(&mut self.b) {
            assert!(self.list.is_none(), "two list loads at once");
            self.loads += 1;
            let made = format!("{}-g{}-{}", self.folder(), self.done, self.loads);
            self.list = Some((job, made));
        }
    }

    fn finish_list(&mut self) {
        let Some((job, made)) = self.list.take() else {
            return;
        };
        let f = &made[..1];
        let list = vec![
            current(&format!("{f}-main")),
            branch(&format!("{f}-x")),
            branch(&made),
        ];
        self.b.finish(&job, Loaded::List(Ok(list)));
        if !made.starts_with(&format!("{f}-g{}-", self.done)) {
            assert!(!names(&self.b, true).contains(&made), "a stale list");
        }
    }

    fn finish_switch(&mut self, ok: bool) {
        let Some(job) = self.switch.take() else {
            return;
        };
        let why = format!("error: {}", target(&job).0.display());
        let result = if ok { Ok(()) } else { Err(why) };
        self.b.finish(&job, Loaded::Switch(result));
        self.done += 1;
    }

    fn step(&mut self, action: usize) {
        match action {
            0 | 1 => {
                self.at_z = action == 1;
                self.sync();
            }
            2 => {
                self.a.at += Duration::from_secs(30);
                self.z.at += Duration::from_secs(30);
                self.sync();
            }
            3 => self.finish_list(),
            4 => {
                let name = format!("{}-x", self.folder());
                if let Some(question) = self.b.click(&name) {
                    assert!(self.question.is_none() && self.switch.is_none());
                    assert_eq!(question.cwd, Path::new(self.folder()));
                    self.question = Some(question);
                }
            }
            5 | 6 => {
                let Some(question) = self.question.take() else {
                    return;
                };
                let asked = question.cwd.clone();
                let job = self.b.answer(question, action == 5);
                assert_eq!(job.is_some(), action == 5);
                if let Some(job) = job {
                    assert_eq!(target(&job).0, asked);
                    self.switch = Some(job);
                }
            }
            _ => self.finish_switch(action == 7),
        }
        self.check();
    }

    fn check(&self) {
        let folder = self.folder();
        // The view syncs on every frame; before it, the old folder is still held.
        for name in names(&self.b, true) {
            assert!(name.starts_with(folder), "{name} shown in {folder}");
        }
        for (text, _) in notes(&self.b) {
            if text.starts_with("error:") {
                assert_eq!(text, format!("error: {folder}"));
            }
        }
        assert!(switching(&self.b).len() <= usize::from(self.switch.is_some()));
    }

    /// With all loads ended, the list shown is one made after the last switch.
    fn settle(&mut self) {
        for _ in 0..3 {
            self.finish_list();
            self.sync();
        }
        let made = format!("{}-g", self.folder());
        let shown = names(&self.b, true);
        assert!(shown.iter().any(|n| n.starts_with(&made)), "no list");
        if self.switch.is_none() {
            let fresh = format!("{made}{}-", self.done);
            let new = shown.iter().any(|n| n.starts_with(&fresh));
            assert!(new, "{shown:?} is older than {fresh}");
        }
    }
}

#[test]
fn any_order_of_loads_answers_and_tabs() {
    const ACTIONS: usize = 9;
    const STEPS: u32 = 4;
    let mut run = 0;
    // From a loaded list, from a question on screen and from a running switch.
    for start in [&[0, 3][..], &[0, 3, 4], &[0, 3, 4, 5]] {
        for code in 0..ACTIONS.pow(STEPS) {
            let mut world = World::new();
            for &action in start {
                world.step(action);
            }
            let path: Vec<usize> = (0..STEPS)
                .map(|n| code / ACTIONS.pow(n) % ACTIONS)
                .collect();
            for &action in &path {
                world.step(action);
            }
            // A switch that ends last must also lead to a new list.
            world.settle();
            world.finish_switch(true);
            world.settle();
            run += 1;
        }
    }
    assert_eq!(run, 3 * 6_561);
}

/// A repository on `main` with one commit and a second branch.
fn repo(dir: &Path, other: &str) {
    std::fs::create_dir_all(dir).expect("a folder");
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("f"), "one").expect("written");
    git(dir, &["add", "f"]);
    git(dir, &["commit", "-qm", "one"]);
    git(dir, &["branch", other]);
}

fn real(dir: &Path) -> (Tab, Branches) {
    let tab = Tab::new(1, dir);
    let mut b = Branches::default();
    let job = tab.sync(&mut b).expect("a load");
    run(&mut b, &job);
    (tab, b)
}

#[test]
fn unusual_real_repositories() {
    let root = tempfile::tempdir().expect("a folder");
    let dir = root.path().join("r\u{e9} po");
    let odd = "\u{fc}/a\u{202e}b;&'x";
    repo(&dir, odd);

    // A folder inside the repository, and a name that needs care.
    std::fs::create_dir(dir.join("sub")).expect("a folder");
    let (_, mut b) = real(&dir.join("sub"));
    assert_eq!(b.count(), 2);
    assert!(rows_of(&b, true)[1].label.contains("U+202E"));
    let job = switch(&mut b, odd);
    run(&mut b, &job);
    assert!(notes(&b).is_empty(), "{:?}", notes(&b));
    assert_eq!(git(&dir, &["symbolic-ref", "--short", "HEAD"]).trim(), odd);

    // Detached: no row is current and both ask.
    git(&dir, &["switch", "-q", "--detach"]);
    let (_, b) = real(&dir);
    assert!(rows_of(&b, true).iter().all(|r| !r.current));
    for row in rows_of(&b, true) {
        let (_, mut b) = real(&dir);
        assert!(b.click(&row.name).is_some(), "{}", row.label);
    }

    // Seen from another worktree, main belongs to the first folder.
    git(&dir, &["switch", "-q", "main"]);
    git(
        &dir,
        &["worktree", "add", "-q", "../second", "-b", "second"],
    );
    let (_, mut b) = real(&root.path().join("second"));
    assert_eq!(rows_of(&b, true)[0].name, "second");
    let main = rows_of(&b, true).into_iter().find(|r| r.name == "main");
    let main = main.expect("main is listed");
    assert_eq!(main.elsewhere.as_deref(), Some("r\u{e9} po"));
    assert!(b.click("main").is_none());

    // A branch that is gone by the time of the answer: an error, and no switch.
    let (_, mut b) = real(&dir);
    let question = ask(&mut b, odd);
    git(&dir, &["branch", "-qD", odd]);
    let job = b.answer(question, true).expect("a switch");
    run(&mut b, &job);
    assert_eq!(notes(&b).len(), 1);
    assert_eq!(
        git(&dir, &["symbolic-ref", "--short", "HEAD"]).trim(),
        "main"
    );

    // No commits yet, and no repository at all.
    let unborn = root.path().join("unborn");
    std::fs::create_dir(&unborn).expect("a folder");
    git(&unborn, &["init", "-q"]);
    let plain = root.path().join("plain");
    std::fs::create_dir(&plain).expect("a folder");
    for dir in [unborn, plain] {
        let (_, b) = real(&dir);
        assert_eq!(b.count(), 0);
        assert_eq!(notes(&b).len(), 1);
    }
}
