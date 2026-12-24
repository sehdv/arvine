//! Edits that overlap a denied edit, another agent's edit or a clear must not lose anyone's work.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use arvine_mux::edits::{Content, EditContents, EditContext, EditError, EditStore};
use tempfile::TempDir;

const OLD: &[u8] = b"old\n";
const NEW: &[u8] = b"new\n";
const USER: &[u8] = b"old\nwritten by the user\n";
const AGENT: &[u8] = b"old\nwritten by the user\nand the agent\n";

struct Fixture {
    dir: TempDir,
    store: EditStore,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        Self { dir, store }
    }

    fn file(&self, name: &str, content: Option<&[u8]>) -> PathBuf {
        let path = self.dir.path().join("repo").join(name);
        if let Some(content) = content {
            fs::write(&path, content).unwrap();
        }
        path
    }

    fn begin(&self, path: &Path, pane: u64) {
        self.store.begin_edit(&context(pane), path).unwrap();
    }

    fn edit(&self, path: &Path, content: &[u8]) {
        self.begin(path, 1);
        fs::write(path, content).unwrap();
        self.store.finish_edit(&context(1), path).unwrap();
    }

    fn pending(&self, path: &Path) -> Option<String> {
        let path = fs::canonicalize(path).unwrap();
        let list = self.store.list().unwrap();
        let found = list.pending.into_iter().find(|e| e.path == path);
        found.map(|e| e.id)
    }

    /// An unforced reject of the agent's edit either refuses or leaves the user's text.
    fn reject_keeps_the_users_text(&self, path: &Path, case: &str) {
        let id = self.pending(path).expect(case);
        let result = self.store.reject(&id, false);
        let left = fs::read(path).unwrap_or_default();
        let kept = if result.is_err() { AGENT } else { USER };
        assert_eq!(
            String::from_utf8_lossy(&left),
            String::from_utf8_lossy(kept),
            "{case}: {result:?}"
        );
    }

    /// Writes the content of an edit that began earlier, which must then wait for review.
    fn lands(&self, path: &Path, case: &str) {
        fs::write(path, AGENT).unwrap();
        self.store.finish_edit(&context(2), path).unwrap();
        let id = self.pending(path);
        let id = id.unwrap_or_else(|| panic!("{case}: the edit is not listed"));
        let proposed = self.store.contents(&id).unwrap().proposed;
        assert_eq!(proposed, Some(Content::Bytes(AGENT.to_vec())), "{case}");
    }
}

fn context(pane: u64) -> EditContext {
    EditContext {
        agent: "agent".into(),
        workspace: 1,
        pane,
    }
}

#[test]
fn rejecting_an_edit_after_a_denied_one_keeps_what_the_user_wrote_between() {
    let f = Fixture::new();
    let path = f.file("a.txt", Some(OLD));
    f.begin(&path, 1); // denied: the agent never writes and no finish comes
    fs::write(&path, USER).unwrap();
    f.edit(&path, AGENT);
    f.reject_keeps_the_users_text(&path, "denied");
}

#[test]
fn an_entry_without_a_change_never_lends_its_old_baseline_to_a_later_edit() {
    type Before = fn(&Fixture, &Path);
    let cases: [(&str, Option<&[u8]>, Before); 5] = [
        ("denied twice", Some(OLD), |f, path| {
            f.begin(path, 1);
            f.begin(path, 2);
        }),
        ("denied new file", None, |f, path| f.begin(path, 1)),
        ("finished without a change", Some(OLD), |f, path| {
            f.edit(path, OLD);
        }),
        ("changed and changed back", Some(OLD), |f, path| {
            f.edit(path, NEW);
            f.edit(path, OLD);
        }),
        ("decided during a denied edit", Some(NEW), |f, path| {
            f.edit(path, OLD);
            f.begin(path, 2);
            let id = f.pending(path).unwrap();
            f.store.accept(&id, None).unwrap();
        }),
    ];
    let mut lost = Vec::new();
    for (case, content, before) in cases {
        let kept = std::panic::catch_unwind(|| {
            let f = Fixture::new();
            let path = f.file("a.txt", content);
            before(&f, &path);
            fs::write(&path, USER).unwrap();
            f.edit(&path, AGENT);
            f.reject_keeps_the_users_text(&path, case);
        });
        if kept.is_err() {
            lost.push(case);
        }
    }
    assert!(lost.is_empty(), "the user's text was lost: {lost:?}");
}

