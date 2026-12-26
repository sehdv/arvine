//! What becomes of line comments once a file is accepted, rejected or gone.

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use arvine::edit_review::{run, Act, Action, EditReview, Job, Message};
use arvine::line_comments::Side;
use arvine_mux::edits::{EditContext, EditStore};
use tempfile::TempDir;

const OLD: &str = "edited before arvine was last started";
const GONE: &str = "the change is no longer waiting for review";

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

impl Fixture {
    /// Files changed from "old" to "new", loaded, the edit finished or only begun.
    fn new(names: &[&str], finished: bool, started_ms: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let review = EditReview::new(true, true).started_at(started_ms);
        let mut f = Self { dir, store, review };
        for name in names {
            fs::write(f.path(name), "old\n").unwrap();
            f.store.begin_edit(&context(2), &f.path(name)).unwrap();
            fs::write(f.path(name), "new\n").unwrap();
            if finished {
                f.store.finish_edit(&context(2), &f.path(name)).unwrap();
            }
        }
        f.act(Action::Reload);
        f
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join("repo").join(name)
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
        file.unwrap().item.id.clone()
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            assert!(self.review.comment_key(&c, Some(&c), false, false));
        }
    }

    /// A saved comment on line 1 of the new side.
    fn comment(&mut self, name: &str, text: &str) -> String {
        let id = self.id(name);
        self.review.start_comment(&id, Side::New, 1, "new");
        self.type_text(text);
        assert!(self.review.comment_key("enter", None, false, false));
        id
    }

    /// Shows the file, so that it can be accepted, then decides.
    fn decide(&mut self, act: Act, id: &str) {
        self.act(Action::Select(id.into()));
        self.act(Action::Act(act, id.into()));
    }
}

fn text(name: &str, decision: &str) -> String {
    format!("arvine: {name} {decision}. Comments:\n- line 1 `new`: why")
}

const ACCEPTED: &str = "was accepted";
const REJECTED: &str = "was rejected and restored to its original";

#[test]
fn a_decision_sends_the_comments_once_to_the_writer() {
    // Start of the app relative to the write; None for a write that was never recorded.
    for (act, decision, writer) in [
        (Act::Accept, ACCEPTED, Some(0)),
        (Act::Reject, REJECTED, Some(0)),
        (Act::Accept, ACCEPTED, Some(u64::MAX)),
        (Act::Reject, REJECTED, Some(u64::MAX)),
        (Act::Accept, ACCEPTED, None),
    ] {
        let case = format!("{act:?} {writer:?}");
        let mut f = Fixture::new(&["a"], writer.is_some(), writer.unwrap_or(0));
        let id = f.comment("a", "why");
        f.decide(act, &id);
        let to = match writer {
            Some(0) => Ok(context(2)),
            _ => Err(OLD),
        };
        let sent = Message {
            name: "a".into(),
            text: text("a", decision),
            to,
        };
        assert_eq!(f.review.take_messages(), [sent], "{case}");
        assert_eq!(f.review.comment_count(&id), 0, "{case}");
        f.act(Action::Reload);
        assert_eq!(f.review.take_messages(), [], "{case}");
    }
}

#[test]
fn a_write_at_the_start_of_the_app_is_not_too_old() {
    for (after, expected) in [(0, Ok(context(2))), (1, Err(OLD))] {
        let mut f = Fixture::new(&["a"], true, 0);
        let ms = f.store.list().unwrap().pending[0]
            .wrote
            .as_ref()
            .unwrap()
            .ms;
        f.review = EditReview::new(true, true).started_at(ms + after);
        f.act(Action::Reload);
        let id = f.comment("a", "why");
        f.decide(Act::Reject, &id);
        assert_eq!(f.review.take_messages()[0].to, expected, "{after}");
    }
}

#[test]
fn a_new_review_sends_only_to_a_writer_of_this_run() {
    let mut f = Fixture::new(&["a", "b"], true, 0);
    std::thread::sleep(Duration::from_millis(5));
    f.review = EditReview::new(true, true);
    // "b" is written again, after the start.
    f.store.begin_edit(&context(3), &f.path("b")).unwrap();
    fs::write(f.path("b"), "new\nmore\n").unwrap();
    f.store.finish_edit(&context(3), &f.path("b")).unwrap();
    f.act(Action::Reload);
    for (name, expected) in [("a", Err(OLD)), ("b", Ok(context(3)))] {
        let id = f.comment(name, "why");
        f.decide(Act::Reject, &id);
        assert_eq!(f.review.take_messages()[0].to, expected, "{name}");
    }
}

