//! `arvine events`: the lines for two looks at the workspaces, the loop and the words.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arvine::cli::{parse_args, run_ipc_command, Command};
use arvine::events::{changes, follow};
use arvine_feed::redact;
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcServer};
use arvine_mux::workspace::{Workspace, WorkspaceManager};
use serde_json::{json, Value};

const LAUNCH: &str = "LAUNCHMARKER";

/// The visible fields of every pane, by pane id.
type Visible = BTreeMap<u64, Value>;
/// What one question to the app answers.
type Answer = Result<Vec<Workspace>, String>;

/// A fake key, built from pieces so that the source holds no key-shaped text.
fn secret_key() -> String {
    ["sk-", "ant-api03-Zq8vT1mWc4Rk7Ys2Lp9Xd6Hn3Bf5Gj0Aa"].concat()
}

fn pane(id: u64, edit: Value) -> Value {
    let mut p = json!({
        "id": id, "title": "sh", "cwd": "/w", "agent": null, "notification": null,
        "listening_ports": [], "alive": true,
        "launch": {"program": LAUNCH, "args": [LAUNCH], "env": {LAUNCH: LAUNCH}},
    });
    for (k, v) in edit.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

/// Tabs as (tab id, panes); read back the way the client reads an answer.
fn tabs(list: &[(u64, Vec<Value>)]) -> Vec<Workspace> {
    let list: Vec<Value> = list
        .iter()
        .map(|(id, panes)| {
            let map: serde_json::Map<String, Value> = panes
                .iter()
                .map(|p| (p["id"].to_string(), p.clone()))
                .collect();
            json!({"id": id, "name": "tab", "cwd": "/w", "worktree_branch": null,
                "active_pane": 1, "layout": {"Leaf": 1}, "panes": map, "git": null})
        })
        .collect();
    serde_json::from_value(Value::Array(list)).unwrap()
}

fn one(panes: Vec<Value>) -> Vec<Workspace> {
    tabs(&[(1, panes)])
}

fn note(kind: &str, body: &str) -> Value {
    json!({"title": "t", "body": body, "kind": kind})
}

fn ev(event: &str, pane: u64, workspace: u64, mut fields: Value) -> Value {
    fields["event"] = json!(event);
    fields["pane"] = json!(pane);
    fields["workspace"] = json!(workspace);
    fields
}

fn open(pane: u64) -> Value {
    let fields = json!({"title": "sh", "agent": null, "cwd": "/w",
        "notification": null, "alive": true});
    ev("open", pane, 1, fields)
}

#[test]
fn each_change_gives_its_line_in_a_fixed_order() {
    let base = || pane(1, json!({}));
    let with = |edit: Value| one(vec![pane(1, edit)]);
    let n = note("needs-input", "approve?");
    let noted = || with(json!({"notification": n}));
    let change = |event: &str, fields: Value| vec![ev(event, 1, 1, fields)];
    let table = vec![
        (vec![], one(vec![base()]), vec![open(1)]),
        (one(vec![base()]), vec![], change("closed", json!({}))),
        (one(vec![base()]), one(vec![base()]), vec![]),
        (vec![], vec![], vec![]),
        (
            one(vec![base()]),
            with(json!({"title": "vim"})),
            change("title", json!({"title": "vim"})),
        ),
        (
            one(vec![base()]),
            with(json!({"agent": "claude"})),
            change("agent", json!({"agent": "claude"})),
        ),
        (
            with(json!({"agent": "codex"})),
            one(vec![base()]),
            change("agent", json!({"agent": null})),
        ),
        (
            one(vec![base()]),
            with(json!({"cwd": "/w/a"})),
            change("folder", json!({"cwd": "/w/a"})),
        ),
        (
            one(vec![base()]),
            noted(),
            change("notice", json!({"notification": n})),
        ),
        (
            noted(),
            with(json!({"notification": note("finished", "done")})),
            change("notice", json!({"notification": note("finished", "done")})),
        ),
        (
            noted(),
            one(vec![base()]),
            change("notice_cleared", json!({"notification": null})),
        ),
        (
            one(vec![base()]),
            with(json!({"alive": false})),
            change("exited", json!({"alive": false})),
        ),
        (
            with(json!({"alive": false})),
            one(vec![base()]),
            change("started", json!({"alive": true})),
        ),
        (
            one(vec![base()]),
            tabs(&[(7, vec![base()])]),
            vec![ev("moved", 1, 7, json!({}))],
        ),
        // Ports, launch data and a secret that only turns into another are not visible.
        (
            with(json!({"title": format!("run {}", secret_key())})),
            with(
                json!({"title": format!("run {}xyz", secret_key()), "listening_ports": [80],
                "launch": null}),
            ),
            vec![],
        ),
        // Closed panes first, then the others by id over all tabs, one pane's lines together.
        (
            tabs(&[(
                1,
                vec![pane(2, json!({})), pane(5, json!({})), pane(9, json!({}))],
            )]),
            tabs(&[
                (1, vec![pane(5, json!({"title": "x"})), pane(6, json!({}))]),
                (
                    3,
                    vec![pane(
                        2,
                        json!({"title": "y", "agent": "agy", "cwd": "/z",
                        "notification": n, "alive": false}),
                    )],
                ),
            ]),
            vec![
                ev("closed", 9, 1, json!({})),
                ev("moved", 2, 3, json!({})),
                ev("title", 2, 3, json!({"title": "y"})),
                ev("agent", 2, 3, json!({"agent": "agy"})),
                ev("folder", 2, 3, json!({"cwd": "/z"})),
                ev("notice", 2, 3, json!({"notification": n})),
                ev("exited", 2, 3, json!({"alive": false})),
                ev("title", 5, 1, json!({"title": "x"})),
                open(6),
            ],
        ),
    ];
    for (i, (before, after, want)) in table.into_iter().enumerate() {
        assert_eq!(changes(&before, &after, None), want, "row {i}");
    }
}

fn visible(list: &[Workspace]) -> Visible {
    let mut out = Visible::new();
    for ws in list {
        for p in ws.panes.values() {
            let notice = p.notification.as_ref().map(|n| {
                json!({"title": n.title.as_deref().map(redact), "body": redact(&n.body),
                    "kind": n.kind})
            });
            out.insert(
                p.id,
                json!({"workspace": ws.id, "title": redact(&p.title), "agent": p.agent,
                    "cwd": redact(&p.cwd.to_string_lossy()), "notification": notice,
                    "alive": p.alive}),
            );
        }
    }
    out
}

fn replay(state: &mut Visible, lines: &[Value]) {
    for line in lines {
        let mut fields = line.as_object().unwrap().clone();
        let id = fields.remove("pane").unwrap().as_u64().unwrap();
        let event = fields.remove("event").unwrap();
        if event == "closed" {
            assert!(state.remove(&id).is_some(), "{line}");
            continue;
        }
        assert_eq!(event == "open", !state.contains_key(&id), "{line}");
        let seen = state.entry(id).or_insert_with(|| json!({}));
        for (k, v) in fields {
            seen[k] = v;
        }
    }
}

fn samples() -> Vec<Vec<Workspace>> {
    let secret = format!("key {}", secret_key());
    let full = json!({"title": secret, "cwd": format!("/w/{}", secret_key()), "agent": "claude",
        "notification": {"title": secret, "body": secret, "kind": "finished"}, "alive": false});
    vec![
        vec![],
        one(vec![pane(1, json!({}))]),
        one(vec![pane(1, full.clone()), pane(2, json!({}))]),
        tabs(&[
            (1, vec![pane(2, full)]),
            (2, vec![pane(1, json!({"title": "b"}))]),
        ]),
        tabs(&[(
            4,
            vec![pane(
                3,
                json!({"notification": note("finished", "auth.json")}),
            )],
        )]),
        one(vec![pane(
            1,
            json!({"cwd": "/h/.credentials.json", "alive": false}),
        )]),
    ]
}

#[test]
fn lines_turn_one_look_into_the_other_without_launch_data_or_secrets() {
    for (i, before) in samples().iter().enumerate() {
        for (j, after) in samples().iter().enumerate() {
            let lines = changes(before, after, None);
            let text = Value::Array(lines.clone()).to_string();
            for never in [&secret_key(), LAUNCH, "auth.json", ".credentials.json"] {
                assert!(!text.contains(never), "{i} {j}: {text}");
            }
            let mut state = visible(before);
            replay(&mut state, &lines);
            assert_eq!(state, visible(after), "{i} {j}");
            assert_eq!(
                lines.is_empty(),
                visible(before) == visible(after),
                "{i} {j}"
            );
        }
    }
}

#[test]
fn one_pane_is_the_only_one_reported_also_after_a_move() {
    let before = one(vec![pane(1, json!({})), pane(2, json!({}))]);
    let after = tabs(&[(5, vec![pane(1, json!({"title": "a"})), pane(2, json!({}))])]);
    assert_eq!(
        changes(&before, &after, Some(2)),
        vec![ev("moved", 2, 5, json!({}))]
    );
    assert_eq!(changes(&[], &before, Some(2)), vec![open(2)]);
    assert_eq!(changes(&[], &before, Some(3)), Vec::<Value>::new());
}

/// Keeps what was written and flushed; fails a write or a flush when told to.
#[derive(Clone, Default)]
struct Pipe {
    pending: Rc<RefCell<Vec<u8>>>,
    flushed: Rc<RefCell<Vec<u8>>>,
    flushes: Rc<Cell<usize>>,
    write_fails: Option<ErrorKind>,
    flush_fails: Option<ErrorKind>,
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(kind) = self.write_fails {
            return Err(kind.into());
        }
        self.pending.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(kind) = self.flush_fails {
            return Err(kind.into());
        }
        let mut pending = self.pending.borrow_mut();
        // One flush for every line.
        assert!(pending.iter().filter(|b| **b == b'\n').count() <= 1);
        self.flushed.borrow_mut().append(&mut pending);
        self.flushes.set(self.flushes.get() + 1);
        Ok(())
    }
}

