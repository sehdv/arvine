//! The edit review screen's state, driven with its jobs against a real store.

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use arvine::edit_review::{run, Act, Action, Ask, Done, EditReview, File, Job, Tab};
use arvine_mux::edits::{Content, EditContext, EditStore, MAX_CONTENT_BYTES};
use arvine_mux::file_tree::FileStatus;
use arvine_mux::text_diff::{FileDiff, Row};
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    store: EditStore,
    review: EditReview,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let review = EditReview::new(true, true);
        Self { dir, store, review }
    }

    /// Files changed from "old" to "new", loaded.
    fn with(names: &[&str]) -> Self {
        let mut f = Self::new();
        for name in names {
            f.edit(name, Some("old\n"), Some("new\n"));
        }
        f.act(Action::Reload);
        f
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join("repo").join(name)
    }

    fn put(&self, name: &str, text: Option<&str>) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        match text {
            Some(text) => fs::write(path, text).unwrap(),
            None => drop(fs::remove_file(path)),
        }
    }

    fn begin(&self, name: &str) {
        self.store.begin_edit(&context(), &self.path(name)).unwrap();
    }

    fn edit(&self, name: &str, old: Option<&str>, new: Option<&str>) {
        self.put(name, old);
        self.edit_again(name, new);
    }

    fn edit_again(&self, name: &str, new: Option<&str>) {
        self.begin(name);
        self.put(name, new);
        self.store
            .finish_edit(&context(), &self.path(name))
            .unwrap();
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

    fn select(&mut self, name: &str) {
        self.act(Action::Select(self.id(name)));
    }

    fn press(&mut self, act: Act, name: &str) {
        self.act(Action::Act(act, self.id(name)));
    }

    fn asks(&self) -> bool {
        matches!(self.review.ask, Some(Ask::Conflict(_)))
    }

    /// Text of the changed new lines in the comparison.
    fn compared(&self) -> Vec<String> {
        let compare = self.review.compare.as_ref().expect("comparison open");
        changed(compare.diff.as_ref().expect("comparison loaded"))
    }

    /// What was accepted for a file.
    fn accepted(&self, name: &str) -> String {
        assert!(names(&self.review.accepted).contains(&name));
        match self.store.contents(&self.id(name)).unwrap().proposed {
            Some(Content::Bytes(bytes)) => String::from_utf8(bytes).unwrap(),
            other => panic!("expected bytes, got {other:?}"),
        }
    }

    /// Name of the selected file.
    fn selected(&self) -> Option<&str> {
        let id = self.review.selected.as_ref()?;
        let file = self.review.files().iter().find(|f| f.item.id == *id);
        Some(&file.expect("selection is listed").path)
    }

    fn disk(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    fn status(&self) -> String {
        self.review.status().join(" | ")
    }

    /// Text of the changed new lines in the shown diff of a file.
    fn new_lines(&self, name: &str) -> Vec<String> {
        changed(self.review.diff(&self.id(name)).expect("diff loaded"))
    }
}

fn context() -> EditContext {
    EditContext {
        agent: "agent".into(),
        workspace: 1,
        pane: 2,
    }
}

fn changed(diff: &Result<FileDiff, String>) -> Vec<String> {
    let Ok(FileDiff::Text(text)) = diff else {
        panic!("expected text, got {diff:?}");
    };
    let rows = text.rows(&Default::default());
    rows.into_iter()
        .filter_map(|row| match row {
            Row::Pair { new, changed, .. } if changed => new.map(|l| l.text),
            _ => None,
        })
        .collect()
}

fn names(files: &[File]) -> Vec<&str> {
    let mut names: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
    names.sort();
    names
}

#[test]
fn a_load_gives_status_counts_and_names() {
    let mut f = Fixture::new();
    f.edit("added", None, Some("a\nb\n"));
    f.edit("deleted", Some("a\n"), None);
    f.edit("modified", Some("a\nb\n"), Some("a\nc\nd\n"));
    f.act(Action::Reload);
    let mut got: Vec<_> = f.review.pending.iter().collect();
    got.sort_by_key(|file| &file.path);
    let got: Vec<_> = got
        .iter()
        .map(|file| (file.status.clone(), file.added, file.removed))
        .collect();
    use FileStatus::*;
    assert_eq!(got, [(Added, 2, 0), (Deleted, 0, 1), (Modified, 2, 1)]);
    let file = &f.review.pending[0];
    assert_eq!((&*file.repo, &*file.worktree), ("repo", "repo"));
    assert_eq!(f.review.selected, None);
}

#[test]
fn counts_are_reused_until_the_entry_changes() {
    let mut f = Fixture::with(&["a"]);
    // Content files only: with a cached count they are not read again.
    let entry = f.dir.path().join("home/review").join(f.id("a"));
    for file in fs::read_dir(entry).unwrap() {
        let path = file.unwrap().path();
        if fs::read(&path).unwrap() == b"new\n" {
            fs::write(path, "x\ny\nz\n").unwrap();
        }
    }
    f.act(Action::Reload);
    assert_eq!(f.review.pending[0].added, 1);
    f.edit_again("a", Some("1\n2\n"));
    f.act(Action::Reload);
    assert_eq!(f.review.pending[0].added, 2);
}

#[test]
fn an_edit_without_a_recorded_result_shows_the_disk() {
    let mut f = Fixture::new();
    f.put("a", Some("old\n"));
    f.begin("a");
    f.put("a", Some("half\n"));
    f.act(Action::Reload);
    f.select("a");
    assert_eq!(f.new_lines("a"), ["half"]);
    f.put("a", Some("half\nmore\n"));
    f.act(Action::Reload);
    assert_eq!(f.new_lines("a"), ["half", "more"]);
    assert_eq!(f.review.pending[0].added, 2);
}

#[test]
fn a_linked_worktree_shows_its_repository() {
    let mut f = Fixture::new();
    let main = f.dir.path().join("main");
    fs::create_dir(&main).unwrap();
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command.args(["-c", "user.name=t", "-c", "user.email=t@t"]);
        command.args(["-c", "commit.gpgsign=false"]);
        let out = command.args(args).current_dir(&main).output().unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&["worktree", "add", "-q", "-b", "topic", "../repo/linked"]);
    f.edit("linked/a", Some("1"), Some("2"));
    // A relative link, a submodule and an unreadable link.
    fs::create_dir_all(f.path("inner")).unwrap();
    fs::create_dir_all(f.path(".git/worktrees/inner")).unwrap();
    f.put("inner/.git", Some("gitdir: ../.git/worktrees/inner\n"));
    f.edit("inner/b", Some("1"), Some("2"));
    f.put("sub/.git", Some("gitdir: ../.git/modules/sub\n"));
    f.edit("sub/c", Some("1"), Some("2"));
    f.put("odd/.git", Some("nonsense"));
    f.edit("odd/d", Some("1"), Some("2"));
    f.act(Action::Reload);
    let mut got: Vec<_> = f.review.pending.iter().collect();
    got.sort_by_key(|file| &file.path);
    let got: Vec<_> = got.iter().map(|x| (&*x.repo, &*x.worktree)).collect();
    let want = [
        ("main", "linked"),
        ("repo", "inner"),
        ("sub", "sub"),
        ("odd", "odd"),
    ];
    assert_eq!(got, want);
}