#[test]
fn a_conflict_keeps_the_comments_until_the_forced_act() {
    let mut f = Fixture::new(&["a"], true, 0);
    let id = f.comment("a", "why");
    f.act(Action::Select(id.clone()));
    fs::write(f.path("a"), "other\n").unwrap();
    for answer in [Action::Cancel, Action::Confirm] {
        f.act(Action::Act(Act::Reject, id.clone()));
        assert!(f.review.ask.is_some());
        assert_eq!(f.review.take_messages(), []);
        assert_eq!(f.review.comment_count(&id), 1);
        f.act(answer);
    }
    let sent = f.review.take_messages();
    assert_eq!(sent.len(), 1);
    let changed = text("a", REJECTED).replace("`new`", "`new` (changed since)");
    assert_eq!(sent[0].text, changed);
}

#[test]
fn a_failed_act_keeps_the_comments_and_a_file_gone_leaves_them_unsent() {
    type Elsewhere = fn(&Fixture, &str);
    let cases: [(&str, Elsewhere); 3] = [
        ("accepted", |f, id| f.store.accept(id, None).unwrap()),
        ("rejected", |f, id| drop(f.store.reject(id, false).unwrap())),
        ("cleared", |f, _| drop(f.store.clear(false, true).unwrap())),
    ];
    for (case, elsewhere) in cases {
        let mut f = Fixture::new(&["a"], true, 0);
        let id = f.comment("a", "why");
        f.act(Action::Select(id.clone()));
        elsewhere(&f, &id);
        let job = f
            .review
            .handle(Action::Act(Act::Reject, id.clone()))
            .remove(0);
        let next = f.review.finish(run(job, &f.store));
        assert_eq!(f.review.take_messages(), [], "{case}");
        assert_eq!(f.review.comment_count(&id), 1, "{case}");
        f.drive(next);
        let unsent = Message {
            name: "a".into(),
            text: text("a", "is no longer under review"),
            to: Err(GONE),
        };
        assert_eq!(f.review.take_messages(), [unsent], "{case}");
        assert_eq!(f.review.comment_count(&id), 0, "{case}");
    }
}

#[test]
fn a_file_gone_takes_the_open_input_and_one_without_comments_says_nothing() {
    let mut f = Fixture::new(&["a", "b"], true, 0);
    let (a, b) = (f.id("a"), f.id("b"));
    f.review.start_comment(&b, Side::New, 1, "new");
    f.review.comment_key("escape", None, false, false);
    f.review.start_comment(&a, Side::New, 1, "new");
    f.type_text("why");
    for id in [&a, &b] {
        f.store.accept(id, None).unwrap();
    }
    f.act(Action::Reload);
    let unsent = f.review.take_messages();
    assert_eq!(unsent.len(), 1);
    assert_eq!(unsent[0].name, "a");
    assert!(!f.review.comment_key("x", Some("x"), false, false));
}

#[test]
fn each_file_gets_its_own_message_and_only_one_input_is_open() {
    let mut f = Fixture::new(&["a", "b", "c"], true, 0);
    let a = f.id("a");
    f.review.start_comment(&a, Side::New, 1, "new");
    f.type_text("why");
    // Opening another file's input saves this one.
    let b = f.comment("b", "why");
    assert_eq!(f.review.comment_count(&a), 1);
    f.act(Action::ToggleReviewAll);
    f.act(Action::Act(Act::Accept, a));
    f.act(Action::Act(Act::Reject, b));
    let c = f.id("c");
    f.act(Action::Act(Act::Accept, c));
    let sent: Vec<String> = f
        .review
        .take_messages()
        .into_iter()
        .map(|m| m.text)
        .collect();
    assert_eq!(sent, [text("a", ACCEPTED), text("b", REJECTED)]);
}

#[test]
fn an_input_is_edited_and_only_for_a_pending_file() {
    let mut f = Fixture::new(&["a"], true, 0);
    f.review.start_comment("unknown", Side::New, 1, "new");
    f.review.edit_comment("unknown", 0);
    assert!(!f.review.comment_key("x", Some("x"), false, false));
    let id = f.comment("a", "wh");
    f.review.edit_comment(&id, 0);
    f.type_text("y");
    f.decide(Act::Reject, &id);
    assert_eq!(f.review.take_messages()[0].text, text("a", REJECTED));
}

#[test]
fn comments_follow_their_lines_when_the_diff_is_loaded_anew() {
    let mut f = Fixture::new(&["a"], true, 0);
    let id = f.comment("a", "why");
    f.act(Action::Select(id.clone()));
    for (content, line, lost) in [("x\ny\nnew\n", 3, false), ("x\n", 3, true)] {
        f.store.begin_edit(&context(5), &f.path("a")).unwrap();
        fs::write(f.path("a"), content).unwrap();
        f.store.finish_edit(&context(5), &f.path("a")).unwrap();
        f.act(Action::Reload);
        let comment = &f.review.comments(&id).unwrap().list()[0];
        assert_eq!((comment.line, comment.lost), (line, lost), "{content:?}");
    }
    // The last writer gets the message.
    f.decide(Act::Reject, &id);
    assert_eq!(f.review.take_messages()[0].to, Ok(context(5)));
}