/// Runs the loop over scripted answers; returns its end, the flushed lines and the pauses.
async fn run_loop(
    only: Option<u64>,
    answers: Vec<Answer>,
    mut pipe: Pipe,
) -> (Result<(), String>, Vec<Value>, Vec<Duration>) {
    let mut answers = VecDeque::from(answers);
    let pauses = RefCell::new(Vec::new());
    let flushed = pipe.flushed.clone();
    let end = follow(
        only,
        || std::future::ready(answers.pop_front().expect("asked past the script")),
        |d| {
            pauses.borrow_mut().push(d);
            std::future::ready(())
        },
        &mut pipe,
    )
    .await;
    assert!(answers.is_empty(), "stopped early: {answers:?}");
    let text = String::from_utf8(flushed.take()).unwrap();
    let lines = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    (end, lines, pauses.into_inner())
}

#[tokio::test]
async fn the_loop_prints_changes_and_ends_on_two_failed_reads_in_a_row() {
    let first = || Ok(one(vec![pane(1, json!({}))]));
    let gone = || -> Answer { Err("gone".to_string()) };
    let renamed = Ok(one(vec![pane(1, json!({"title": "x"}))]));
    let answers = vec![
        gone(),
        first(),
        first(),
        gone(),
        renamed,
        gone(),
        Ok(vec![]),
        gone(),
        gone(),
    ];
    let (end, lines, pauses) = run_loop(None, answers, Pipe::default()).await;
    assert_eq!(end, Err("gone".to_string()));
    let want = vec![
        open(1),
        ev("title", 1, 1, json!({"title": "x"})),
        ev("closed", 1, 1, json!({})),
    ];
    assert_eq!(lines, want);
    assert_eq!(pauses, vec![Duration::from_millis(250); 8]);
}