#[test]
fn accepting_moves_on_in_tree_order() {
    // The tree lists folders first: d/x, a, b.
    let mut f = Fixture::with(&["a", "b", "d/x"]);
    f.act(Action::Tab(Tab::Pending));
    let first = f.selected().unwrap().replace('\\', "/");
    assert_eq!(first, "d/x");
    f.select("a");
    f.press(Act::Accept, "a");
    assert_eq!(f.selected(), Some("b"));
    assert_eq!(f.new_lines("b"), ["new"]);
    f.press(Act::Accept, "b");
    assert!(f.selected().unwrap().starts_with('d'));
    let last = f.review.selected.clone().unwrap();
    f.act(Action::Act(Act::Accept, last));
    assert_eq!(f.selected(), None);
    assert_eq!(f.review.accepted.len(), 3);
}

#[test]
fn without_auto_advance_the_selection_stays_empty() {
    let mut f = Fixture::with(&["a", "b", "c"]);
    f.review.auto_advance = false;
    f.select("a");
    f.press(Act::Accept, "a");
    assert_eq!(f.review.selected, None);
    assert_eq!(names(&f.review.pending), ["b", "c"]);
}

#[test]
fn acting_on_another_row_keeps_the_selection() {
    let mut f = Fixture::with(&["a", "b", "c"]);
    f.select("a");
    f.press(Act::Reject, "b");
    assert_eq!(f.selected(), Some("a"));
}

#[test]
fn a_load_that_overlaps_an_action_does_not_undo_it() {
    let mut f = Fixture::with(&["a", "b"]);
    f.select("a");
    let before = f.review.handle(Action::Reload).remove(0);
    let before = run(before, &f.store);
    let accept = f.review.handle(Action::Act(Act::Accept, f.id("a")));
    let accepted = run(accept.into_iter().next().unwrap(), &f.store);
    // Ran after the store accepted, but arrives before the action's result.
    let during = f.review.handle(Action::Reload).remove(0);
    let during = run(during, &f.store);
    assert!(f.review.finish(during).is_empty());
    let next = f.review.finish(accepted);
    assert!(f.review.finish(before).is_empty());
    assert_eq!(names(&f.review.pending), ["b"]);
    f.drive(next);
    assert_eq!(f.selected(), Some("b"));
    assert_eq!(names(&f.review.accepted), ["a"]);
}

#[test]
fn reject_reapply_and_revert_round_trip() {
    let mut f = Fixture::with(&["a", "b"]);
    f.press(Act::Reject, "a");
    f.press(Act::Reject, "b");
    assert_eq!(f.disk("a"), "old\n");
    f.act(Action::Tab(Tab::Rejected));
    assert_eq!(f.selected(), Some("a"));
    f.press(Act::Reapply, "a");
    assert_eq!(f.selected(), Some("b"));
    assert_eq!(f.disk("a"), "new\n");
    assert_eq!(names(&f.review.pending), ["a"]);
    f.act(Action::Tab(Tab::Pending));
    f.press(Act::Accept, "a");
    f.act(Action::Tab(Tab::Accepted));
    f.press(Act::Revert, "a");
    assert_eq!(f.disk("a"), "new\n");
    f.act(Action::Tab(Tab::Pending));
    assert_eq!(f.new_lines("a"), ["new"]);
    f.press(Act::Reject, "a");
    assert_eq!(f.disk("a"), "old\n");
}

#[test]
fn a_reload_keeps_selection_and_folds() {
    let mut f = Fixture::with(&["a", "d/x"]);
    f.select("a");
    let folder = f.review.rows()[2].key.clone();
    f.act(Action::ToggleFolder(folder));
    let rows = f.review.rows();
    f.act(Action::ToggleFold(f.id("a"), 1));
    f.act(Action::Reload);
    assert_eq!(f.selected(), Some("a"));
    assert_eq!(f.review.rows(), rows);
    assert!(f.review.open_folds[&f.id("a")].contains(&1));

    f.edit_again("a", Some("newer\n"));
    f.act(Action::Reload);
    assert_eq!(f.new_lines("a"), ["newer"]);

    // Accepted from elsewhere: nothing else gets selected.
    f.store.accept(&f.id("a"), None).unwrap();
    f.act(Action::Reload);
    assert_eq!(f.review.selected, None);
}

#[test]
fn a_conflict_can_be_compared_then_forced() {
    let mut f = Fixture::with(&["a", "b"]);
    f.select("a");
    f.put("a", Some("mine\n"));
    f.press(Act::Reject, "a");
    let Some(Ask::Conflict(conflict)) = f.review.ask.clone() else {
        panic!("expected a warning");
    };
    assert_eq!((conflict.act, &*conflict.name), (Act::Reject, "a"));
    assert_eq!((f.disk("a").as_str(), f.selected()), ("mine\n", Some("a")));

    f.act(Action::Compare);
    let compare = f.review.compare.as_ref().unwrap();
    assert_eq!(changed(compare.diff.as_ref().unwrap()), ["mine"]);
    assert_eq!(f.review.ask, None);
    f.act(Action::Confirm);
    assert!(f.review.compare.is_none());
    assert_eq!((f.disk("a").as_str(), f.selected()), ("old\n", Some("b")));
    let status = f.status();
    let kept = status.split(" is at ").nth(1).expect("says where");
    assert_eq!(fs::read_to_string(kept).unwrap(), "mine\n");
}

