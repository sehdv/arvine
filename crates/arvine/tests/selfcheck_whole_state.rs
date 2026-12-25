//! Which files the edit review shows whole, apart from their folds.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use arvine::edit_review::{run, Act, Action, EditReview, Job, Tab};
use arvine_mux::edits::{EditContext, EditStore};
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    store: EditStore,
    review: EditReview,
}

impl Fixture {
    /// Files changed from "old" to "new", loaded.
    fn with(names: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let review = EditReview::new(true, true);
        let mut f = Self { dir, store, review };
        for name in names {
            f.edit(name);
        }
        f.act(Action::Reload);
        f
    }

    fn edit(&self, name: &str) {
        let context = EditContext {
            agent: "agent".into(),
            workspace: 1,
            pane: 2,
        };
        let path = self.dir.path().join("repo").join(name);
        fs::write(&path, "old\n").unwrap();
        self.store.begin_edit(&context, &path).unwrap();
        fs::write(&path, "new\n").unwrap();
        self.store.finish_edit(&context, &path).unwrap();
    }

    fn drive(&mut self, jobs: Vec<Job>) {
        let mut queue = VecDeque::from(jobs);
        while let Some(job) = queue.pop_front() {
            let done = run(job, &self.store);
            queue.extend(self.review.finish(done));
        }
    }

    fn act(&mut self, action: Action) {
        let jobs = self.review.handle(action);
        self.drive(jobs);
    }

    fn id(&self, name: &str) -> String {
        let r = &self.review;
        let mut all = r.pending.iter().chain(&r.accepted).chain(&r.rejected);
        all.find(|f| f.path == name).unwrap().item.id.clone()
    }
}

/// The folder an entry is stored in.
fn entry_dir(root: &Path, id: &str) -> Option<PathBuf> {
    let dirs = fs::read_dir(root).ok()?.flatten().map(|e| e.path());
    dirs.filter(|p| p.is_dir()).find_map(|p| {
        if p.ends_with(id) {
            Some(p)
        } else {
            entry_dir(&p, id)
        }
    })
}

#[test]
fn both_actions_over_selected_whole_and_review_all() {
    for case in 0..16 {
        let (selected, whole) = (case & 1 != 0, case & 2 != 0);
        let (all, compare) = (case & 4 != 0, case & 8 != 0);
        for open in [false, true] {
            let what = format!(
                "selected {selected}, whole {whole}, all {all}, compare {compare}, open {open}"
            );
            let mut f = Fixture::with(&["a", "b"]);
            let (a, b) = (f.id("a"), f.id("b"));
            if whole {
                f.act(Action::ToggleWhole(a.clone()));
            }
            if all {
                f.act(Action::ToggleReviewAll);
            }
            let (name, other) = if selected { ("a", a.clone()) } else { ("b", b) };
            f.act(Action::Select(other.clone()));
            if compare {
                // Changed on disk, so a reject asks first.
                fs::write(f.dir.path().join("repo").join(name), "mine\n").unwrap();
                f.act(Action::Act(Act::Reject, other.clone()));
                f.act(Action::Compare);
                assert!(f.review.compare.is_some(), "{what}");
            }
            let back = selected && whole && !all && !compare;
            assert_eq!(f.review.shows_whole(&a), back, "{what}");

            if open {
                f.act(Action::OpenWhole(a.clone()));
                assert_eq!(f.review.selected.as_ref(), Some(&a), "{what}");
                assert_eq!(f.review.shown(), std::slice::from_ref(&a), "{what}");
                assert!(!f.review.review_all, "{what}");
                assert!(f.review.compare.is_none(), "{what}");
                assert_eq!(f.review.shows_whole(&a), !back, "{what}");
                assert!(f.review.diff(&a).is_some(), "{what}");
                assert_eq!(f.review.is_whole(&a), !back, "{what}");
                assert_eq!(f.review.take_scroll(&a), !back, "{what}");
            } else {
                f.act(Action::ToggleWhole(a.clone()));
                assert_eq!(f.review.selected.as_ref(), Some(&other), "{what}");
                assert_eq!(f.review.review_all, all, "{what}");
                assert_eq!(f.review.compare.is_some(), compare, "{what}");
                assert_eq!(f.review.is_whole(&a), !whole, "{what}");
            }
            assert!(!f.review.take_scroll(&a), "once: {what}");
        }
    }
}