#[test]
fn clearing_pending_changes_keeps_the_baseline_of_an_edit_under_way() {
    let f = Fixture::new();
    f.edit(&f.file("done.txt", Some(OLD)), NEW);
    let path = f.file("under-way.txt", Some(OLD));
    f.begin(&path, 2);
    f.store.clear(true, true).unwrap();
    f.lands(&path, "clear");
}

#[test]
fn no_kind_of_clear_loses_an_edit_under_way() {
    // Archive, include pending, the file already has a change to review.
    let cases = [
        (true, false, false),
        (false, false, false),
        (true, true, false),
        (false, true, false),
        (true, true, true),
        (false, true, true),
    ];
    let mut lost = Vec::new();
    for case in cases {
        let (archive, include_pending, changed_before) = case;
        let kept = std::panic::catch_unwind(|| {
            let f = Fixture::new();
            let path = f.file("a.txt", Some(OLD));
            if changed_before {
                f.edit(&path, NEW);
            }
            f.begin(&path, 2);
            f.store.clear(archive, include_pending).unwrap();
            f.lands(&path, "clear");
        });
        if kept.is_err() {
            lost.push(case);
        }
    }
    assert!(lost.is_empty(), "the edit was lost: {lost:?}");
}

#[test]
fn accepting_one_agents_edit_keeps_another_agents_edit_of_the_same_file() {
    let f = Fixture::new();
    let path = f.file("a.txt", Some(OLD));
    f.begin(&path, 2); // waits, for example for a permission
    f.edit(&path, NEW);
    let id = f.pending(&path).unwrap();
    f.store.accept(&id, None).unwrap();
    f.lands(&path, "accept");
}

#[test]
fn no_decision_after_one_agent_finished_loses_an_edit_still_under_way() {
    type Decide = fn(&Fixture, &Path);
    let cases: [(&str, &[u8], Decide); 3] = [
        ("accept", NEW, |f, path| {
            f.store.accept(&f.pending(path).unwrap(), None).unwrap();
        }),
        ("reject", NEW, |f, path| {
            f.store.reject(&f.pending(path).unwrap(), false).unwrap();
        }),
        ("clear", OLD, |f, _| {
            f.store.clear(true, false).unwrap();
        }),
    ];
    let mut lost = Vec::new();
    for (case, first, decide) in cases {
        let kept = std::panic::catch_unwind(|| {
            let f = Fixture::new();
            let path = f.file("a.txt", Some(OLD));
            f.begin(&path, 2);
            f.edit(&path, first);
            decide(&f, &path);
            f.lands(&path, case);
        });
        if kept.is_err() {
            lost.push(case);
        }
    }
    assert!(lost.is_empty(), "the edit was lost: {lost:?}");
}

#[test]
fn a_reject_never_silently_drops_a_change_made_between_two_agent_edits() {
    type Between = fn(&Fixture, &Path);
    let cases: [(&str, Between); 3] = [
        ("user or formatter after the finish", |_, path| {
            fs::write(path, USER).unwrap();
        }),
        ("then a denied edit", |f, path| {
            fs::write(path, USER).unwrap();
            f.begin(path, 1);
        }),
        ("during a denied edit", |f, path| {
            f.begin(path, 1);
            fs::write(path, USER).unwrap();
        }),
    ];
    for (case, between) in cases {
        let f = Fixture::new();
        let path = f.file("a.txt", Some(OLD));
        f.edit(&path, NEW);
        between(&f, &path);
        f.edit(&path, AGENT);
        let id = f.pending(&path).unwrap();
        // The mark stays through a rejection and a re-apply.
        for _ in 0..2 {
            let refused = f.store.reject(&id, false);
            assert_eq!(refused, Err(EditError::Conflict), "{case}");
            assert_eq!(fs::read(&path).unwrap(), AGENT, "{case}");
            let kept = f.store.reject(&id, true).unwrap().unwrap();
            assert_eq!(fs::read(kept).unwrap(), AGENT, "{case}");
            assert_eq!(fs::read(&path).unwrap(), OLD, "{case}");
            f.store.reapply(&id, false).unwrap();
        }
        // Accept and revert are not affected, and the next entry starts without the mark.
        f.store.accept(&id, None).unwrap();
        f.store.revert(&id, false).unwrap();
        f.store.accept(&id, None).unwrap();
        f.edit(&path, NEW);
        f.store.reject(&f.pending(&path).unwrap(), false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), AGENT, "{case}");
    }
}

#[test]
fn edits_without_a_change_between_them_can_be_rejected_unforced() {
    let f = Fixture::new();
    let path = f.file("a.txt", Some(OLD));
    f.edit(&path, NEW);
    f.begin(&path, 2); // denied
    f.edit(&path, AGENT);
    f.store.reject(&f.pending(&path).unwrap(), false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), OLD);
}