#[test]
fn cancelling_a_conflict_changes_nothing() {
    let mut f = Fixture::with(&["a"]);
    f.put("a", Some("mine\n"));
    f.press(Act::Reject, "a");
    f.act(Action::Cancel);
    f.act(Action::Confirm);
    assert_eq!((f.review.ask.is_none(), &*f.disk("a")), (true, "mine\n"));
    assert_eq!(names(&f.review.pending), ["a"]);
}

#[test]
fn other_errors_become_a_status_line_and_reload() {
    let mut f = Fixture::with(&["a", "b"]);
    f.store.accept(&f.id("a"), None).unwrap();
    f.press(Act::Reject, "a");
    assert!(f.status().starts_with("Reject a: "), "{}", f.status());
    assert_eq!(names(&f.review.pending), ["b"]);
    assert_eq!(names(&f.review.accepted), ["a"]);
}

#[test]
fn late_diffs_are_dropped() {
    let mut f = Fixture::with(&["a", "b"]);
    let run_all = |f: &Fixture, jobs: Vec<Job>| -> Vec<Done> {
        jobs.into_iter().map(|job| run(job, &f.store)).collect()
    };
    let jobs = f.review.handle(Action::Select(f.id("a")));
    let of_a = run_all(&f, jobs);
    f.select("b");
    for done in of_a {
        f.review.finish(done);
    }
    assert!(f.review.diff(&f.id("a")).is_none());

    let jobs = f.review.handle(Action::Select(f.id("a")));
    let old = run_all(&f, jobs);
    f.edit_again("a", Some("newer\n"));
    f.act(Action::Reload);
    for done in old {
        f.review.finish(done);
    }
    assert_eq!(f.new_lines("a"), ["newer"]);
}

#[test]
fn a_double_press_runs_one_job() {
    let mut f = Fixture::with(&["a", "b"]);
    let press = Action::Act(Act::Accept, f.id("a"));
    let first = f.review.handle(press.clone());
    assert_eq!(first.len(), 1);
    assert!(f.review.handle(press).is_empty());
    assert_eq!(
        f.review.handle(Action::Act(Act::Accept, f.id("b"))).len(),
        1
    );
    f.drive(first);
}

#[test]
fn review_all_covers_every_pending_file_and_ends_by_itself() {
    let mut f = Fixture::with(&["a", "b", "c"]);
    f.review.auto_advance = false;
    f.act(Action::ToggleReviewAll);
    let ids = ["a", "b", "c"].map(|name| f.id(name));
    assert_eq!(f.review.shown(), ids);
    assert!(ids.iter().all(|id| f.review.diff(id).is_some()));
    assert_eq!(f.selected(), Some("a"));
    f.select("b");
    f.press(Act::Accept, "b");
    assert_eq!(f.selected(), Some("c"));
    f.press(Act::Reject, "c");
    assert!(f.review.review_all);
    f.press(Act::Accept, "a");
    assert!(!f.review.review_all);
    f.act(Action::ToggleReviewAll);
    assert!(!f.review.review_all);
}

#[test]
fn clearing_asks_only_while_changes_are_pending() {
    let mut f = Fixture::with(&["a", "b"]);
    f.press(Act::Accept, "a");
    f.act(Action::ClearSession);
    assert_eq!(f.review.ask, Some(Ask::Clear { pending: 1 }));
    f.act(Action::Cancel);
    assert_eq!(f.review.pending.len(), 1);
    f.act(Action::ClearSession);
    f.act(Action::Confirm);
    assert!(f.review.pending.is_empty() && f.review.accepted.is_empty());
    assert_eq!((f.review.archives.len(), &*f.disk("b")), (1, "new\n"));

    f.edit("c", Some("1"), Some("2"));
    f.act(Action::Reload);
    f.press(Act::Accept, "c");
    f.begin("d");
    f.act(Action::ClearSession);
    assert_eq!(f.review.ask, None);
    assert_eq!(f.review.archives.len(), 2);
    assert!(f.status().contains("not cleared: 1"), "{}", f.status());
}

#[test]
fn clearing_asks_when_a_change_arrived_unseen() {
    let mut f = Fixture::with(&[]);
    f.edit("a", Some("1"), Some("2"));
    f.act(Action::ClearSession);
    assert_eq!(f.review.ask, Some(Ask::Clear { pending: 1 }));
    assert_eq!(names(&f.review.pending), ["a"]);
}

#[test]
fn a_said_message_is_replaced_by_the_next_one_or_the_next_action() {
    let mut f = Fixture::with(&["a", "b"]);
    f.review.say("a: one".into());
    f.review.say("a: two".into());
    assert_eq!(f.review.status(), ["a: two"]);
    f.act(Action::Reload);
    assert_eq!(f.review.status(), ["a: two"], "a reload is not the user's");
    f.press(Act::Accept, "a");
    assert_eq!(f.review.status(), ["Accepted a"]);
    f.review.say("b: three".into());
    f.review.say(String::new());
    assert!(f.review.status().is_empty(), "{}", f.status());
}

#[test]
fn with_history_off_clearing_deletes() {
    let mut f = Fixture::with(&["a"]);
    f.review.keep_history = false;
    f.act(Action::ClearSession);
    f.act(Action::Confirm);
    assert!(f.review.pending.is_empty() && f.review.archives.is_empty());
    assert!(f.status().contains("nothing was kept"));
}

#[test]
fn archives_are_view_only_and_can_be_deleted() {
    let mut f = Fixture::with(&["a"]);
    for name in ["b", "c"] {
        f.act(Action::ClearSession);
        f.act(Action::Confirm);
        f.edit(name, Some("old\n"), Some("new\n"));
        f.act(Action::Reload);
    }
    let [newest, oldest] = [0, 1].map(|i| f.review.archives[i].id.clone());
    f.act(Action::OpenArchive(oldest));
    assert_eq!(f.selected(), Some("a"));
    let id = f.review.selected.clone().unwrap();
    assert_eq!(changed(f.review.diff(&id).unwrap()), ["new"]);
    for act in [Act::Accept, Act::Reject, Act::Reapply, Act::Revert] {
        assert!(f.review.handle(Action::Act(act, id.clone())).is_empty());
    }

    f.act(Action::DeleteArchive(newest));
    assert_eq!(f.selected(), Some("a"));
    f.act(Action::DeleteArchive(f.review.archives[0].id.clone()));
    assert!(f.review.archive.is_none() && f.review.archives.is_empty());
    assert_eq!(f.review.selected, None);

    f.act(Action::ClearSession);
    f.act(Action::Confirm);
    f.act(Action::DeleteAllArchives);
    assert_eq!(
        (&f.review.ask, f.review.archives.len()),
        (&Some(Ask::DeleteArchives), 1)
    );
    f.act(Action::Confirm);
    assert!(f.review.archives.is_empty());
}