#[tokio::test]
async fn with_a_pane_the_loop_ends_after_closed_and_refuses_an_unknown_id() {
    let two = || Ok(one(vec![pane(1, json!({})), pane(2, json!({}))]));
    let answers = vec![two(), Ok(one(vec![pane(1, json!({}))]))];
    let (end, lines, _) = run_loop(Some(2), answers, Pipe::default()).await;
    assert_eq!(end, Ok(()));
    assert_eq!(lines, vec![open(2), ev("closed", 2, 1, json!({}))]);

    let pipe = Pipe::default();
    let (end, lines, _) = run_loop(Some(9), vec![two()], pipe).await;
    assert_eq!(end, Err("pane 9 not found".to_string()));
    assert!(lines.is_empty());

    let answers = vec![Err("down".to_string()), Err("down".to_string())];
    let (end, lines, _) = run_loop(Some(2), answers, Pipe::default()).await;
    assert_eq!(end, Err("down".to_string()));
    assert!(lines.is_empty());
}

#[tokio::test]
async fn a_closed_reader_ends_quietly_and_another_write_error_does_not() {
    for (kind, quiet) in [(ErrorKind::BrokenPipe, true), (ErrorKind::Other, false)] {
        for on_flush in [false, true] {
            let mut pipe = Pipe::default();
            if on_flush {
                pipe.flush_fails = Some(kind);
            } else {
                pipe.write_fails = Some(kind);
            }
            let answers = vec![Ok(one(vec![pane(1, json!({}))]))];
            let (end, _, _) = run_loop(None, answers, pipe).await;
            assert_eq!(end.is_ok(), quiet, "{kind:?} {on_flush}: {end:?}");
        }
    }
}

