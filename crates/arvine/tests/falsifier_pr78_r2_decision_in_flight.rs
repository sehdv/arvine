#![allow(warnings, clippy::all)]
//! Comments and decisions that overlap: what is written, loaded or decided while the job of an
//! accept or reject is still under way.

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use arvine::edit_review::{run, Act, Action, Ask, Done, EditReview, Job, Message};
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

fn old_text() -> String {
    (1..=20).map(|i| format!("old {i}\n")).collect()
}

/// Every line has a text of its own; line 12 is "call();".
fn new_text() -> String {
    old_text().replace("old 12\n", "call();\n")
}

impl Fixture {
    /// Files "a" and "b", written by pane 2, both pending; "a" is on screen, whole.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let review = EditReview::new(true, true).started_at(0);
        let mut f = Self { dir, store, review };
        for name in ["a", "b"] {
            fs::write(f.path(name), old_text()).unwrap();
            f.write(name, 2, &new_text());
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
    fn write(&self, name: &str, pane: u64, content: &str) {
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

    /// The one job of an action.
    fn job(&mut self, action: Action) -> Job {
        let mut jobs = self.review.handle(action);
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        jobs.remove(0)
    }

    /// Types a comment on "call();" of the screen. False if no input opens.
    fn comment(&mut self, id: &str, text: &str, save: bool) -> bool {
        self.review.start_comment(id, Side::New, 12, "call();");
        let comments = self.review.comments(id);
        let open = comments.is_some_and(|c| c.draft().is_some());
        if open {
            assert!(self.review.comment_key("x", Some(text), false, false));
            if save {
                assert!(self.review.comment_key("enter", None, false, false));
            }
        }
        open
    }
}

/// What the message says of the comment on "call();" for a file that held this content.
fn told(content: &str, text: &str) -> String {
    match content.lines().position(|l| l == "call();") {
        Some(at) => format!("- line {} \u{60}call();\u{60}: {text}", at + 1),
        None => format!("- line 12 \u{60}call();\u{60} (changed since): {text}"),
    }
}

/// The message must be true of the file as decided. A review that takes no comment while the file
/// is being decided is fine too, but then it sends none.
fn wrong(opened: bool, sent: &[Message], content: &str, writer: u64) -> Option<String> {
    if !opened {
        return (!sent.is_empty()).then(|| format!("refused, yet sent {sent:?}"));
    }
    let want = told(content, "why");
    let right = matches!(sent, [one] if one.text.ends_with(&format!("\n{want}"))
        && one.to == Ok(context(writer)));
    (!right).then(|| format!("sent {sent:?}, wanted {want:?} to pane {writer}"))
}

#[test]
fn a_comment_written_while_a_reject_runs_names_the_line_and_pane_of_the_decision() {
    let mut f = Fixture::new();
    let a = f.id("a");
    let content = format!("n1\nn2\nn3\n{}", new_text());
    f.write("a", 5, &content);
    let job = f.job(Action::Act(Act::Reject, a.clone()));
    let opened = f.comment(&a, "why", true);
    f.drive(vec![job]);
    let sent = f.review.take_messages();
    let wrong = wrong(opened, &sent, &content, 5);
    assert!(wrong.is_none(), "{wrong:?}");
}

#[test]
fn a_comment_written_while_any_decision_runs_is_true_of_the_decided_file() {
    let edits: [(&str, Option<String>); 5] = [
        ("same", None),
        ("above", Some(format!("n1\nn2\n{}", new_text()))),
        ("fewer above", Some(new_text().replace("old 2\n", ""))),
        ("below", Some(format!("{}n1\n", new_text()))),
        ("gone", Some(new_text().replace("call();", "other();"))),
    ];
    let (mut bad, mut ran) = (Vec::new(), 0);
    for act in [Act::Accept, Act::Reject] {
        for (name, edit) in &edits {
            for after_run in [false, true] {
                for save in [false, true] {
                    let case = format!("{act:?} {name} after_run={after_run} save={save}");
                    let mut f = Fixture::new();
                    let a = f.id("a");
                    if let Some(content) = edit {
                        f.write("a", 5, content);
                    }
                    let mut job = f.job(Action::Act(act, a.clone()));
                    if act == Act::Accept && edit.is_some() {
                        // Not the content on screen: asks first, and "go ahead" is the decision.
                        // Nothing that follows the refusal has been loaded yet.
                        let done = run(job, &f.store);
                        drop(f.review.finish(done));
                        let asked = matches!(f.review.ask, Some(Ask::Conflict(_)));
                        assert!(asked, "{case}");
                        assert_eq!(f.review.take_messages(), [], "{case}");
                        job = f.job(Action::Confirm);
                    }
                    let (opened, done);
                    if after_run {
                        done = run(job, &f.store);
                        opened = f.comment(&a, "why", save);
                    } else {
                        opened = f.comment(&a, "why", save);
                        done = run(job, &f.store);
                    }
                    let next = f.review.finish(done);
                    let sent = f.review.take_messages();
                    let base = new_text();
                    let content = edit.as_ref().unwrap_or(&base);
                    let writer = if edit.is_some() { 5 } else { 2 };
                    let wrong = wrong(opened, &sent, content, writer);
                    bad.extend(wrong.map(|w| format!("{case}: {w}")));
                    f.drive(next);
                    assert_eq!(f.review.take_messages(), [], "{case}: sent again");
                    ran += 1;
                }
            }
        }
    }
    assert_eq!(ran, 40);
    assert!(bad.is_empty(), "{} wrong:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn keeps_two_overlapping_decisions_and_a_reload_apart() {
    // Steps 0 and 1 run the job of a file, 2 and 3 take its result.
    let orders = [
        [0, 1, 2, 3],
        [0, 1, 3, 2],
        [1, 0, 2, 3],
        [1, 0, 3, 2],
        [0, 2, 1, 3],
        [1, 3, 0, 2],
    ];
    // Before which step the list is read, and before which its result arrives.
    let loads = [(0, 2), (0, 4), (2, 2), (3, 4)];
    let mut ran = 0;
    for acts in [
        [Act::Accept, Act::Reject],
        [Act::Reject, Act::Accept],
        [Act::Reject, Act::Reject],
        [Act::Accept, Act::Accept],
    ] {
        for order in orders {
            for (read, arrives) in loads {
                let case = format!("{acts:?} {order:?} read={read} arrives={arrives}");
                let mut f = Fixture::new();
                let ids = [f.id("a"), f.id("b")];
                assert!(f.comment(&ids[0], "one", true), "{case}");
                assert!(f.comment(&ids[1], "two", false), "{case}");
                let contents = [
                    format!("n1\nn2\n{}", new_text()),
                    new_text().replace("old 3\n", ""),
                ];
                f.write("a", 5, &contents[0]);
                f.write("b", 6, &contents[1]);
                f.act(Action::Reload);
                let mut reload = Some(f.job(Action::Reload));
                let mut loaded = None;
                let mut jobs = [0, 1].map(|i| Some(f.job(Action::Act(acts[i], ids[i].clone()))));
                // A second press on a file being decided does nothing.
                for (act, id) in acts.iter().zip(&ids) {
                    let again = f.review.handle(Action::Act(*act, id.clone()));
                    assert!(again.is_empty(), "{case}: {again:?}");
                }
                let mut done: [Option<Done>; 2] = [None, None];
                let (mut next, mut sent) = (Vec::new(), Vec::new());
                for at in 0..=4 {
                    if at == read {
                        loaded = Some(run(reload.take().unwrap(), &f.store));
                    }
                    if at == arrives {
                        next.extend(f.review.finish(loaded.take().unwrap()));
                    }
                    match order.get(at) {
                        Some(&step) if step < 2 => {
                            done[step] = Some(run(jobs[step].take().unwrap(), &f.store));
                        }
                        Some(&step) => {
                            next.extend(f.review.finish(done[step - 2].take().unwrap()));
                        }
                        None => assert_eq!(at, 4),
                    }
                    sent.extend(f.review.take_messages());
                }
                f.drive(next);
                f.act(Action::Reload);
                sent.extend(f.review.take_messages());
                sent.sort_by(|x, y| x.name.cmp(&y.name));
                assert_eq!(sent.len(), 2, "{case}: {sent:?} {:?}", f.review.status());
                let want = [("a", "one", 5), ("b", "two", 6)];
                for i in 0..2 {
                    let (name, text, writer) = want[i];
                    let said = match acts[i] {
                        Act::Accept => "was accepted",
                        _ => "was rejected",
                    };
                    let lines: Vec<&str> = sent[i].text.lines().skip(1).collect();
                    assert_eq!(sent[i].name, name, "{case}");
                    assert_eq!(lines, [told(&contents[i], text)], "{case}");
                    assert_eq!(sent[i].to, Ok(context(writer)), "{case}");
                    assert!(sent[i].text.contains(said), "{case}: {sent:?}");
                }
                ran += 1;
            }
        }
    }
    assert_eq!(ran, 4 * 6 * 4);
}

#[test]
fn keeps_a_comment_written_while_a_decision_is_refused() {
    let mut f = Fixture::new();
    let a = f.id("a");
    f.write("a", 5, &format!("n1\n{}", new_text()));
    // The screen shows older content, so this accept is refused.
    let job = f.job(Action::Act(Act::Accept, a.clone()));
    let opened = f.comment(&a, "why", true);
    let next = f.review.finish(run(job, &f.store));
    assert!(matches!(f.review.ask, Some(Ask::Conflict(_))));
    assert_eq!(f.review.take_messages(), []);
    assert_eq!(f.review.comment_count(&a), usize::from(opened));
    f.drive(next);
    if !opened {
        assert!(f.comment(&a, "why", true), "no comment after the refusal");
    }
    f.act(Action::Confirm);
    let sent = f.review.take_messages();
    assert_eq!(sent.len(), 1, "{:?}", f.review.status());
    assert_eq!(sent[0].to, Ok(context(5)));
}
