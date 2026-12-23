//! Edits that overlap a denied edit, another agent's edit or a clear must not lose anyone's work.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use arvine_mux::edits::{Content, EditContext, EditStore};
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
        let context = EditContext {
            agent: "agent".into(),
            workspace: 1,
            pane,
        };
        self.store.begin_edit(&context, path).unwrap();
    }

    fn edit(&self, path: &Path, content: &[u8]) {
        self.begin(path, 1);
        fs::write(path, content).unwrap();
        self.store.finish_edit(path).unwrap();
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
        self.store.finish_edit(path).unwrap();
        let id = self.pending(path);
        let id = id.unwrap_or_else(|| panic!("{case}: the edit is not listed"));
        let proposed = self.store.contents(&id).unwrap().proposed;
        assert_eq!(proposed, Some(Content::Bytes(AGENT.to_vec())), "{case}");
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