#[test]
fn the_words_are_read_or_refused() {
    let parse =
        |words: &[&str]| parse_args(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>());
    assert_eq!(parse(&["events"]), Ok(Command::Events { pane: None }));
    assert_eq!(
        parse(&["events", "--pane", "3"]),
        Ok(Command::Events { pane: Some(3) })
    );
    for bad in [
        &["events", "3"][..],
        &["events", "--pane"],
        &["events", "--pane", "x"],
        &["events", "--pane", "-1"],
        &["events", "--pane", "1", "--pane", "2"],
        &["events", "--pane", "1", "x"],
        &["events", "--json"],
    ] {
        let usage = parse(bad).unwrap_err();
        assert!(usage.contains("arvine events"), "{bad:?}: {usage}");
    }
}

#[tokio::test]
async fn over_the_app_it_refuses_an_unknown_pane_and_needs_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let events = Command::Events { pane: Some(999) };
    assert!(run_ipc_command(dir.path(), &events).await.is_err());

    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let server = IpcServer::start(dir.path(), mgr).await.unwrap();
    let err = run_ipc_command(dir.path(), &events).await.unwrap_err();
    assert_eq!(err, "pane 999 not found");
    server.shutdown();
}

// Attack: many inputs, rules that always hold, and the real program.

/// A repeatable stream of choices.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % sides
    }

    fn pick(&mut self, from: &[Value]) -> Value {
        from[self.roll(from.len() as u64) as usize].clone()
    }
}

fn secrets() -> Vec<String> {
    vec![
        secret_key(),
        ["gh", "p_16C7e42F292c6912E7710c838347Ae178B4a"].concat(),
        "API_KEY=hunter2hunter2hunter2".to_string(),
        "Authorization: Bearer abcdef0123456789abcdef0123456789".to_string(),
        "https://bob:s3cretpassw0rd@example.com/x".to_string(),
        [
            "-----BEGIN PRIV",
            "ATE KEY-----\r\nMIIEvQIBADAN\r\n-----END PRIV",
            "ATE KEY-----",
        ]
        .concat(),
    ]
}

/// Texts with line breaks, other scripts, nothing at all, a huge one and secrets.
fn texts() -> Vec<Value> {
    let mut all: Vec<Value> = vec![
        json!(""),
        json!("sh"),
        json!("a\nb\r\nc\t\u{1b}[31m"),
        json!("Ünïcode 漢字 \u{2028} \u{1F980}"),
        json!("\"quoted\" {\"event\":\"closed\"}"),
        json!("C:\\Users\\x\\arvine-wt\\feat-events-stream"),
        json!("x ".repeat(500)),
    ];
    all.extend(secrets().into_iter().map(|s| json!(format!("run {s}"))));
    all
}

