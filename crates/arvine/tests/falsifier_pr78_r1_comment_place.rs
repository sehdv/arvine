#![allow(warnings, clippy::all)]
//! A comment that is sent names the line it is on by then, and the pane that wrote last,
//! wherever the file is while it changes: on screen or not.

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use arvine::edit_review::{run, Act, Action, Ask, EditReview, Job, Message};
use arvine::line_comments::Side;
use arvine_mux::edits::{EditContext, EditStore};
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    store: EditStore,
    review: EditReview,
}

fn context(pane: u64) -> EditContext {
    EditContext {
        agent: "agent".into(),
        workspace: 1,
        pane,
    }
}

/// `old`, with line 6 removed and line 12 replaced: every line has a text of its own.
fn old_text() -> String {
    (1..=20).map(|i| format!("old {i}\n")).collect()
}

fn new_text() -> String {
    old_text()
        .replace("old 6\n", "")
        .replace("old 12\n", "call();\n")
}

impl Fixture {
    /// Files `a` and `b`, both pending, with `a` selected.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let review = EditReview::new(true, true).started_at(0);
        let mut f = Self { dir, store, review };
        for name in ["a", "b"] {
            fs::write(f.path(name), old_text()).unwrap();
            f.write(name, 2, new_text().as_bytes());
        }
        f.act(Action::Reload);
        let a = f.id("a");
        f.act(Action::OpenWhole(a));
        f
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join("repo").join(name)
    }

    /// One recorded edit of a pane.
    fn write(&self, name: &str, pane: u64, content: &[u8]) {
        let path = self.path(name);
        self.store.begin_edit(&context(pane), &path).unwrap();
        fs::write(&path, content).unwrap();
        self.store.finish_edit(&context(pane), &path).unwrap();
    }

    fn drive(&mut self, jobs: Vec<Job>) {
        let mut queue = VecDeque::from(jobs);
        while let Some(job) = queue.pop_front() {
            queue.extend(self.review.finish(run(job, &self.store)));
        }
    }

    fn act(&mut self, action: Action) {
        let jobs = self.review.handle(action);
        self.drive(jobs);
    }

    fn id(&self, name: &str) -> String {
        let file = self.review.pending.iter().find(|f| f.path == name);
        file.expect("a pending file").item.id.clone()
    }

    fn comment(&mut self, id: &str, side: Side, line: usize, quoted: &str) {
        self.review.start_comment(id, side, line, quoted);
        assert!(self.review.comment_key("x", Some("why"), false, false));
        assert!(self.review.comment_key("enter", None, false, false));
    }

    /// Presses the button of the file's row; a question is answered with "go ahead".
    fn decide(&mut self, act: Act, id: &str) -> Message {
        self.act(Action::Act(act, id.into()));
        if matches!(self.review.ask, Some(Ask::Conflict(_))) {
            self.act(Action::Confirm);
        }
        let mut messages = self.review.take_messages();
        assert_eq!(messages.len(), 1, "{act:?}: {:?}", self.review.status());
        messages.remove(0)
    }
}

/// The message line of a comment on a line that `content` holds once or not at all.
fn told(content: &str, quoted: &str, last_known: usize) -> String {
    let at: Vec<usize> = (1..)
        .zip(content.lines())
        .filter(|(_, l)| *l == quoted)
        .map(|(n, _)| n)
        .collect();
    match at[..] {
        [] => format!("- line {last_known} `{quoted}` (changed since): why"),
        [n] => format!("- line {n} `{quoted}`: why"),
        _ => panic!("{quoted} is there more than once"),
    }
}

#[test]
fn lines_inserted_above_a_comment_off_screen_move_its_number() {
    let mut f = Fixture::new();
    let (a, b) = (f.id("a"), f.id("b"));
    f.comment(&a, Side::New, 11, "call();");
    f.act(Action::Select(b));
    f.write("a", 2, format!("1\n2\n3\n{}", new_text()).as_bytes());
    f.act(Action::Reload);
    let sent = f.decide(Act::Reject, &a);
    assert!(
        sent.text.ends_with("\n- line 14 `call();`: why"),
        "{sent:?}"
    );
}

#[test]
fn a_decision_names_the_lines_as_they_are_by_then_wherever_the_file_is() {
    // Line of the new side and its text: the first, one in the middle, the last.
    let lines = [(1, "old 1"), (11, "call();"), (19, "old 20")];
    let edits: [(&str, fn(String) -> String); 6] = [
        ("same", |s| s),
        ("above", |s| format!("n1\nn2\n{s}")),
        ("below", |s| format!("{s}n1\n")),
        ("fewer above", |s| s.replace("old 2\nold 3\n", "")),
        ("split", |s| s.replace("old 10\n", "old 10\nn1\nn2\nn3\n")),
        ("gone", |s| {
            s.replace("old 1\n", "z1\n")
                .replace("call();\n", "z2\n")
                .replace("old 20\n", "z3\n")
        }),
    ];
    let mut wrong = Vec::new();
    let mut ran = 0;
    for act in [Act::Accept, Act::Reject] {
        for away in [false, true] {
            for (name, edit) in &edits {
                let case = format!("{act:?} away={away} {name}");
                let mut f = Fixture::new();
                let (a, b) = (f.id("a"), f.id("b"));
                for (line, quoted) in lines {
                    f.comment(&a, Side::New, line, quoted);
                }
                f.comment(&a, Side::Old, 6, "old 6");
                if away {
                    f.act(Action::Select(b));
                }
                let content = edit(new_text());
                if *name != "same" {
                    f.write("a", 5, content.as_bytes());
                }
                f.act(Action::Reload);
                let sent = f.decide(act, &a);
                let mut want: Vec<String> = lines
                    .iter()
                    .map(|(line, quoted)| told(&content, quoted, *line))
                    .collect();
                // The removed line is the original's, which no edit moves.
                want.push("- removed line 6 `old 6`: why".into());
                let mut got: Vec<String> = sent.text.lines().skip(1).map(Into::into).collect();
                want.sort();
                got.sort();
                if got != want {
                    wrong.push(format!("{case}: sent {got:?}, wanted {want:?}"));
                }
                let pane = if *name == "same" { 2 } else { 5 };
                assert_eq!(sent.to, Ok(context(pane)), "{case}");
                ran += 1;
            }
        }
    }
    assert_eq!(ran, 24);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_comment_on_a_file_that_became_binary_says_that_its_line_changed() {
    let mut wrong = Vec::new();
    for away in [false, true] {
        let mut f = Fixture::new();
        let (a, b) = (f.id("a"), f.id("b"));
        f.comment(&a, Side::New, 11, "call();");
        if away {
            f.act(Action::Select(b));
        }
        f.write("a", 2, b"\0\x01\x02");
        f.act(Action::Reload);
        let sent = f.decide(Act::Reject, &a).text;
        if !sent.ends_with("\n- line 11 `call();` (changed since): why") {
            wrong.push(format!("away={away}: {sent}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_write_the_list_has_not_loaded_yet_still_gets_the_message() {
    let mut wrong = Vec::new();
    for away in [false, true] {
        for writer in [2, 5] {
            let mut f = Fixture::new();
            let (a, b) = (f.id("a"), f.id("b"));
            f.comment(&a, Side::New, 11, "call();");
            if away {
                f.act(Action::Select(b));
            }
            f.write("a", writer, format!("n1\n{}", new_text()).as_bytes());
            let sent = f.decide(Act::Reject, &a);
            if sent.to != Ok(context(writer)) {
                wrong.push(format!("away={away} writer={writer}: {:?}", sent.to));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