#[test]
fn unreadable_entries_give_one_line() {
    let mut f = Fixture::with(&["a"]);
    for name in ["x", "y"] {
        fs::create_dir(f.dir.path().join("home/review").join(name)).unwrap();
    }
    f.act(Action::Reload);
    assert_eq!(f.review.status(), ["Entries that could not be read: 2"]);
    assert_eq!(names(&f.review.pending), ["a"]);
}

#[test]
fn an_accept_after_a_rewrite_is_compared_and_takes_what_was_compared() {
    let mut f = Fixture::with(&["a"]);
    f.select("a");
    f.edit_again("a", Some("new\nunseen\n"));
    f.press(Act::Accept, "a");
    assert!(f.asks());
    assert_eq!(names(&f.review.pending), ["a"]);
    f.act(Action::Compare);
    // Against what was shown, not against the entry, which has the rewrite by now.
    assert_eq!(f.compared(), ["unseen"]);

    f.put("a", Some("new\nunseen\nagain\n"));
    f.act(Action::Confirm);
    assert!(f.asks());
    f.act(Action::Compare);
    assert_eq!(f.compared(), ["again"]);
    f.act(Action::Confirm);
    assert_eq!(f.accepted("a"), "new\nunseen\nagain\n");
}

#[test]
fn confirming_an_accept_without_a_comparison_takes_the_disk() {
    let mut f = Fixture::with(&["a"]);
    f.select("a");
    f.put("a", Some("one\n"));
    f.press(Act::Accept, "a");
    f.put("a", Some("two\n"));
    f.act(Action::Confirm);
    assert_eq!(f.accepted("a"), "two\n");
}

#[test]
fn a_comparison_still_loading_cannot_be_confirmed() {
    let mut f = Fixture::with(&["a"]);
    f.put("a", Some("one\n"));
    f.press(Act::Accept, "a");
    let loading = f.review.handle(Action::Compare);
    assert!(f.review.handle(Action::Confirm).is_empty());
    assert!(f.status().contains("not shown yet"), "{}", f.status());
    f.drive(loading);
    f.act(Action::Confirm);
    assert_eq!(f.accepted("a"), "one\n");
}

/// "a" in the state that offers `act`, changed by the user since, with the comparison of the
/// question asked for and not loaded yet.
fn comparing(act: Act) -> (Fixture, Vec<Job>) {
    let mut f = Fixture::with(&["a"]);
    match act {
        Act::Reapply => f.press(Act::Reject, "a"),
        Act::Revert => f.press(Act::Accept, "a"),
        Act::Accept | Act::Reject => {}
    }
    f.act(Action::Tab(act.tab()));
    f.put("a", Some("mine\n"));
    f.press(act, "a");
    assert!(f.asks(), "{act:?}: {}", f.status());
    let loading = f.review.handle(Action::Compare);
    (f, loading)
}

#[test]
fn a_comparison_that_is_not_shown_confirms_no_act() {
    // The act, and what it leaves on disk once confirmed.
    for (act, left) in [
        (Act::Reject, "old\n"),
        (Act::Reapply, "new\n"),
        (Act::Revert, "mine\n"),
        (Act::Accept, "mine\n"),
    ] {
        for failed in [false, true] {
            let case = format!("{act:?}, failed {failed}");
            let (mut f, mut loading) = comparing(act);
            if failed {
                // A folder in the file's place leaves nothing to compare with.
                fs::remove_file(f.path("a")).unwrap();
                fs::create_dir(f.path("a")).unwrap();
                f.drive(std::mem::take(&mut loading));
                fs::remove_dir(f.path("a")).unwrap();
                f.put("a", Some("mine\n"));
            }

            f.act(Action::Confirm);
            let said = f.status();
            assert!(said.contains(act.label()), "{case}: {said}");
            assert!(said.contains("not shown yet"), "{case}: {said}");
            assert_eq!(f.disk("a"), "mine\n", "{case}");
            assert!(f.review.compare.is_some(), "{case}");
            assert_eq!(f.review.files().len(), 1, "{case}");

            if failed {
                // The question can be had again and answered without comparing. An accept needs
                // none: the file is on screen as it now is.
                f.act(Action::Cancel);
                f.press(act, "a");
                assert_eq!(f.asks(), act != Act::Accept, "{case}: {}", f.status());
            } else {
                f.drive(loading);
            }
            f.act(Action::Confirm);
            assert_eq!(f.disk("a"), left, "{case}");
            assert!(f.review.files().is_empty(), "{case}: {}", f.status());
        }
    }
}

#[test]
fn cancelling_an_accept_leaves_the_new_content_on_screen() {
    let mut f = Fixture::with(&["a"]);
    f.select("a");
    f.put("a", Some("unrecorded\n"));
    f.press(Act::Accept, "a");
    f.act(Action::Cancel);
    assert_eq!(f.new_lines("a"), ["unrecorded"]);
    f.put("a", Some("later\n"));
    f.act(Action::Reload);
    assert_eq!(f.new_lines("a"), ["later"]);
    f.press(Act::Accept, "a");
    assert_eq!(f.accepted("a"), "later\n");
}

#[test]
fn a_file_never_opened_is_accepted_as_it_was_counted() {
    let mut f = Fixture::with(&["a", "b"]);
    f.press(Act::Accept, "a");
    assert_eq!(f.accepted("a"), "new\n");
    f.edit_again("b", Some("unseen\n"));
    f.press(Act::Accept, "b");
    assert!(f.asks());
    f.act(Action::Compare);
    assert_eq!(f.compared(), ["unseen"]);
    f.act(Action::Confirm);
    assert_eq!(f.accepted("b"), "unseen\n");
}

/// The list is loaded again; returns the diffs it asks for, not yet run.
fn reload_keeping_diffs(f: &mut Fixture) -> Vec<Job> {
    let load = f.review.handle(Action::Reload).remove(0);
    f.review.finish(run(load, &f.store))
}