fn world(dice: &mut Dice) -> Vec<Workspace> {
    let texts = texts();
    let mut tabs_of: BTreeMap<u64, Vec<Value>> = BTreeMap::new();
    for id in [1, 2, 3, 10, u64::MAX] {
        if dice.roll(4) == 0 {
            continue;
        }
        // Few choices for each field, so that many stay the same between two worlds.
        let mut edit = json!({});
        if dice.roll(2) == 0 {
            edit["title"] = dice.pick(&texts);
        }
        if dice.roll(3) == 0 {
            edit["cwd"] = dice.pick(&texts);
        }
        edit["agent"] = dice.pick(&[json!(null), json!("claude"), json!("codex")]);
        if dice.roll(2) == 0 {
            let title = if dice.roll(2) == 0 {
                json!(null)
            } else {
                dice.pick(&texts)
            };
            let body = dice.pick(&texts);
            let kind = dice.pick(&[json!("finished"), json!("needs-input")]);
            edit["notification"] = json!({"title": title, "body": body, "kind": kind});
        }
        edit["alive"] = json!(dice.roll(3) != 0);
        edit["listening_ports"] = json!([dice.roll(3)]);
        tabs_of
            .entry(1 + dice.roll(2))
            .or_default()
            .push(pane(id, edit));
    }
    tabs(&tabs_of.into_iter().collect::<Vec<_>>())
}

/// The lines two looks must give, worked out from the visible fields alone.
fn expected(before: &Visible, after: &Visible) -> Vec<Value> {
    let at = |p: &Value| p["workspace"].as_u64().unwrap();
    let mut lines: Vec<Value> = before
        .iter()
        .filter(|(id, _)| !after.contains_key(id))
        .map(|(&id, p)| ev("closed", id, at(p), json!({})))
        .collect();
    for (&id, p) in after {
        let Some(was) = before.get(&id) else {
            let mut fields = p.clone();
            fields.as_object_mut().unwrap().remove("workspace");
            lines.push(ev("open", id, at(p), fields));
            continue;
        };
        for (field, event) in [
            ("workspace", "moved"),
            ("title", "title"),
            ("agent", "agent"),
            ("cwd", "folder"),
            ("notification", "notice"),
            ("alive", "exited"),
        ] {
            if was[field] == p[field] {
                continue;
            }
            let event = match event {
                "notice" if p[field].is_null() => "notice_cleared",
                "exited" if p[field] == true => "started",
                other => other,
            };
            let mut fields = json!({});
            if event != "moved" {
                fields[field] = p[field].clone();
            }
            lines.push(ev(event, id, at(p), fields));
        }
    }
    lines
}

#[test]
fn many_worlds_give_exactly_the_expected_lines() {
    let mut dice = Dice(7);
    let mut before = world(&mut dice);
    let mut events = std::collections::BTreeSet::new();
    for case in 0..300 {
        let after = world(&mut dice);
        let lines = changes(&before, &after, None);
        let want = expected(&visible(&before), &visible(&after));
        assert_eq!(lines, want, "case {case}");
        assert_eq!(
            changes(&after, &after, None),
            Vec::<Value>::new(),
            "case {case}"
        );
        for line in &lines {
            events.insert(line["event"].as_str().unwrap().to_string());
            let text = line.to_string();
            assert!(!text.contains(['\n', '\r']), "case {case}: {text}");
            assert!(!text.contains(LAUNCH), "case {case}: {text}");
            for secret in [
                "Zq8vT1mW",
                "16C7e42F",
                "hunter2",
                "abcdef012345",
                "s3cret",
                "MIIEvQ",
            ] {
                assert!(!text.contains(secret), "case {case}: {text}");
            }
        }
        for only in [1, 2, 3, 10, u64::MAX, 99] {
            let mine: Vec<Value> = lines
                .iter()
                .filter(|l| l["pane"] == only)
                .cloned()
                .collect();
            assert_eq!(
                changes(&before, &after, Some(only)),
                mine,
                "case {case} {only}"
            );
        }
        before = after;
    }
    assert_eq!(events.len(), 10, "{events:?}");
}

