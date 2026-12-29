//! What a decision reads for its comments, and what it must leave alone.

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use arvine::edit_review::{run, Act, Action, EditReview, Job};
use arvine::line_comments::Side;
use arvine_mux::edits::{EditContext, EditStore};
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    store: EditStore,
    review: EditReview,
    id: String,
}

fn context(pane: u64) -> EditContext {
    EditContext {
        agent: "agent".into(),
        workspace: 1,
        pane,
    }
}

impl Fixture {
    /// One file changed from "old" to "new" by pane 2, with a comment on each side.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let review = EditReview::new(true, true).started_at(0);
        let id = String::new();
        let mut f = Self {
            dir,
            store,
            review,
            id,
        };
        fs::write(f.path(), "old\n").unwrap();
        f.write(2, b"new\n");
        f.act(Action::Reload);
        f.id = f.review.pending[0].item.id.clone();
        // Not on screen: a test selects it where its diff is to load.
        for (side, quoted) in [(Side::New, "new"), (Side::Old, "old")] {
            f.review.start_comment(&f.id, side, 1, quoted);
            assert!(f.review.comment_key("x", Some("why"), false, false));
            assert!(f.review.comment_key("enter", None, false, false));
        }
        f
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("repo/a")
    }

    fn write(&self, pane: u64, content: &[u8]) {
        let path = self.path();
        self.store.begin_edit(&context(pane), &path).unwrap();
        fs::write(&path, content).unwrap();
        self.store.finish_edit(&context(pane), &path).unwrap();
    }

    fn act(&mut self, action: Action) {
        let mut queue: VecDeque<Job> = self.review.handle(action).into();
        while let Some(job) = queue.pop_front() {
            queue.extend(self.review.finish(run(job, &self.store)));
        }
    }

    /// Line and "changed since" of the comments, new side first.
    fn places(&self) -> Vec<(usize, bool)> {
        let comments = self.review.comments(&self.id).unwrap();
        comments.list().iter().map(|c| (c.line, c.lost)).collect()
    }
}

#[test]
fn a_loaded_diff_without_lines_marks_the_new_side_until_the_line_is_back() {
    let mut f = Fixture::new();
    f.act(Action::Select(f.id.clone()));
    for (content, lost) in [(&b"\0\x01"[..], true), (b"x\nnew\n", false)] {
        f.write(2, content);
        f.act(Action::Reload);
        let line = if lost { 1 } else { 2 };
        assert_eq!(f.places(), [(line, lost), (1, false)], "{content:?}");
    }
}

#[test]
fn a_conflict_moves_no_comment_and_the_confirmed_act_reads_the_disk() {
    let sent = "- line 3 `new`: why";
    for act in [Act::Accept, Act::Reject] {
        for compare in [false, true] {
            let case = format!("{act:?} compare={compare}");
            let mut f = Fixture::new();
            // Changed outside any agent, so the entry does not record it.
            fs::write(f.path(), "x\ny\nnew\n").unwrap();
            f.act(Action::Act(act, f.id.clone()));
            assert!(f.review.ask.is_some(), "{case}");
            assert_eq!(f.places(), [(1, false), (1, false)], "{case}");
            if compare {
                f.act(Action::Compare);
            }
            f.act(Action::Confirm);
            let messages = f.review.take_messages();
            assert_eq!(messages.len(), 1, "{case}: {:?}", f.review.status());
            assert!(messages[0].text.contains(sent), "{case}: {messages:?}");
        }
    }
}

#[test]
fn an_open_input_is_brought_up_to_the_disk_and_the_last_writer() {
    for (content, line) in [
        (Some("x\nnew\n"), "- line 2 `new`: more"),
        (None, "- line 1 `new` (changed since): more"),
    ] {
        let mut f = Fixture::new();
        // Only the input is left: its two saved neighbours are emptied first.
        for _ in 0..2 {
            f.review.edit_comment(&f.id, 0);
            for _ in 0..3 {
                f.review.comment_key("backspace", None, false, false);
            }
            f.review.comment_key("enter", None, false, false);
        }
        f.review.start_comment(&f.id, Side::New, 1, "new");
        f.review.comment_key("x", Some("more"), false, false);
        match content {
            Some(content) => f.write(7, content.as_bytes()),
            None => {
                f.store.begin_edit(&context(7), &f.path()).unwrap();
                fs::remove_file(f.path()).unwrap();
                f.store.finish_edit(&context(7), &f.path()).unwrap();
            }
        }
        f.act(Action::Act(Act::Reject, f.id.clone()));
        let messages = f.review.take_messages();
        assert_eq!(messages.len(), 1, "{content:?}: {:?}", f.review.status());
        assert_eq!(messages[0].to, Ok(context(7)), "{content:?}");
        assert!(messages[0].text.ends_with(line), "{messages:?}");
    }
}

#[test]
fn a_file_put_back_before_the_list_knows_still_marks_its_line() {
    let mut f = Fixture::new();
    fs::write(f.path(), "old\n").unwrap();
    f.act(Action::Act(Act::Reject, f.id.clone()));
    let messages = f.review.take_messages();
    assert_eq!(messages.len(), 1, "{:?}", f.review.status());
    let line = "\n- line 1 `new` (changed since): why";
    assert!(messages[0].text.contains(line), "{messages:?}");
    assert_eq!(messages[0].to, Ok(context(2)));
}