#[test]
fn a_rewrite_of_a_shown_diff_is_accepted_once_the_new_diff_has_loaded() {
    for review_all in [false, true] {
        let mut f = Fixture::with(&["a", "b"]);
        if review_all {
            f.act(Action::ToggleReviewAll);
        } else {
            f.select("a");
        }
        // Rewritten again before the first new diff arrived.
        let mut loading = Vec::new();
        for new in ["one\n", "two\n"] {
            f.edit_again("a", Some(new));
            loading.extend(reload_keeping_diffs(&mut f));
        }
        f.press(Act::Accept, "a");
        assert!(f.status().contains("not shown yet"), "{}", f.status());

        f.drive(loading);
        assert_eq!(f.new_lines("a"), ["two"]);
        f.press(Act::Accept, "a");
        assert_eq!(f.accepted("a"), "two\n");
    }
}

#[test]
fn a_new_diff_that_failed_is_loaded_again_before_the_accept() {
    let mut f = Fixture::with(&["a"]);
    f.select("a");
    f.edit_again("a", Some("two\n"));
    let Some(Job::Diff { entry, .. }) = reload_keeping_diffs(&mut f).pop() else {
        panic!("no diff asked for");
    };
    let failed = Done::Diff {
        archive: None,
        entry: Box::new(entry),
        diff: Err("the file could not be read".into()),
        seen: None,
        live: false,
    };
    f.review.finish(failed);
    f.press(Act::Accept, "a");
    assert!(f.status().contains("not shown yet"), "{}", f.status());

    // The refusal asked for the diff again.
    assert_eq!(f.new_lines("a"), ["two"]);
    f.press(Act::Accept, "a");
    assert_eq!(f.accepted("a"), "two\n");
}

#[test]
fn a_file_put_back_on_screen_is_accepted_only_once_its_diff_has_loaded() {
    // `leave` takes "a" off screen; after its rewrite, `back` shows it without running its diff.
    type Leave = fn(&mut Fixture);
    type Back = fn(&mut Fixture) -> Vec<Job>;
    let cases: [(&str, Leave, Back); 5] = [
        (
            "another file",
            |f| {
                f.select("a");
                f.select("b");
            },
            |f| f.review.handle(Action::Select(f.id("a"))),
        ),
        (
            "another tab",
            |f| {
                f.select("a");
                f.act(Action::Tab(Tab::Accepted));
            },
            |f| f.review.handle(Action::Tab(Tab::Pending)),
        ),
        (
            "review all turned on again",
            |f| {
                f.act(Action::ToggleReviewAll);
                f.act(Action::ToggleReviewAll);
                f.select("b");
            },
            |f| f.review.handle(Action::ToggleReviewAll),
        ),
        (
            "never opened",
            |_| {},
            |f| f.review.handle(Action::Select(f.id("a"))),
        ),
        (
            "moved on to from an accepted file",
            |f| {
                f.select("a");
                f.select("b");
            },
            |f| {
                let accept = f
                    .review
                    .handle(Action::Act(Act::Accept, f.id("b")))
                    .remove(0);
                let done = run(accept, &f.store);
                f.review.finish(done)
            },
        ),
    ];
    let mut taken = Vec::new();
    for (case, leave, back) in cases {
        let mut f = Fixture::with(&["a", "b"]);
        leave(&mut f);
        f.edit_again("a", Some("two\n"));
        f.act(Action::Reload);
        let loading = back(&mut f);
        f.press(Act::Accept, "a");
        if !f.status().contains("not shown yet") {
            taken.push(case);
            continue;
        }

        f.drive(loading);
        assert_eq!(f.new_lines("a"), ["two"], "{case}");
        f.press(Act::Accept, "a");
        assert_eq!(f.accepted("a"), "two\n", "{case}");
    }
    assert!(taken.is_empty(), "accepted unseen: {taken:?}");
}

#[test]
fn a_file_that_could_not_be_read_is_shown_before_it_is_accepted() {
    let mut f = Fixture::new();
    f.begin("a");
    // A folder in its place: listed, but with nothing to count.
    fs::create_dir(f.path("a")).unwrap();
    f.act(Action::Reload);
    fs::remove_dir(f.path("a")).unwrap();
    f.put("a", Some("new\n"));
    f.press(Act::Accept, "a");
    assert!(f.status().contains("not shown yet"), "{}", f.status());
    assert_eq!(
        (f.selected(), f.new_lines("a")),
        (Some("a"), vec!["new".into()])
    );
    f.press(Act::Accept, "a");
    assert_eq!(f.accepted("a"), "new\n");
}

#[test]
fn review_all_accepts_each_file_as_it_was_shown() {
    let mut f = Fixture::with(&["a", "b", "c"]);
    f.act(Action::ToggleReviewAll);
    f.edit_again("b", Some("unseen\n"));
    f.press(Act::Accept, "a");
    assert_eq!(f.accepted("a"), "new\n");
    // Accepting a loaded the list again, so b is now shown as it is.
    assert_eq!(f.new_lines("b"), ["unseen"]);
    f.edit_again("c", Some("unseen\n"));
    f.press(Act::Accept, "c");
    assert!(f.asks());
    f.act(Action::Cancel);
    f.press(Act::Accept, "b");
    assert_eq!(f.accepted("b"), "unseen\n");
    assert_eq!(names(&f.review.pending), ["c"]);
}

#[test]
fn no_accept_from_the_list_takes_what_an_open_comparison_covers() {
    // Review all, the selected file, the compared one. "a" is rewritten behind the comparison.
    let mut taken = Vec::new();
    for (review_all, selected, compared) in [
        (false, "a", "a"),
        (false, "a", "b"),
        (false, "b", "a"),
        (true, "a", "a"),
        (true, "a", "b"),
    ] {
        let case = format!("review all {review_all}, on {selected}, comparing {compared}");
        let mut f = Fixture::with(&["a", "b"]);
        if review_all {
            f.act(Action::ToggleReviewAll);
        }
        f.select(selected);
        f.put(compared, Some("mine\n"));
        f.press(Act::Reject, compared);
        f.act(Action::Compare);
        assert!(f.review.compare.is_some(), "{case}");
        f.edit_again("a", Some("unseen\n"));
        f.act(Action::Reload);

        f.press(Act::Accept, "a");
        if !f.status().contains("not shown yet") {
            taken.push(case);
            continue;
        }
        assert!(f.review.compare.is_none(), "{case}");
        assert_eq!(f.selected(), Some("a"), "{case}");
        assert_eq!(f.new_lines("a"), ["unseen"], "{case}");
        f.press(Act::Accept, "a");
        assert_eq!(f.accepted("a"), "unseen\n", "{case}");
    }
    assert!(taken.is_empty(), "accepted unseen: {taken:?}");
}