#[test]
fn ordinary_folders_and_titles_are_printed_as_they_are() {
    let plain = [
        "/home/me/code/arvine",
        "C:\\Users\\me\\github\\arvine-wt\\feat-events-stream",
        "C:\\Program Files (x86)\\Tool",
        "/tmp/build/3f2a9c1e7b4d8a6f0c5e2b9d1a7f4c8e6b3d0a92",
        "cargo test -p arvine --test selfcheck_events",
        "vim src/token.rs",
    ];
    for text in plain {
        let lines = changes(
            &[],
            &one(vec![pane(1, json!({"title": text, "cwd": text}))]),
            None,
        );
        assert_eq!(lines[0]["title"], redact(text), "{text}");
        assert_eq!(lines[0]["cwd"], redact(text), "{text}");
        assert_eq!(redact(text), text, "{text}");
    }
}

#[tokio::test]
async fn every_mix_of_reads_and_failures_ends_at_the_first_two_failures() {
    let a = one(vec![pane(1, json!({})), pane(2, json!({}))]);
    let b = tabs(&[(3, vec![pane(2, json!({"title": "b"}))])]);
    let c = one(vec![pane(1, json!({"alive": false}))]);
    let looks = [a, b, c];
    let mut cases = 0;
    for len in 0..=5 {
        for number in 0..4usize.pow(len) {
            // 0..3 is a look, 3 a failed read; two failures close every script.
            let mut script: Vec<usize> = (0..len).map(|i| number / 4usize.pow(i) % 4).collect();
            script.extend([3, 3]);
            let end_at = script.windows(2).position(|w| w == [3, 3]).unwrap() + 2;
            script.truncate(end_at);
            let answers = script
                .iter()
                .map(|&i| looks.get(i).cloned().ok_or(format!("down {i}")))
                .collect();
            let (end, lines, pauses) = run_loop(None, answers, Pipe::default()).await;
            assert_eq!(end, Err("down 3".to_string()), "{script:?}");
            assert_eq!(pauses.len(), script.len() - 1, "{script:?}");
            let mut want = Vec::new();
            let mut last = Visible::new();
            for look in script.iter().filter_map(|&i| looks.get(i)) {
                let next = visible(look);
                want.extend(expected(&last, &next));
                last = next;
            }
            assert_eq!(lines, want, "{script:?}");
            cases += 1;
        }
    }
    assert_eq!(cases, 1365);
}

/// Takes a number of whole lines, then the reader is gone.
struct ClosesAfter {
    lines: usize,
}

impl Write for ClosesAfter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.lines == 0 {
            return Err(ErrorKind::BrokenPipe.into());
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.lines = self.lines.saturating_sub(1);
        Ok(())
    }
}

#[tokio::test]
async fn a_reader_that_closes_at_any_line_ends_the_loop_at_once() {
    let looks = [
        one(vec![pane(1, json!({})), pane(2, json!({}))]),
        one(vec![
            pane(1, json!({"title": "a"})),
            pane(2, json!({"title": "b"})),
        ]),
        one(vec![]),
    ];
    // Two lines in each look: the reader closes before line 1, 2, ... 6.
    for taken in 0..6 {
        let mut asked = 0;
        let end = follow(
            None,
            || {
                asked += 1;
                std::future::ready(Ok(looks[asked - 1].clone()))
            },
            |_| std::future::ready(()),
            &mut ClosesAfter { lines: taken },
        )
        .await;
        assert_eq!(end, Ok(()), "{taken}");
        assert_eq!(asked, taken / 2 + 1, "{taken}");
    }
}

/// The real program, started on a home folder, its output piped.
fn start(home: &Path, words: &[&str]) -> Child {
    std::process::Command::new(env!("CARGO_BIN_EXE_arvine"))
        .args(words)
        .env("ARVINE_HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Waits for `work` on another thread, so that a hang fails the test instead of blocking it.
fn soon<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || send.send(work()));
    receive
        .recv_timeout(Duration::from_secs(60))
        .expect("the program hangs")
}

type Output = BufReader<ChildStdout>;

fn read_line(mut out: Output) -> (Value, Output) {
    soon(move || {
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"));
        (value, out)
    })
}