#[test]
fn a_marked_entry_back_at_its_baseline_needs_no_force() {
    let f = Fixture::new();
    let path = f.file("a.txt", Some(OLD));
    f.edit(&path, NEW);
    fs::write(&path, USER).unwrap();
    f.edit(&path, AGENT);
    let id = f.pending(&path).unwrap();
    fs::write(&path, OLD).unwrap();
    assert_eq!(f.store.reject(&id, false), Ok(None));
}

#[test]
fn an_idle_entry_that_still_fits_the_disk_starts_afresh_in_place() {
    let f = Fixture::new();
    let path = f.file("a.txt", Some(OLD));
    let id = f.store.begin_edit(&context(2), &path).unwrap();
    fs::write(&path, USER).unwrap();
    f.begin(&path, 3); // marks it
    fs::write(&path, OLD).unwrap();
    for pane in [2, 3] {
        f.store.finish_edit(&context(pane), &path).unwrap();
    }
    f.edit(&path, NEW);
    let entry = f.store.list().unwrap().pending.remove(0);
    assert_eq!((&entry.id, entry.context), (&id, context(1)));
    // The baseline, the latest version and the metadata.
    let folder = f.dir.path().join("home/review").join(&id);
    assert_eq!(fs::read_dir(folder).unwrap().count(), 3);
    f.store.reject(&id, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), OLD);
}

#[test]
fn replacing_an_idle_entry_keeps_its_saved_content() {
    let f = Fixture::new();
    let path = f.file("a.txt", Some(OLD));
    f.edit(&path, NEW);
    let id = f.pending(&path).unwrap();
    fs::write(&path, USER).unwrap();
    let kept = f.store.reject(&id, true).unwrap().unwrap();
    f.store.reapply(&id, false).unwrap();
    f.edit(&path, OLD);
    fs::write(&path, AGENT).unwrap();
    f.edit(&path, NEW);
    let next = f.pending(&path).unwrap();
    assert_ne!(next, id);
    assert_eq!(fs::read(kept).unwrap(), USER);
    assert_eq!(f.store.list().unwrap().accepted[0].id, id);
    f.store.reject(&next, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), AGENT);
}

#[test]
fn a_forced_revert_during_an_edit_does_not_hide_the_users_change() {
    let f = Fixture::new();
    let path = f.file("a.txt", Some(OLD));
    f.edit(&path, NEW);
    let id = f.pending(&path).unwrap();
    f.store.accept(&id, None).unwrap();
    fs::write(&path, USER).unwrap();
    f.begin(&path, 2);
    f.store.revert(&id, true).unwrap();
    f.lands(&path, "revert");
    assert_eq!(f.store.reject(&id, false), Err(EditError::Conflict));
    assert_eq!(fs::read(&path).unwrap(), AGENT);
}

#[test]
fn a_finish_by_a_pane_that_never_began_leaves_the_others_under_way() {
    let f = Fixture::new();
    let path = f.file("a.txt", Some(OLD));
    f.begin(&path, 2);
    fs::write(&path, NEW).unwrap();
    // The same pane number in another workspace is another pane.
    let stranger = EditContext {
        workspace: 9,
        ..context(2)
    };
    let id = f.store.finish_edit(&stranger, &path).unwrap().unwrap();
    let proposed = f.store.contents(&id).unwrap().proposed;
    assert_eq!(proposed, Some(Content::Bytes(NEW.to_vec())));
    f.store.accept(&id, None).unwrap();
    f.lands(&path, "never began");
}

#[test]
fn clear_counts_only_the_entries_it_leaves_in_place() {
    let f = Fixture::new();
    let changed = f.file("changed.txt", Some(OLD));
    f.edit(&changed, NEW);
    f.begin(&changed, 2);
    f.begin(&f.file("untouched.txt", Some(OLD)), 2);
    // No new entry can be made for a folder, so the old one must stay.
    let folder = f.file("folder", Some(OLD));
    f.edit(&folder, NEW);
    f.begin(&folder, 2);
    fs::remove_file(&folder).unwrap();
    fs::create_dir(&folder).unwrap();
    let id = f.pending(&folder).unwrap();

    let cleared = f.store.clear(true, true).unwrap();
    assert_eq!(cleared.in_flight, 2);
    let archived = f.store.history_open(&cleared.archive.unwrap()).unwrap();
    assert_eq!(archived.pending.len(), 1);
    assert_eq!(f.pending(&folder), Some(id));
    f.lands(&changed, "clear");
}

