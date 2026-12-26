//! The first comment of a file, written while its accept or reject is still under way.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use arvine::edit_review::{run, Act, Action, EditReview, Job, Message, Tab};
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
    (1..=9).map(|i| format!("old {i}\n")).collect()
}

fn new_text() -> String {
    old_text().replace("old 5\n", "call();\n")
}

impl Fixture {
    /// File "a", written by pane 2, pending and on screen.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let review = EditReview::new(true, true).started_at(0);
        let mut f = Self { dir, store, review };
        fs::write(f.path(), old_text()).unwrap();
        f.write(2, &new_text());
        f.act(Action::Reload);
        let id = f.id();
        f.act(Action::Select(id));
        f
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("repo/a")
    }

    fn disk(&self) -> String {
        fs::read_to_string(self.path()).unwrap()
    }

    /// One recorded edit of a pane.
    fn write(&self, pane: u64, content: &str) {
        let path = self.path();
        self.store.begin_edit(&context(pane), &path).unwrap();
        fs::write(&path, content).unwrap();
        self.store.finish_edit(&context(pane), &path).unwrap();
    }

    fn act(&mut self, action: Action) {
        let mut jobs = self.review.handle(action);
        while let Some(job) = jobs.pop() {
            jobs.extend(self.review.finish(run(job, &self.store)));
        }
    }

    fn id(&self) -> String {
        self.review.pending[0].item.id.clone()
    }

    /// The one job of an accept or reject.
    fn press(&mut self, act: Act) -> Job {
        let id = self.id();
        let mut jobs = self.review.handle(Action::Act(act, id));
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        jobs.remove(0)
    }

    fn comment(&mut self, id: &str, save: bool) {
        self.review.start_comment(id, Side::New, 5, "call();");
        assert!(self.review.comment_key("x", Some("why"), false, false));
        if save {
            assert!(self.review.comment_key("enter", None, false, false));
        }
    }
}

fn assert_told(sent: &[Message], line: usize, writer: u64, case: &str) {
    let [one] = sent else {
        panic!("{case}: {sent:?}");
    };
    let want = format!("\n- line {line} \u{60}call();\u{60}: why");
    assert!(one.text.ends_with(&want), "{case}: {}", one.text);
    assert_eq!(one.to, Ok(context(writer)), "{case}");
}

#[test]
fn a_first_comment_tells_the_decided_file_despite_another_panes_write() {
    let later = format!("n1\nn2\n{}", new_text());
    for act in [Act::Accept, Act::Reject] {
        // Else the write comes between the job and its result.
        for write_before_job in [true, false] {
            for comment_before_job in [true, false] {
                for save in [true, false] {
                    let case = format!("{act:?} {write_before_job} {comment_before_job} {save}");
                    let mut f = Fixture::new();
                    let id = f.id();
                    let job = f.press(act);
                    if comment_before_job {
                        f.comment(&id, save);
                    }
                    if write_before_job {
                        f.write(5, &later);
                    }
                    let done = run(job, &f.store);
                    if !write_before_job {
                        f.write(5, &later);
                    }
                    if !comment_before_job {
                        f.comment(&id, save);
                    }
                    f.review.finish(done);
                    let sent = f.review.take_messages();
                    match (act, write_before_job) {
                        // Not what was on screen, so nothing was accepted.
                        (Act::Accept, true) => {
                            assert_eq!(sent, [], "{case}");
                            let open = f.review.comments(&id).and_then(|c| c.draft());
                            let kept = (f.review.comment_count(&id), open.is_some());
                            assert_eq!(kept, (usize::from(save), !save), "{case}");
                        }
                        (_, true) => assert_told(&sent, 7, 5, &case),
                        (_, false) => assert_told(&sent, 5, 2, &case),
                    }
                }
            }
        }
    }
}

#[test]
fn a_decision_without_a_comment_sends_nothing() {
    for (act, left) in [(Act::Accept, new_text()), (Act::Reject, old_text())] {
        let mut f = Fixture::new();
        let job = f.press(act);
        let done = run(job, &f.store);
        f.review.finish(done);
        assert_eq!(f.review.take_messages(), [], "{act:?}");
        assert!(f.review.pending.is_empty(), "{act:?}");
        assert_eq!(f.disk(), left, "{act:?}");
    }
}

#[test]
fn only_an_accept_or_reject_reads_the_file_for_comments() {
    for (first, tab, then) in [
        (Act::Accept, Tab::Accepted, Act::Revert),
        (Act::Reject, Tab::Rejected, Act::Reapply),
    ] {
        let mut f = Fixture::new();
        let id = f.id();
        let job = f.press(first);
        assert!(
            matches!(&job, Job::Act { commented: Some(path), .. } if path.ends_with("a")),
            "{first:?}: {job:?}"
        );
        let done = run(job, &f.store);
        for job in f.review.finish(done) {
            f.review.finish(run(job, &f.store));
        }
        f.act(Action::Tab(tab));
        let jobs = f.review.handle(Action::Act(then, id));
        assert!(
            matches!(
                jobs[..],
                [Job::Act {
                    commented: None,
                    ..
                }]
            ),
            "{then:?}: {jobs:?}"
        );
    }
}
