//! An edit entry records which pane wrote it last, and when.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use arvine_mux::edits::{EditContext, EditEntry, EditList, EditStore, Wrote};
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    store: EditStore,
    path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let path = dir.path().join("repo/a.txt");
        fs::write(&path, "old").unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        Self { dir, store, path }
    }

    fn begin(&self, pane: u8) -> String {
        self.store.begin_edit(&context(pane), &self.path).unwrap()
    }

    fn finish(&self, pane: u8) {
        self.store.finish_edit(&context(pane), &self.path).unwrap();
    }

    fn edit(&self, pane: u8, text: &str) -> String {
        let id = self.begin(pane);
        fs::write(&self.path, text).unwrap();
        self.finish(pane);
        id
    }

    /// The one entry listed, whatever its state.
    fn entry(&self) -> EditEntry {
        let EditList {
            pending,
            accepted,
            rejected,
            skipped,
        } = self.store.list().unwrap();
        assert_eq!(skipped, []);
        let mut all: Vec<_> = pending
            .into_iter()
            .chain(accepted)
            .chain(rejected)
            .collect();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    fn wrote(&self) -> Option<Wrote> {
        self.entry().wrote
    }

    fn meta(&self, id: &str) -> PathBuf {
        self.dir
            .path()
            .join("home/review")
            .join(id)
            .join("entry.json")
    }
}

fn context(pane: u8) -> EditContext {
    EditContext {
        agent: format!("agent{pane}"),
        workspace: 1,
        pane: pane.into(),
    }
}

#[test]
fn the_last_pane_to_change_the_file_is_the_writer() {
    let f = Fixture::new();
    let mut before = 0;
    for (pane, text) in [(1, "one"), (2, "two"), (2, "three"), (1, "four")] {
        f.edit(pane, text);
        let entry = f.entry();
        let wrote = entry.wrote.unwrap();
        assert_eq!(wrote.context, context(pane), "{text}");
        assert_eq!(wrote.ms, entry.updated_ms, "{text}");
        assert!(wrote.ms > before, "{text}");
        before = wrote.ms;
    }
    // The creator stays the entry's context.
    assert_eq!(f.entry().context, context(1));
}

#[test]
fn an_edit_that_changed_nothing_is_not_a_write() {
    // A failed or denied edit, one that rewrote the same text, and one whose begin was missed.
    for (begins, rewrite) in [(true, false), (true, true), (false, false)] {
        let f = Fixture::new();
        f.edit(1, "one");
        let first = f.wrote();
        if begins {
            f.begin(2);
        }
        if rewrite {
            fs::write(&f.path, "one").unwrap();
        }
        f.finish(2);
        assert_eq!(f.wrote(), first, "{begins} {rewrite}");
    }
}

#[test]
fn a_first_edit_that_changed_nothing_leaves_no_writer() {
    let f = Fixture::new();
    f.begin(1);
    f.finish(1);
    // Listed only once the file differs, here by the user's hand.
    fs::write(&f.path, "user").unwrap();
    assert_eq!(f.wrote(), None);
}

#[test]
fn deleting_the_file_is_a_write() {
    let f = Fixture::new();
    f.edit(1, "one");
    f.begin(2);
    fs::remove_file(&f.path).unwrap();
    f.finish(2);
    assert_eq!(f.wrote().unwrap().context, context(2));
}

#[test]
fn a_denied_edit_beside_a_finished_one_leaves_the_writer() {
    let f = Fixture::new();
    f.begin(1);
    f.begin(2);
    fs::write(&f.path, "one").unwrap();
    f.finish(1);
    f.finish(2);
    assert_eq!(f.wrote().unwrap().context, context(1));
}

#[test]
fn review_decisions_and_reading_keep_the_writer() {
    let f = Fixture::new();
    f.edit(1, "one");
    let id = f.edit(2, "two");
    let wrote = f.wrote();
    let steps: [(&str, &dyn Fn()); 6] = [
        ("contents", &|| drop(f.store.contents(&id).unwrap())),
        ("accept", &|| f.store.accept(&id, None).unwrap()),
        ("revert", &|| f.store.revert(&id, false).unwrap()),
        ("reject", &|| drop(f.store.reject(&id, false).unwrap())),
        ("reapply", &|| drop(f.store.reapply(&id, false).unwrap())),
        ("list", &|| drop(f.store.list().unwrap())),
    ];
    for (name, step) in steps {
        step();
        assert_eq!(f.wrote(), wrote, "{name}");
    }
}

#[test]
fn the_writer_is_saved_and_an_entry_without_one_loads() {
    let f = Fixture::new();
    let id = f.edit(1, "one");
    let mut json: serde_json::Value =
        serde_json::from_slice(&fs::read(f.meta(&id)).unwrap()).unwrap();
    assert_eq!(json["wrote"]["context"]["pane"], 1);
    assert_eq!(json["wrote"]["ms"], json["updated_ms"]);

    // As an older arvine saved it.
    json.as_object_mut().unwrap().remove("wrote");
    fs::write(f.meta(&id), serde_json::to_vec(&json).unwrap()).unwrap();
    assert_eq!(f.wrote(), None);
    f.edit(2, "two");
    assert_eq!(f.wrote().unwrap().context, context(2));
}

/// Makes reading the file fail while it still exists, until the returned call.
#[cfg(windows)]
fn block(path: PathBuf) -> impl FnOnce() {
    use std::os::windows::fs::OpenOptionsExt;
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap();
    move || drop(held)
}

#[cfg(unix)]
fn block(path: PathBuf) -> impl FnOnce() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &std::path::Path, bits| {
        fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
    };
    mode(&path, 0);
    move || mode(&path, 0o600)
}

#[test]
fn unreadable_old_content_still_records_the_edit_and_its_writer() {
    let f = Fixture::new();
    let id = f.begin(1);
    let meta = f.meta(&id);
    let baseline = fs::read_dir(meta.parent().unwrap())
        .unwrap()
        .map(|item| item.unwrap().path())
        .find(|path| *path != meta)
        .unwrap();
    let unblock = block(baseline);
    fs::write(&f.path, "one").unwrap();
    let finished = f.store.finish_edit(&context(1), &f.path);
    unblock();
    assert_eq!(finished, Ok(Some(id)));
    assert_eq!(f.wrote().unwrap().context, context(1));
}