/// Every order of two edits, pane 1 first: its begin, write and finish are the 1s, in turn.
#[test]
fn two_panes_in_any_order_with_a_decision_between_lose_nothing() {
    type Decide = fn(&Fixture, &Path) -> bool;
    let decisions: [(&str, Decide); 4] = [
        ("accept", |f, path| {
            let id = f.pending(path);
            id.is_some_and(|id| f.store.accept(&id, None).is_ok())
        }),
        ("reject", |f, path| {
            let id = f.pending(path);
            id.is_some_and(|id| f.store.reject(&id, false).is_ok())
        }),
        ("clear", |f, _| f.store.clear(true, false).is_ok()),
        ("clear all", |f, _| f.store.clear(false, true).is_ok()),
    ];
    let orders = (0..64u32).filter(|o| o.count_ones() == 3 && o & 1 == 1);
    for order in orders {
        for at in 1..6 {
            for (name, decide) in decisions {
                let case = format!("{order:06b}, {name} before step {at}");
                let f = Fixture::new();
                let path = f.file("a.txt", Some(OLD));
                let mut baseline = OLD.to_vec();
                let mut done = [0; 2];
                for step in 0..6 {
                    if step == at && decide(&f, &path) {
                        baseline = fs::read(&path).unwrap();
                    }
                    let pane = if order >> step & 1 == 1 { 1 } else { 2 };
                    let turn = &mut done[pane as usize - 1];
                    match *turn {
                        0 => f.begin(&path, pane),
                        1 => {
                            let mut text = fs::read(&path).unwrap();
                            text.extend(format!("pane {pane}\n").bytes());
                            fs::write(&path, text).unwrap();
                        }
                        _ => drop(f.store.finish_edit(&context(pane), &path).unwrap()),
                    }
                    *turn += 1;
                }
                let disk = fs::read(&path).unwrap();
                let shown = f.pending(&path).map(|id| f.store.contents(&id).unwrap());
                let expected = (disk != baseline).then_some(EditContents {
                    baseline: Content::Bytes(baseline),
                    proposed: Some(Content::Bytes(disk)),
                });
                assert_eq!(shown, expected, "{case}");
            }
        }
    }
}

#[test]
fn a_users_change_that_was_accepted_and_reverted_is_not_undone_unasked() {
    let f = Fixture::new();
    let path = f.file("a.txt", Some(OLD));
    f.edit(&path, NEW);
    fs::write(&path, USER).unwrap();
    let id = f.pending(&path).unwrap();
    f.store.accept(&id, None).unwrap();
    f.store.revert(&id, false).unwrap();
    assert_eq!(f.store.reject(&id, false), Err(EditError::Conflict));
    assert_eq!(fs::read(&path).unwrap(), USER);
}

#[test]
fn no_way_to_record_a_users_change_lets_a_reject_undo_it_unasked() {
    type Record = fn(&Fixture, &Path);
    let cases: [(&str, Record); 4] = [
        ("accepted after an edit, then reverted", |f, path| {
            f.edit(path, NEW);
            fs::write(path, USER).unwrap();
            let id = f.pending(path).unwrap();
            f.store.accept(&id, None).unwrap();
            f.store.revert(&id, false).unwrap();
        }),
        ("accepted after a denied edit, then reverted", |f, path| {
            f.begin(path, 1);
            fs::write(path, USER).unwrap();
            let id = f.pending(path).unwrap();
            f.store.accept(&id, None).unwrap();
            f.store.revert(&id, false).unwrap();
        }),
        ("rejected by force, then re-applied", |f, path| {
            f.edit(path, NEW);
            fs::write(path, USER).unwrap();
            let id = f.pending(path).unwrap();
            f.store.reject(&id, true).unwrap();
            f.store.reapply(&id, false).unwrap();
        }),
        ("before an edit whose begin was missed", |f, path| {
            f.edit(path, NEW);
            fs::write(path, USER).unwrap();
            fs::write(path, AGENT).unwrap();
            f.store.finish_edit(&context(1), path).unwrap();
        }),
    ];
    let mut undone = Vec::new();
    for (case, record) in cases {
        let f = Fixture::new();
        let path = f.file("a.txt", Some(OLD));
        record(&f, &path);
        let before = fs::read(&path).unwrap();
        let id = f.pending(&path).expect(case);
        let refused = f.store.reject(&id, false) == Err(EditError::Conflict);
        if !refused || fs::read(&path).unwrap() != before {
            undone.push(case);
        }
    }
    assert!(undone.is_empty(), "undone without asking: {undone:?}");
}