#[test]
fn an_open_comparison_leaves_the_other_files_off_screen_to_the_list() {
    let mut f = Fixture::with(&["a", "b", "c"]);
    f.select("a");
    f.put("b", Some("mine\n"));
    f.press(Act::Reject, "b");
    f.act(Action::Compare);
    f.press(Act::Accept, "c");
    assert_eq!(f.accepted("c"), "new\n");
    assert!(f.review.compare.is_some(), "{}", f.status());
}

/// "a" and "b" changed by the user in the state that offers `act`, one archive under History,
/// and the comparison of the question about "a" loaded.
fn comparing_one_of_two(act: Act) -> Fixture {
    let mut f = Fixture::with(&["z"]);
    f.act(Action::ClearSession);
    f.act(Action::Confirm);
    f.edit("a", Some("old\n"), Some("new\n"));
    f.edit("b", Some("old\n"), Some("new\n"));
    f.act(Action::Reload);
    if act == Act::Revert {
        f.press(Act::Accept, "a");
        f.press(Act::Accept, "b");
        f.act(Action::Tab(Tab::Accepted));
    }
    f.put("a", Some("mine\n"));
    f.put("b", Some("mine\n"));
    f.press(act, "a");
    f.act(Action::Compare);
    assert_eq!(f.compared(), ["mine"]);
    f
}

/// The open question, by its kind and what it is about.
fn asked(f: &Fixture) -> String {
    match &f.review.ask {
        Some(Ask::Conflict(target)) => format!("conflict on {}", target.name),
        Some(Ask::Clear { pending }) => format!("clear of {pending}"),
        Some(Ask::DeleteArchives) => "delete history".into(),
        None => "nothing".into(),
    }
}

/// Each listed file with what the disk holds, list by list, and the number of archives.
fn everything(f: &mut Fixture) -> String {
    f.act(Action::Reload);
    let lists = [&f.review.pending, &f.review.accepted, &f.review.rejected].map(|files| {
        let files = files.iter().map(|file| (&file.path, f.disk(&file.path)));
        files.collect::<Vec<_>>()
    });
    format!("{lists:?}, archives {}", f.review.archives.len())
}

#[test]
fn raising_a_question_closes_the_comparison() {
    type Raise = fn(&mut Fixture);
    let by_store: Raise = |f| {
        // Nothing is listed as pending, so the clear runs, and the store finds a change.
        f.edit("c", Some("old\n"), Some("new\n"));
        f.act(Action::ClearSession);
    };
    // The compared act, what raises the question, and the question.
    let cases: [(Act, Raise, &str); 5] = [
        (Act::Reject, |f| f.press(Act::Reject, "b"), "conflict on b"),
        (Act::Reject, |f| f.press(Act::Reject, "a"), "conflict on a"),
        (Act::Reject, |f| f.act(Action::ClearSession), "clear of 2"),
        (Act::Revert, by_store, "clear of 1"),
        (
            Act::Reject,
            |f| f.act(Action::DeleteAllArchives),
            "delete history",
        ),
    ];
    for (act, raise, question) in cases {
        let mut f = comparing_one_of_two(act);
        raise(&mut f);
        assert_eq!(asked(&f), question, "{}", f.status());
        assert!(f.review.compare.is_none(), "{question}");
        // Only a conflict has something to compare: no comparison opens beside the others.
        if !question.starts_with("conflict") {
            f.act(Action::Compare);
            assert!(f.review.compare.is_none(), "{question}");
            assert_eq!(asked(&f), question);
        }

        let before = everything(&mut f);
        f.act(Action::Cancel);
        // No button of the closed comparison is left to confirm anything.
        f.act(Action::Confirm);
        assert_eq!(asked(&f), "nothing", "{question}");
        assert!(f.review.compare.is_none(), "{question}");
        assert_eq!(everything(&mut f), before, "{question}");
    }
}

#[test]
fn deleting_an_empty_history_leaves_the_comparison_open() {
    let mut f = Fixture::with(&["a"]);
    f.put("a", Some("mine\n"));
    f.press(Act::Reject, "a");
    f.act(Action::Compare);
    f.act(Action::DeleteAllArchives);
    assert_eq!(asked(&f), "nothing");
    assert_eq!(f.compared(), ["mine"]);
}

#[test]
fn a_change_made_after_an_edit_that_changed_nothing_is_shown() {
    let mut f = Fixture::new();
    f.edit("a", Some("old\n"), Some("old\n"));
    for text in ["one\n", "one\ntwo\n"] {
        f.put("a", Some(text));
        f.act(Action::Reload);
        f.select("a");
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(f.new_lines("a"), lines);
        assert_eq!(f.review.pending[0].added, lines.len());
    }
    f.press(Act::Accept, "a");
    assert_eq!(f.accepted("a"), "one\ntwo\n");
}

#[test]
fn a_file_over_the_limit_without_a_recorded_result_can_be_accepted() {
    let mut f = Fixture::new();
    f.begin("a");
    f.put("a", Some(&"x".repeat(MAX_CONTENT_BYTES as usize + 1)));
    f.act(Action::Reload);
    f.press(Act::Accept, "a");
    assert_eq!(names(&f.review.accepted), ["a"], "{}", f.status());
}

/// Clears the session and returns the new archive with its one entry's id.
fn archive_of(f: &Fixture, name: &str, new: &str) -> (String, String) {
    f.edit(name, Some("old\n"), Some(new));
    let id = f.store.list().unwrap().pending[0].id.clone();
    let archive = f.store.clear(true, true).unwrap().archive.unwrap();
    (archive, id)
}

fn proposed(f: &Fixture, archive: &str, id: &str) -> Option<Content> {
    let contents = f.store.history_contents(archive, id).ok()?;
    contents.proposed
}