#[test]
fn the_scroll_waits_for_its_own_file_only() {
    let cases: [fn(String, String) -> Vec<Action>; 4] = [
        |_, b| vec![Action::Select(b)],
        |_, _| vec![Action::ToggleReviewAll],
        |a, _| vec![Action::ToggleWhole(a)],
        |a, _| vec![Action::OpenWhole(a)],
    ];
    for (case, then) in cases.into_iter().enumerate() {
        let mut f = Fixture::with(&["a", "b"]);
        let (a, b) = (f.id("a"), f.id("b"));
        f.act(Action::OpenWhole(a.clone()));
        assert!(!f.review.take_scroll(&b));
        for action in then(a.clone(), b) {
            f.act(action);
        }
        f.act(Action::Select(a.clone()));
        assert!(!f.review.take_scroll(&a), "case {case}");
    }
    // A reload keeps it, and an id that is not listed does nothing.
    let mut f = Fixture::with(&["a"]);
    let a = f.id("a");
    f.act(Action::OpenWhole(a.clone()));
    f.act(Action::Reload);
    f.act(Action::OpenWhole("gone".into()));
    assert!(!f.review.is_whole("gone"));
    assert!(f.review.take_scroll(&a));
}

#[test]
fn folds_stay_through_a_round_trip() {
    let mut f = Fixture::with(&["a"]);
    let a = f.id("a");
    f.act(Action::Select(a.clone()));
    f.act(Action::ToggleFold(a.clone(), 1));
    for action in [Action::ToggleWhole, Action::OpenWhole] {
        for want in [true, false] {
            f.act(action(a.clone()));
            assert_eq!(f.review.is_whole(&a), want);
            assert_eq!(f.review.open_folds[&a].len(), 1);
            assert!(f.review.open_folds[&a].contains(&1));
        }
    }
}

#[test]
fn a_file_stays_whole_while_its_entry_exists() {
    let mut f = Fixture::with(&["a", "b"]);
    let (a, b) = (f.id("a"), f.id("b"));
    f.act(Action::ToggleWhole(a.clone()));
    f.act(Action::ToggleWhole(b.clone()));

    // Acted on here or elsewhere, the entry only changes its list.
    f.act(Action::Select(a.clone()));
    f.act(Action::Act(Act::Accept, a.clone()));
    f.store.reject(&b, false).ok();
    f.act(Action::Reload);
    for tab in [Tab::Accepted, Tab::Rejected, Tab::Pending] {
        f.act(Action::Tab(tab));
    }
    assert!(f.review.is_whole(&a) && f.review.is_whole(&b));

    // Gone, then back: changes only.
    let home = f.dir.path().join("home");
    let dir = entry_dir(&home, &a).unwrap();
    let aside = f.dir.path().join("aside");
    fs::rename(&dir, &aside).unwrap();
    f.act(Action::Reload);
    assert!(!f.review.is_whole(&a) && f.review.is_whole(&b));
    fs::rename(&aside, &dir).unwrap();
    f.act(Action::Reload);
    assert_eq!(f.id("a"), a);
    assert!(!f.review.is_whole(&a));
}

#[test]
fn an_archive_and_a_comparison_hold_the_set_too() {
    let mut f = Fixture::with(&["a"]);
    let a = f.id("a");
    let archive = f.store.clear(true, true).unwrap().archive.unwrap();
    f.act(Action::OpenArchive(archive));
    f.act(Action::OpenWhole(a.clone()));
    f.act(Action::Reload);
    assert!(f.review.is_whole(&a));
    f.act(Action::CloseArchive);
    f.act(Action::Reload);
    assert!(!f.review.is_whole(&a));

    let mut f = Fixture::with(&["a"]);
    let a = f.id("a");
    f.act(Action::Select(a.clone()));
    fs::write(f.dir.path().join("repo/a"), "mine\n").unwrap();
    f.act(Action::Act(Act::Reject, a.clone()));
    f.act(Action::Compare);
    assert!(f.review.compare.is_some());
    f.act(Action::ToggleWhole(a.clone()));
    assert!(f.review.is_whole(&a) && f.review.compare.is_some());
    f.act(Action::Cancel);
    assert!(f.review.is_whole(&a));
}