/// Exit code, the rest of stdout and all of stderr.
fn end(child: Child, out: Option<Output>) -> (Option<i32>, String, String) {
    soon(move || {
        let mut rest = String::new();
        if let Some(mut out) = out {
            out.read_to_string(&mut rest).unwrap();
        }
        let done = child.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&done.stderr).into_owned();
        (done.status.code(), rest, err)
    })
}

fn output(child: &mut Child) -> Output {
    BufReader::new(child.stdout.take().unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_program_streams_and_ends_as_told() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let server = IpcServer::start(home, mgr).await.unwrap();
    let client = IpcClient::from_home(home).unwrap();
    let new = Command::New {
        name: "main".into(),
        worktree: None,
        cwd: Some(home.to_path_buf()),
    };
    run_ipc_command(home, &new).await.unwrap();
    let notify = |body: &str| IpcCommand::Notify {
        workspace_id: 1,
        pane_id: 1,
        title: None,
        body: body.to_string(),
        kind: None,
    };

    // What `ls --json` prints is what `open` says, with the same names.
    let listed = run_ipc_command(home, &Command::Ls { json: true })
        .await
        .unwrap();
    let listed: Value = serde_json::from_str(&listed).unwrap();
    let listed = &listed[0]["panes"]["1"];
    let mut all = start(home, &["events"]);
    let out = output(&mut all);
    let (first, out) = read_line(out);
    assert_eq!(first["event"], "open");
    for field in ["title", "agent", "cwd", "notification", "alive"] {
        assert_eq!(first[field], listed[field], "{field}");
    }

    // A pane that is opened with a program, then closed: its launch never shows.
    let run = IpcCommand::PaneRun {
        workspace_id: Some(1),
        pane_id: Some(1),
        axis: arvine_mux::workspace::SplitAxis::Horizontal,
        program: LAUNCH.to_string(),
        args: vec![LAUNCH.to_string()],
        env: BTreeMap::from([(LAUNCH.to_string(), LAUNCH.to_string())]),
        keep_open: true,
        agent: None,
    };
    client.send(&run).await.unwrap();
    let (opened, out) = read_line(out);
    assert_eq!(
        (&opened["event"], &opened["pane"]),
        (&json!("open"), &json!(2))
    );
    assert!(!opened.to_string().contains(LAUNCH), "{opened}");

    let mut two = start(home, &["events", "--pane", "2"]);
    let two_out = output(&mut two);
    let (only, two_out) = read_line(two_out);
    assert_eq!(only, opened);
    let close = Command::Close {
        workspace_id: 1,
        pane_id: 2,
    };
    run_ipc_command(home, &close).await.unwrap();
    let (closed, two_out) = read_line(two_out);
    assert_eq!(closed, ev("closed", 2, 1, json!({})));
    assert_eq!(
        end(two, Some(two_out)),
        (Some(0), String::new(), String::new())
    );
    let (closed_too, out) = read_line(out);
    assert_eq!(closed_too, closed);

    // A reader that goes away ends the command at the next line, with nothing said.
    let mut piped = start(home, &["events"]);
    let piped_out = output(&mut piped);
    let (_, piped_out) = read_line(piped_out);
    drop(piped_out);
    client.send(&notify("done")).await.unwrap();
    assert_eq!(end(piped, None), (Some(0), String::new(), String::new()));
    let (noticed, out) = read_line(out);
    assert_eq!(noticed["event"], "notice");
    assert_eq!(noticed["notification"]["body"], "done");

    // The app goes away: one line on stderr and the code of the other commands.
    server.shutdown();
    let (code, rest, err) = end(all, Some(out));
    assert_eq!((code, rest.as_str()), (Some(1), ""), "{err}");
    assert_eq!(err.trim_end().lines().count(), 1, "{err}");
    for words in [&["events"][..], &["events", "--pane", "1"], &["ls"]] {
        let (code, out, err) = end(start(home, words), None);
        assert_eq!((code, out.as_str()), (Some(1), ""), "{words:?} {err}");
        assert_eq!(err.trim_end().lines().count(), 1, "{words:?} {err}");
    }
}