#[test]
fn an_archive_entry_is_read_by_its_own_ids_only() {
    let f = Fixture::new();
    let (first, a) = archive_of(&f, "a", "one\n");
    let (second, b) = archive_of(&f, "b", "two\n");
    for (archive, id, text) in [(&first, &a, "one\n"), (&second, &b, "two\n")] {
        assert_eq!(proposed(&f, archive, id), Some(Content::Bytes(text.into())));
    }
    let up = format!("../{first}/{a}");
    for id in [&b, "..", &up, "a/b", "a\\b", "", "deleted-x"] {
        assert!(
            f.store.history_contents(&first, id).is_err(),
            "entry {id:?}"
        );
    }
    // A half deleted archive, and a folder that is not named like one.
    let history = f.dir.path().join("home/history");
    let doomed = format!("deleted-{first}");
    fs::rename(history.join(&first), history.join(&doomed)).unwrap();
    fs::create_dir_all(history.join("plain").join(&a)).unwrap();
    let up = format!("{second}/../{second}");
    for archive in [&doomed, &first, "plain", "..", "", &up] {
        let got = f.store.history_contents(archive, &b);
        assert!(got.is_err(), "archive {archive:?}");
        assert!(
            f.store.history_delete(archive).is_err(),
            "delete {archive:?}"
        );
    }
    assert!(proposed(&f, &second, &b).is_some());
}

#[test]
fn a_damaged_entry_does_not_matter_to_its_siblings() {
    let f = Fixture::new();
    let (archive, id) = archive_of(&f, "a", "new\n");
    let dir = f.dir.path().join("home/history").join(&archive);
    fs::create_dir(dir.join("0bad")).unwrap();
    fs::write(dir.join("0bad/entry.json"), "not json").unwrap();
    assert!(proposed(&f, &archive, &id).is_some());
    assert!(f.store.history_contents(&archive, "0bad").is_err());
}

#[test]
fn opening_a_large_archive_grows_linearly() {
    // Copies one archived entry: making 1,000 through the store would be slow.
    let open = |count: usize| {
        let f = Fixture::new();
        let (archive, id) = archive_of(&f, "a", "new\n");
        let dir = f.dir.path().join("home/history").join(&archive);
        let files: Vec<_> = fs::read_dir(dir.join(&id))
            .unwrap()
            .map(|file| file.unwrap())
            .map(|file| (file.file_name(), fs::read(file.path()).unwrap()))
            .collect();
        for n in 1..count {
            let copy = format!("{n:016x}");
            fs::create_dir(dir.join(&copy)).unwrap();
            for (name, bytes) in &files {
                let bytes = match name.to_str() {
                    Some("entry.json") => {
                        let json = String::from_utf8(bytes.clone()).unwrap();
                        json.replace(&id, &copy).into_bytes()
                    }
                    _ => bytes.clone(),
                };
                fs::write(dir.join(&copy).join(name), bytes).unwrap();
            }
        }
        let start = std::time::Instant::now();
        let done = run(Job::OpenArchive(archive), &f.store);
        let took = start.elapsed();
        let Done::ArchiveOpened { result, .. } = done else {
            panic!("expected an archive");
        };
        let (files, skipped) = result.unwrap();
        assert_eq!((files.len(), skipped), (count, 0));
        assert!(files.iter().all(|file| file.added == 1));
        took
    };
    // Ten times the entries: about 10x when linear, about 100x when quadratic.
    let (small, large) = (open(100), open(1000));
    assert!(large < small * 40, "{small:?} for 100, {large:?} for 1000");
}

#[test]
fn choosing_a_tab_drops_the_last_message() {
    let mut f = Fixture::with(&["a"]);
    f.select("a");
    f.press(Act::Accept, "a");
    assert_eq!(f.review.status(), ["Accepted a"]);
    f.act(Action::Tab(Tab::Accepted));
    assert!(f.review.status().is_empty(), "{}", f.status());
}

#[test]
fn a_load_error_stays_until_a_load_succeeds() {
    let mut f = Fixture::new();
    let history = f.dir.path().join("home/history");
    fs::create_dir_all(history.parent().unwrap()).unwrap();
    fs::write(&history, "in the way").unwrap();
    f.act(Action::Reload);
    f.act(Action::Tab(Tab::Accepted));
    assert!(f.status().contains("could not be read"), "{}", f.status());
    fs::remove_file(&history).unwrap();
    f.act(Action::Reload);
    assert!(f.review.status().is_empty(), "{}", f.status());
}

#[test]
fn review_all_keeps_a_file_selected_when_a_reload_removes_it() {
    for (gone, next) in [("a", Some("b")), ("b", Some("c")), ("c", Some("b"))] {
        let mut f = Fixture::with(&["a", "b", "c"]);
        f.act(Action::ToggleReviewAll);
        f.select(gone);
        f.store.accept(&f.id(gone), None).unwrap();
        f.act(Action::Reload);
        assert_eq!(f.selected(), next, "{gone} removed");
    }
    let mut f = Fixture::with(&["a"]);
    f.act(Action::ToggleReviewAll);
    f.store.accept(&f.id("a"), None).unwrap();
    f.act(Action::Reload);
    assert_eq!((f.selected(), f.review.review_all), (None, false));
}

#[test]
fn review_all_skips_to_a_survivor_when_a_reload_removes_several_files_at_once() {
    for (gone, next) in [(["b", "c"], "d"), (["c", "d"], "b")] {
        let mut f = Fixture::with(&["a", "b", "c", "d"]);
        f.act(Action::ToggleReviewAll);
        f.select(gone[0]);
        for name in gone {
            f.store.accept(&f.id(name), None).unwrap();
        }
        f.act(Action::Reload);
        assert_eq!(f.selected(), Some(next), "{gone:?} removed");
    }
}

#[test]
fn the_comparison_shows_the_outside_change_that_a_reject_would_undo() {
    let mut f = Fixture::with(&["a"]);
    f.put("a", Some("new\nmine\n"));
    f.edit_again("a", Some("new\nmine\nagent\n"));
    f.act(Action::Reload);
    f.press(Act::Reject, "a");
    assert!(f.asks());
    f.act(Action::Compare);
    let shown = f.compared();
    assert!(shown.contains(&"mine".to_string()), "shown: {shown:?}");
}

