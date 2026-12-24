//! A comment input that is no longer on screen is saved and takes no more keys.

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use arvine::edit_review::{run, Act, Action, Ask, EditReview, Job, Tab};
use arvine::line_comments::Side;
use arvine_mux::edits::{EditContext, EditStore};
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    store: EditStore,
    review: EditReview,
}

impl Fixture {
    /// Files "a" and "b" pending, "a" selected and shown whole.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let review = EditReview::new(true, true).started_at(0);
        let mut f = Self { dir, store, review };
        let context = EditContext {
            agent: "agent".into(),
            workspace: 1,
            pane: 2,
        };
        for name in ["a", "b"] {
            fs::write(f.path(name), "old\n").unwrap();
            f.store.begin_edit(&context, &f.path(name)).unwrap();
            fs::write(f.path(name), "new\n").unwrap();
            f.store.finish_edit(&context, &f.path(name)).unwrap();
        }
        f.act(Action::Reload);
        f.act(Action::OpenWhole(f.id("a")));
        f
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join("repo").join(name)
    }

    fn act(&mut self, action: Action) {
        let mut queue: VecDeque<Job> = self.review.handle(action).into();
        while let Some(job) = queue.pop_front() {
            queue.extend(self.review.finish(run(job, &self.store)));
        }
    }

    fn id(&self, name: &str) -> String {
        let file = self.review.pending.iter().find(|f| f.path == name);
        file.unwrap().item.id.clone()
    }

    /// One key as the view sends it.
    fn key(&mut self, key: &str, key_char: Option<&str>, ctrl: bool) -> bool {
        self.review.close_hidden_input();
        self.review.comment_key(key, key_char, ctrl, false)
    }

    fn open(&mut self, id: &str, text: &str) {
        self.review.start_comment(id, Side::New, 1, "new");
        for c in text.chars() {
            let c = c.to_string();
            assert!(self.key(&c, Some(&c), false));
        }
    }

    fn texts(&self, id: &str) -> Vec<String> {
        let list = self.review.comments(id).map_or(&[][..], |c| c.list());
        list.iter().map(|c| c.text.clone()).collect()
    }
}

#[derive(Debug, Clone, Copy)]
enum Leave {
    SelectOther,
    Tab(Tab),
    ToggleWhole,
    Compare,
    OpenOther,
    ReviewAllOff,
    Gone,
}

#[test]
fn a_file_that_leaves_the_screen_saves_its_input_and_takes_no_key() {
    let ways = [
        Leave::SelectOther,
        Leave::Tab(Tab::Accepted),
        Leave::Tab(Tab::Rejected),
        Leave::Tab(Tab::History),
        Leave::ToggleWhole,
        Leave::Compare,
        Leave::OpenOther,
        Leave::ReviewAllOff,
        Leave::Gone,
    ];
    for way in ways {
        for text in ["why", ""] {
            let case = format!("{way:?} {text:?}");
            let mut f = Fixture::new();
            let (a, b) = (f.id("a"), f.id("b"));
            // In review-all the input is on a file that is not the selected one.
            let id = match way {
                Leave::ReviewAllOff => {
                    f.act(Action::ToggleReviewAll);
                    f.act(Action::ToggleWhole(b.clone()));
                    b.clone()
                }
                _ => a.clone(),
            };
            f.open(&id, text);
            assert_eq!(f.review.draft_of(), Some(id.as_str()), "{case}");
            match way {
                Leave::SelectOther => f.act(Action::Select(b.clone())),
                Leave::Tab(tab) => f.act(Action::Tab(tab)),
                Leave::ToggleWhole => f.act(Action::ToggleWhole(a.clone())),
                Leave::Compare => {
                    fs::write(f.path("a"), "other\n").unwrap();
                    f.act(Action::Act(Act::Accept, a.clone()));
                    assert!(matches!(f.review.ask, Some(Ask::Conflict(_))), "{case}");
                    // The question alone leaves the file and its input where they are.
                    f.review.close_hidden_input();
                    assert_eq!(f.review.draft_of(), Some(a.as_str()), "{case}");
                    f.act(Action::Compare);
                    assert!(f.review.compare.is_some(), "{case}");
                }
                Leave::OpenOther => f.act(Action::OpenWhole(b.clone())),
                Leave::ReviewAllOff => f.act(Action::ToggleReviewAll),
                Leave::Gone => {
                    f.store.accept(&a, None).unwrap();
                    f.act(Action::Reload);
                }
            }
            assert_eq!(f.review.draft_of(), None, "{case}");
            assert!(!f.key("x", Some("x"), false), "{case}");
            let kept: &[&str] = if text.is_empty() { &[] } else { &["why"] };
            if matches!(way, Leave::Gone) {
                let sent = f.review.take_messages();
                assert_eq!(sent.len(), kept.len(), "{case}");
                assert!(sent.iter().all(|m| m.text.ends_with(": why")), "{case}");
                continue;
            }
            assert_eq!(f.texts(&id), kept, "{case}");
            f.act(Action::Tab(Tab::Pending));
            if !f.review.shows_whole(&id) {
                f.act(Action::OpenWhole(id.clone()));
            }
            assert!(!f.key("x", Some("x"), false), "{case}");
            assert_eq!(f.texts(&id), kept, "{case}");
        }
    }
}

#[test]
fn an_input_on_screen_takes_every_key() {
    let keys = [
        ("x", Some("x"), false),
        ("space", Some(" "), false),
        ("left", None, false),
        ("backspace", None, false),
        ("backspace", None, true),
        ("enter", None, true),
        ("enter", None, false),
        ("escape", None, false),
    ];
    for review_all in [false, true] {
        for (key, key_char, ctrl) in keys {
            let case = format!("{key} ctrl {ctrl} review-all {review_all}");
            let mut f = Fixture::new();
            let mut id = f.id("a");
            if review_all {
                f.act(Action::ToggleReviewAll);
                id = f.id("b");
                f.act(Action::ToggleWhole(id.clone()));
            }
            f.open(&id, "why");
            assert!(f.key(key, key_char, ctrl), "{case}");
        }
    }
}

#[test]
fn review_all_hides_an_input_of_a_file_that_is_not_whole() {
    let mut f = Fixture::new();
    f.act(Action::ToggleReviewAll);
    let b = f.id("b");
    f.review.start_comment(&b, Side::New, 1, "new");
    assert_eq!(f.review.draft_of(), None);
    assert!(!f.key("x", Some("x"), false));
}

#[test]
fn a_saved_comment_that_is_open_off_screen_stays_or_goes_when_emptied() {
    for (erase, kept) in [(false, &["why"][..]), (true, &[][..])] {
        let mut f = Fixture::new();
        let (a, b) = (f.id("a"), f.id("b"));
        f.open(&a, "why");
        assert!(f.key("enter", None, false));
        assert_eq!(f.review.draft_of(), None);
        f.review.edit_comment(&a, 0);
        if erase {
            assert!(f.key("backspace", None, true));
            assert!(f.key("backspace", None, false));
            assert!(f.key("backspace", None, false));
            assert!(f.key("backspace", None, false));
        }
        f.act(Action::Select(b));
        assert!(!f.key("x", Some("x"), false));
        assert_eq!(f.texts(&a), kept, "erase {erase}");
    }
}