#[test]
fn no_question_about_other_changes_has_a_comparison_without_them() {
    type Before = fn(&Fixture);
    let between = |f: &Fixture| {
        f.put("a", Some("new\nmine\n"));
        f.edit_again("a", Some("new\nmine\nagent\n"));
    };
    let cases: [(&str, Act, Before); 7] = [
        ("after the edit", Act::Reject, |f| {
            f.put("a", Some("new\nmine\n"));
        }),
        ("between two edits", Act::Reject, between),
        ("during a denied edit", Act::Reject, |f| {
            f.begin("a");
            f.put("a", Some("new\nmine\n"));
            f.edit_again("a", Some("new\nmine\nagent\n"));
        }),
        ("before a forced revert and an edit", Act::Reject, |f| {
            let id = f.id("a");
            f.store.accept(&id, None).unwrap();
            f.put("a", Some("new\nmine\n"));
            f.store.revert(&id, true).unwrap();
            f.edit_again("a", Some("new\nmine\nagent\n"));
        }),
        (
            "between two edits, rejected and re-applied",
            Act::Reject,
            |f| {
                f.put("a", Some("new\nmine\n"));
                f.edit_again("a", Some("new\nmine\nagent\n"));
                f.store.reject(&f.id("a"), true).unwrap();
                f.store.reapply(&f.id("a"), false).unwrap();
            },
        ),
        ("after the rejection", Act::Reapply, |f| {
            f.store.reject(&f.id("a"), false).unwrap();
            f.put("a", Some("old\nmine\n"));
        }),
        ("after the acceptance", Act::Revert, |f| {
            f.store.accept(&f.id("a"), None).unwrap();
            f.put("a", Some("new\nmine\n"));
        }),
    ];
    let mut hidden = Vec::new();
    for (case, act, before) in cases {
        let mut f = Fixture::with(&["a"]);
        before(&f);
        f.act(Action::Reload);
        f.act(Action::Tab(act.tab()));
        f.press(act, "a");
        assert!(f.asks(), "{case}: {}", f.status());
        f.act(Action::Compare);
        if !f.compared().contains(&"mine".to_string()) {
            hidden.push(case);
        }
    }
    assert!(hidden.is_empty(), "the change is not shown: {hidden:?}");
}

#[test]
fn a_reject_after_a_comparison_asks_again_when_the_file_changed_since() {
    let mut f = Fixture::with(&["a"]);
    f.put("a", Some("mine\n"));
    f.press(Act::Reject, "a");
    f.act(Action::Compare);
    assert_eq!(f.compared(), ["mine"]);
    f.put("a", Some("mine\nlater\n"));
    f.act(Action::Confirm);
    assert!(f.asks(), "{}", f.status());
    assert_eq!(f.disk("a"), "mine\nlater\n");
}

#[test]
fn no_confirmed_comparison_overwrites_what_it_did_not_show() {
    type Later = fn(&Fixture);
    let by_user: Later = |f| f.put("a", Some("mine\nlater\n"));
    let by_agent: Later = |f| f.edit_again("a", Some("mine\nlater\n"));
    let mut lost = Vec::new();
    for (act, later, who) in [
        (Act::Reject, by_user, "user"),
        (Act::Reject, by_agent, "agent"),
        (Act::Reapply, by_user, "user"),
        (Act::Reapply, by_agent, "agent"),
    ] {
        let mut f = Fixture::with(&["a"]);
        if act == Act::Reapply {
            f.press(Act::Reject, "a");
            f.act(Action::Tab(Tab::Rejected));
        }
        f.put("a", Some("mine\n"));
        f.press(act, "a");
        f.act(Action::Compare);
        assert_eq!(f.compared(), ["mine"]);
        later(&f);
        f.act(Action::Confirm);
        if f.disk("a") != "mine\nlater\n" {
            lost.push((act, who));
        }
    }
    assert!(lost.is_empty(), "overwritten unseen: {lost:?}");
}

/// The agent changed "a" after its diff was drawn; the new list is in, its diff is not.
fn rewritten_while_shown(review_all: bool, new: Option<&str>) -> Fixture {
    let mut f = Fixture::with(&["a", "b"]);
    if review_all {
        f.act(Action::ToggleReviewAll);
    } else {
        f.select("a");
    }
    assert_eq!(f.new_lines("a"), ["new"]);
    f.edit_again("a", new);
    let load = f.review.handle(Action::Reload).remove(0);
    let _not_run = f.review.finish(run(load, &f.store));
    f
}

#[test]
fn an_accept_while_the_new_diff_loads_does_not_take_it_unseen() {
    let mut f = rewritten_while_shown(false, Some("new\nunseen\n"));
    f.press(Act::Accept, "a");
    assert_eq!(names(&f.review.pending), ["a", "b"], "{}", f.status());
}

#[test]
fn no_view_accepts_a_rewrite_whose_diff_is_not_loaded() {
    let mut taken = Vec::new();
    for (review_all, new, case) in [
        (false, Some("new\nunseen\n"), "one file, more lines"),
        (false, None, "one file, deleted"),
        (true, Some("new\nunseen\n"), "review all, more lines"),
        (true, None, "review all, deleted"),
    ] {
        let mut f = rewritten_while_shown(review_all, new);
        f.press(Act::Accept, "a");
        if !names(&f.review.pending).contains(&"a") {
            taken.push(case);
        }
    }
    assert!(taken.is_empty(), "accepted unseen: {taken:?}");
}

#[test]
fn clearing_keeps_a_change_that_arrived_after_the_question() {
    let mut f = Fixture::with(&["a"]);
    f.review.keep_history = false;
    f.act(Action::ClearSession);
    assert_eq!(f.review.ask, Some(Ask::Clear { pending: 1 }));
    f.edit("b", Some("old\n"), Some("new\n"));
    f.act(Action::Confirm);
    let left = names(&f.review.pending);
    assert!(left.contains(&"b"), "{left:?}: {}", f.status());
}

#[test]
fn a_clear_takes_only_as_many_changes_as_the_question_named() {
    let mut dropped = Vec::new();
    for keep_history in [true, false] {
        for files in [&["a"][..], &["a", "c", "d/x"]] {
            let mut f = Fixture::with(files);
            f.review.keep_history = keep_history;
            f.act(Action::ClearSession);
            f.edit("b", Some("old\n"), Some("new\n"));
            f.act(Action::Confirm);
            if !names(&f.review.pending).contains(&"b") {
                dropped.push((keep_history, files.len()));
            }

            // Once the question counts it, the answer is for all of them.
            let mut f = Fixture::with(files);
            f.review.keep_history = keep_history;
            f.act(Action::ClearSession);
            f.edit("b", Some("old\n"), Some("new\n"));
            f.act(Action::Reload);
            let pending = files.len() + 1;
            assert_eq!(f.review.ask, Some(Ask::Clear { pending }));
            f.act(Action::Confirm);
            assert!(f.review.pending.is_empty(), "{}", f.status());
        }
    }
    assert!(
        dropped.is_empty(),
        "history, files asked about: {dropped:?}"
    );
}
