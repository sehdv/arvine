//! The edit store: capture, review decisions, history and safety.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use arvine_mux::edits::{
    Content, EditContents, EditContext, EditError, EditList, EditStore, MAX_CONTENT_BYTES,
};
use tempfile::TempDir;

const OLD: &[u8] = b"old\r\nline \xff\xfe\r\n";
const NEW: &[u8] = b"new\nline\n";
const USER: &[u8] = b"user\n";

struct Fixture {
    dir: TempDir,
    store: EditStore,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        fs::create_dir_all(dir.path().join("repo/src")).unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        Self { dir, store }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join("repo").join(name)
    }

    fn begin(&self, path: &Path) -> String {
        self.store.begin_edit(&context(), path).unwrap()
    }

    fn edit(&self, path: &Path, bytes: &[u8]) -> String {
        let id = self.begin(path);
        fs::write(path, bytes).unwrap();
        assert_eq!(
            self.store.finish_edit(&context(), path).unwrap(),
            Some(id.clone())
        );
        id
    }

    /// A file holding OLD that an agent changed to NEW.
    fn edited(&self) -> (PathBuf, String) {
        let path = self.file("src/a.txt");
        fs::write(&path, OLD).unwrap();
        let id = self.edit(&path, NEW);
        (path, id)
    }

    fn list(&self) -> EditList {
        self.store.list().unwrap()
    }

    /// Ids of the pending, accepted and rejected entries.
    fn ids(&self) -> [Vec<String>; 3] {
        let list = self.list();
        assert_eq!(list.skipped, []);
        [list.pending, list.accepted, list.rejected]
            .map(|entries| entries.into_iter().map(|e| e.id).collect())
    }

    fn entry_dir(&self, id: &str) -> PathBuf {
        self.dir.path().join("home/review").join(id)
    }
}

fn context() -> EditContext {
    EditContext {
        agent: "agent".into(),
        workspace: 1,
        pane: 2,
    }
}

fn bytes(content: &[u8]) -> Content {
    Content::Bytes(content.to_vec())
}

fn contents(baseline: &[u8], proposed: &[u8]) -> EditContents {
    EditContents {
        baseline: bytes(baseline),
        proposed: Some(bytes(proposed)),
    }
}

fn none() -> Vec<String> {
    Vec::new()
}

#[test]
fn two_edits_make_one_entry_from_the_original_to_the_latest() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    assert_eq!(f.edit(&path, b"newer"), id);

    let list = f.list();
    assert_eq!(list.pending.len(), 1);
    let entry = &list.pending[0];
    assert_eq!(entry.context, context());
    assert_eq!(entry.path, fs::canonicalize(&path).unwrap());
    assert_eq!(entry.root, fs::canonicalize(f.file("")).unwrap());
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, b"newer"));
    // Only the baseline, the latest version and the metadata remain.
    assert_eq!(fs::read_dir(f.entry_dir(&id)).unwrap().count(), 3);
}

#[test]
fn root_is_the_nearest_git_holder_else_the_folder() {
    let f = Fixture::new();
    fs::create_dir(f.file("tree")).unwrap();
    fs::write(f.file("tree/.git"), "gitdir: x").unwrap();
    fs::create_dir(f.dir.path().join("plain")).unwrap();
    for (file, root) in [("repo/tree/a", "repo/tree"), ("plain/a", "plain")] {
        f.edit(&f.dir.path().join(file), NEW);
        let root = fs::canonicalize(f.dir.path().join(root)).unwrap();
        assert_eq!(f.list().pending[0].root, root);
    }
}

#[test]
fn reject_restores_exact_bytes_and_reapply_brings_the_proposal_back() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    assert_eq!(f.store.reject(&id, false).unwrap(), None);
    assert_eq!(fs::read(&path).unwrap(), OLD);
    assert_eq!(f.ids(), [none(), none(), vec![id.clone()]]);
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, NEW));

    assert_eq!(f.store.reapply(&id, false).unwrap(), None);
    assert_eq!(fs::read(&path).unwrap(), NEW);
    assert_eq!(f.ids(), [vec![id.clone()], none(), none()]);
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, NEW));
    // No temp files stay beside the user's file.
    assert_eq!(fs::read_dir(f.file("src")).unwrap().count(), 1);
}

#[test]
fn rejecting_a_new_file_deletes_it_and_reapply_recreates_it() {
    let f = Fixture::new();
    let path = f.file("made/by/agent.txt");
    let id = f.begin(&path);
    assert_eq!(f.ids()[0], none());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, NEW).unwrap();
    assert_eq!(
        f.store.finish_edit(&context(), &path).unwrap(),
        Some(id.clone())
    );

    f.store.reject(&id, false).unwrap();
    assert!(!path.exists());
    fs::remove_dir_all(f.file("made")).unwrap();
    f.store.reapply(&id, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), NEW);
}

#[test]
fn a_deletion_can_be_rejected() {
    let f = Fixture::new();
    let path = f.file("a.txt");
    fs::write(&path, OLD).unwrap();
    let id = f.begin(&path);
    fs::remove_file(&path).unwrap();
    f.store.finish_edit(&context(), &path).unwrap();
    assert_eq!(f.ids()[0], vec![id.clone()]);
    f.store.reject(&id, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), OLD);
    f.store.reapply(&id, false).unwrap();
    assert!(!path.exists());
}

#[test]
fn accept_keeps_disk_and_the_next_edit_starts_a_new_entry() {
    let f = Fixture::new();
    let (path, first) = f.edited();
    fs::write(&path, USER).unwrap();
    f.store.accept(&first, None).unwrap();
    assert_eq!(fs::read(&path).unwrap(), USER);
    assert_eq!(f.store.contents(&first).unwrap(), contents(OLD, USER));

    let second = f.edit(&path, NEW);
    assert_eq!(f.store.contents(&second).unwrap(), contents(USER, NEW));
    assert_eq!(f.ids(), [vec![second.clone()], vec![first.clone()], none()]);
    f.store.accept(&second, None).unwrap();
    assert_eq!(f.ids()[1], [second, first], "newest first");
}

#[test]
fn revert_returns_to_pending_with_the_original_baseline() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    f.store.accept(&id, None).unwrap();
    f.store.revert(&id, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), NEW);
    assert_eq!(f.ids()[0], vec![id.clone()]);
    f.store.reject(&id, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), OLD);
}

#[test]
fn accepting_exactly_the_agents_version_leaves_an_unasked_reject_possible() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    let seen = bytes(NEW).fingerprint();
    for seen in [None, Some(&seen)] {
        f.store.accept(&id, seen).unwrap();
        f.store.revert(&id, false).unwrap();
    }
    f.store.reject(&id, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), OLD);
}

#[test]
fn forced_revert_does_not_hide_the_users_change() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    f.store.accept(&id, None).unwrap();
    fs::write(&path, USER).unwrap();
    assert_eq!(f.store.revert(&id, false), Err(EditError::Conflict));
    f.store.revert(&id, true).unwrap();
    assert_eq!(f.store.reject(&id, false), Err(EditError::Conflict));
    assert_eq!(fs::read(&path).unwrap(), USER);
}

#[test]
fn a_user_edit_blocks_reject_until_forced_and_is_kept() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    fs::write(&path, USER).unwrap();
    assert_eq!(f.store.reject(&id, false), Err(EditError::Conflict));
    assert_eq!(fs::read(&path).unwrap(), USER);
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, NEW));
    assert_eq!(f.ids()[0], vec![id.clone()]);

    let kept = f.store.reject(&id, true).unwrap().unwrap();
    assert_eq!(fs::read(&path).unwrap(), OLD);
    assert_eq!(fs::read(&kept).unwrap(), USER);
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, USER));

    // Later edits must not drop the copy.
    f.store.reapply(&id, false).unwrap();
    f.edit(&path, NEW);
    assert_eq!(fs::read(&kept).unwrap(), USER);
}

#[test]
fn only_a_forced_reject_of_a_users_change_makes_the_next_reject_ask() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    for force in [false, true] {
        f.store.reject(&id, force).unwrap();
        f.store.reapply(&id, false).unwrap();
    }
    // Both replaced only the agent's version, so this one needs no force either.
    f.store.reject(&id, false).unwrap();
    f.store.reapply(&id, false).unwrap();

    fs::write(&path, USER).unwrap();
    f.store.reject(&id, true).unwrap();
    f.store.reapply(&id, false).unwrap();
    assert_eq!(f.store.reject(&id, false), Err(EditError::Conflict));
    assert_eq!(fs::read(&path).unwrap(), USER);
}

#[test]
fn the_list_says_when_the_user_changed_the_file_between_agent_edits() {
    for user_wrote in [false, true] {
        let f = Fixture::new();
        let (path, id) = f.edited();
        if user_wrote {
            fs::write(&path, USER).unwrap();
        }
        assert_eq!(f.edit(&path, b"agent\n"), id);
        let pending = f.list().pending;
        assert_eq!(pending[0].outside(), user_wrote, "user wrote: {user_wrote}");
    }
}

#[test]
fn a_user_edit_blocks_reapply_until_forced_and_is_kept() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    f.store.reject(&id, false).unwrap();
    fs::write(&path, USER).unwrap();
    assert_eq!(f.store.reapply(&id, false), Err(EditError::Conflict));
    assert_eq!(fs::read(&path).unwrap(), USER);
    let kept = f.store.reapply(&id, true).unwrap().unwrap();
    assert_eq!(fs::read(kept).unwrap(), USER);
    assert_eq!(fs::read(&path).unwrap(), NEW);
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, NEW));
}

#[test]
fn a_file_already_at_its_target_needs_no_force_and_keeps_the_proposal() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    // Also what a crash between the write and the saved decision leaves.
    fs::write(&path, OLD).unwrap();
    f.store.reject(&id, false).unwrap();
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, NEW));
    fs::write(&path, NEW).unwrap();
    f.store.reapply(&id, false).unwrap();
    assert_eq!(f.ids()[0], vec![id]);
}

#[test]
fn a_refused_edit_leaves_nothing_visible() {
    let f = Fixture::new();
    let path = f.file("a.txt");
    fs::write(&path, OLD).unwrap();
    f.begin(&path);
    f.begin(&f.file("never-made.txt"));
    assert_eq!(f.ids(), [none(), none(), none()]);
}

#[test]
fn an_unknown_agent_version_is_a_conflict() {
    let f = Fixture::new();
    let path = f.file("a.txt");
    fs::write(&path, OLD).unwrap();
    let id = f.begin(&path);
    fs::write(&path, NEW).unwrap();
    assert!(!f.list().pending[0].agent_version_known());
    assert_eq!(f.store.contents(&id).unwrap().proposed, None);
    assert_eq!(f.store.reject(&id, false), Err(EditError::Conflict));
    assert_eq!(fs::read(&path).unwrap(), NEW);
    let kept = f.store.reject(&id, true).unwrap().unwrap();
    assert_eq!(fs::read(kept).unwrap(), NEW);
    assert_eq!(fs::read(&path).unwrap(), OLD);
}

#[test]
fn only_the_latest_rejection_of_a_file_is_listed() {
    let f = Fixture::new();
    let (path, first) = f.edited();
    f.store.reject(&first, false).unwrap();
    let second = f.edit(&path, b"second");
    assert_eq!(f.ids(), [vec![second.clone()], none(), vec![first]]);
    f.store.reject(&second, false).unwrap();
    assert_eq!(f.ids()[2], vec![second.clone()]);
    f.store.reapply(&second, false).unwrap();
    assert_eq!(f.ids(), [vec![second], none(), none()]);
}

#[test]
fn a_file_never_gets_two_pending_entries() {
    let f = Fixture::new();
    let (path, accepted) = f.edited();
    f.store.accept(&accepted, None).unwrap();
    let rejected = f.edit(&path, b"second");
    f.store.reject(&rejected, false).unwrap();
    let pending = f.edit(&path, b"third");
    let blocked = EditError::AlreadyPending(pending.clone());
    assert_eq!(f.store.revert(&accepted, true), Err(blocked.clone()));
    assert_eq!(f.store.reapply(&rejected, true), Err(blocked));
    assert_eq!(fs::read(&path).unwrap(), b"third");

    // One that changed nothing gives way, and the edit under way lands in the re-applied entry.
    f.store.reject(&pending, false).unwrap();
    f.begin(&path);
    f.store.reapply(&pending, false).unwrap();
    fs::write(&path, b"fourth").unwrap();
    assert_eq!(
        f.store.finish_edit(&context(), &path).unwrap(),
        Some(pending.clone())
    );
    assert_eq!(
        f.store.contents(&pending).unwrap(),
        contents(NEW, b"fourth")
    );
}

#[test]
fn a_decision_during_an_edit_does_not_lose_that_edit() {
    let f = Fixture::new();
    for (accept, baseline) in [(true, NEW), (false, OLD)] {
        let path = f.file(if accept { "a.txt" } else { "b.txt" });
        fs::write(&path, OLD).unwrap();
        let first = f.edit(&path, NEW);
        assert_eq!(f.begin(&path), first);
        if accept {
            f.store.accept(&first, None).unwrap();
        } else {
            f.store.reject(&first, false).unwrap();
        }
        assert_eq!(f.ids()[0], none());
        fs::write(&path, b"late").unwrap();
        let second = f.store.finish_edit(&context(), &path).unwrap().unwrap();
        assert_ne!(second, first);
        assert_eq!(
            f.store.contents(&second).unwrap(),
            contents(baseline, b"late")
        );
        f.store.accept(&second, None).unwrap();
    }
}

#[test]
fn finish_without_begin_records_nothing() {
    let f = Fixture::new();
    fs::write(f.file("a.txt"), NEW).unwrap();
    assert_eq!(
        f.store.finish_edit(&context(), &f.file("a.txt")).unwrap(),
        None
    );
    assert_eq!(f.ids(), [none(), none(), none()]);
}

#[test]
fn a_finish_without_a_begin_asks_before_undoing_content_not_on_record() {
    let other = EditContext {
        pane: 3,
        ..context()
    };
    // Whether an agent version is on record, what the file holds at the finish, whether a
    // reject must ask.
    for (recorded, disk, asks) in [(true, NEW, false), (true, USER, true), (false, USER, true)] {
        let f = Fixture::new();
        let path = f.file("a.txt");
        fs::write(&path, OLD).unwrap();
        let id = if recorded {
            f.edit(&path, NEW)
        } else {
            f.store.begin_edit(&other, &path).unwrap()
        };
        fs::write(&path, disk).unwrap();
        assert_eq!(
            f.store.finish_edit(&context(), &path).unwrap(),
            Some(id.clone())
        );
        let (result, left) = if asks {
            (Err(EditError::Conflict), disk)
        } else {
            (Ok(None), OLD)
        };
        assert_eq!(f.store.reject(&id, false), result, "{recorded} {asks}");
        assert_eq!(fs::read(&path).unwrap(), left, "{recorded} {asks}");
    }
}

#[test]
fn calls_check_the_id_and_the_state() {
    let f = Fixture::new();
    let (_, id) = f.edited();
    assert_eq!(f.store.accept("../review", None), Err(EditError::NotFound));
    assert!(matches!(
        f.store.reapply(&id, true),
        Err(EditError::WrongState(_))
    ));
    assert!(matches!(
        f.store.revert(&id, true),
        Err(EditError::WrongState(_))
    ));
    f.store.accept(&id, None).unwrap();
    assert!(matches!(
        f.store.reject(&id, true),
        Err(EditError::WrongState(_))
    ));
}

#[test]
fn a_file_over_the_limit_can_be_accepted_but_not_rejected() {
    let f = Fixture::new();
    let big = vec![b'x'; MAX_CONTENT_BYTES as usize + 1];
    let (was_big, gets_big) = (f.file("was.bin"), f.file("gets.bin"));
    fs::write(&was_big, &big).unwrap();
    fs::write(&gets_big, OLD).unwrap();
    f.begin(&was_big);
    assert_eq!(f.ids()[0], none(), "an untouched large file is no change");
    for (path, after) in [(&was_big, NEW), (&gets_big, &big[..])] {
        let id = f.edit(path, after);
        assert!(f.list().pending[0].too_large());
        assert_eq!(f.store.reject(&id, true), Err(EditError::TooLarge));
        assert!(fs::read(path).unwrap() == after);
        f.store.accept(&id, None).unwrap();
        for item in fs::read_dir(f.entry_dir(&id)).unwrap() {
            assert!(item.unwrap().metadata().unwrap().len() < 10_000);
        }
    }
    // At the limit the content is still stored.
    let id = f.edit(&f.file("fits.bin"), &big[1..]);
    f.store.reject(&id, false).unwrap();
    assert!(!f.file("fits.bin").exists());
}

#[test]
fn folders_and_relative_paths_are_refused() {
    let f = Fixture::new();
    for path in [f.file("src"), PathBuf::from("a.txt")] {
        let result = f.store.begin_edit(&context(), &path);
        assert!(matches!(result, Err(EditError::Refused(_))), "{result:?}");
    }
    let (path, id) = f.edited();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(f.store.reject(&id, true).is_err());
    assert!(path.is_dir());
    assert_eq!(f.ids()[0], vec![id], "still listed");
}

#[test]
fn one_file_spelled_differently_is_one_entry() {
    let f = Fixture::new();
    let (_, id) = f.edited();
    let dotted = f.file("src").join("..").join("src").join("a.txt");
    assert_eq!(f.begin(&dotted), id);
    if cfg!(windows) {
        let shouted = f.file("src/a.txt").to_string_lossy().to_uppercase();
        assert_eq!(f.begin(Path::new(&shouted)), id);
        assert_eq!(f.begin(Path::new(&shouted.replace('\\', "/"))), id);
        let new = f.begin(&f.file("New.txt"));
        assert_eq!(f.begin(&f.file("nEW.txt")), new);
    }
}

#[test]
fn a_read_only_file_is_left_alone() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    let writable = fs::metadata(&path).unwrap().permissions();
    let mut locked = writable.clone();
    locked.set_readonly(true);
    fs::set_permissions(&path, locked).unwrap();
    let result = f.store.reject(&id, true);
    assert!(matches!(result, Err(EditError::ReadOnly(_))), "{result:?}");
    assert_eq!(fs::read(&path).unwrap(), NEW);
    assert_eq!(f.ids()[0], vec![id.clone()]);
    fs::set_permissions(&path, writable).unwrap();
    f.store.reject(&id, false).unwrap();
    assert_eq!(fs::read(&path).unwrap(), OLD);
}

#[cfg(unix)]
#[test]
fn permissions_survive_a_restore_and_a_recreation() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let f = Fixture::new();
    let (path, id) = f.edited();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
    f.store.reject(&id, false).unwrap();
    assert_eq!(mode(&path), 0o750);

    let script = f.file("new.sh");
    let id = f.begin(&script);
    fs::write(&script, NEW).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    f.store.finish_edit(&context(), &script).unwrap();
    f.store.reject(&id, false).unwrap();
    f.store.reapply(&id, false).unwrap();
    assert_eq!(mode(&script), 0o700);
    assert_eq!(mode(&f.entry_dir(&id)), 0o700, "stored content is private");
}

#[cfg(unix)]
#[test]
fn links_out_of_the_repository_are_never_followed() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let outside = f.dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("a.txt"), NEW).unwrap();
    symlink(outside.join("a.txt"), f.file("file")).unwrap();
    symlink(&outside, f.file("folder")).unwrap();
    symlink(outside.join("missing"), f.file("dangling")).unwrap();
    for name in ["file", "folder/a.txt", "folder/new.txt", "dangling"] {
        let result = f.store.begin_edit(&context(), &f.file(name));
        assert!(
            matches!(result, Err(EditError::Refused(_))),
            "{name}: {result:?}"
        );
    }

    // A link inside the repository names the same file.
    let (path, id) = f.edited();
    symlink(&path, f.file("inner")).unwrap();
    assert_eq!(f.begin(&f.file("inner")), id);

    // A folder swapped for a link after the edit.
    fs::rename(f.file("src"), f.file("moved")).unwrap();
    symlink(&outside, f.file("src")).unwrap();
    let result = f.store.reject(&id, true);
    assert!(matches!(result, Err(EditError::Refused(_))), "{result:?}");
    assert_eq!(fs::read(outside.join("a.txt")).unwrap(), NEW);
}

#[test]
fn threads_beginning_the_same_file_share_one_entry() {
    let f = Fixture::new();
    let path = f.file("a.txt");
    fs::write(&path, OLD).unwrap();
    let ids: Vec<String> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8).map(|_| scope.spawn(|| f.begin(&path))).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
    fs::write(&path, NEW).unwrap();
    f.store.finish_edit(&context(), &path).unwrap();
    assert_eq!(f.store.contents(&ids[0]).unwrap(), contents(OLD, NEW));
}

#[test]
fn a_held_lock_times_out_and_changes_nothing() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    let hasty = EditStore::new(&f.dir.path().join("home"), Duration::from_millis(30));
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(f.dir.path().join("home/review/lock"))
        .unwrap();
    lock.lock().unwrap();
    assert_eq!(hasty.reject(&id, true), Err(EditError::LockTimeout));
    assert_eq!(hasty.clear(false, true), Err(EditError::LockTimeout));
    drop(lock);
    assert_eq!(fs::read(&path).unwrap(), NEW);
    assert_eq!(f.ids()[0], vec![id]);
}

#[test]
fn unreadable_entries_are_reported_and_never_deleted() {
    let f = Fixture::new();
    let (_, good) = f.edited();
    let [cut, no_meta, no_content, foreign] = ["b", "c", "d", "e"].map(|name| {
        let id = f.edit(&f.file(name), NEW);
        f.entry_dir(&id)
    });
    let meta = |dir: &Path| dir.join("entry.json");
    let json = fs::read_to_string(meta(&cut)).unwrap();
    fs::write(meta(&cut), &json[..json.len() / 2]).unwrap();
    fs::remove_file(meta(&no_meta)).unwrap();
    for item in fs::read_dir(&no_content).unwrap() {
        let path = item.unwrap().path();
        if path != meta(&no_content) {
            fs::remove_file(path).unwrap();
        }
    }
    fs::copy(f.entry_dir(&good).join("entry.json"), meta(&foreign)).unwrap();

    let mut bad = vec![cut, no_meta, no_content, foreign];
    bad.sort();
    for _ in 0..2 {
        let list = f.list();
        assert!(list.pending.iter().all(|e| e.id == good));
        let mut skipped: Vec<_> = list.skipped.into_iter().map(|s| s.path).collect();
        skipped.sort();
        assert_eq!(skipped, bad);
        f.store.clear(false, true).unwrap();
        assert!(bad.iter().all(|dir| dir.is_dir()));
    }
}

#[test]
fn clear_refuses_while_changes_wait_and_archives_when_told() {
    let f = Fixture::new();
    let (path, accepted) = f.edited();
    f.store.accept(&accepted, None).unwrap();
    let pending = f.edit(&path, USER);
    for archive in [true, false] {
        assert_eq!(
            f.store.clear(archive, false),
            Err(EditError::PendingLeft(1))
        );
    }
    assert_eq!(
        f.ids(),
        [vec![pending.clone()], vec![accepted.clone()], none()]
    );

    let archive = f.store.clear(true, true).unwrap().archive.unwrap();
    assert_eq!(f.ids(), [none(), none(), none()]);
    assert_eq!(fs::read(&path).unwrap(), USER);
    let history = f.store.history().unwrap();
    assert_eq!((history.len(), history[0].entries), (1, 2));
    assert_eq!(history[0].id, archive);
    let opened = f.store.history_open(&archive).unwrap();
    assert_eq!(opened.pending[0].id, pending);
    assert_eq!(opened.accepted[0].id, accepted);
    let diff = f.store.history_contents(&archive, &accepted).unwrap();
    assert_eq!(diff, contents(OLD, NEW));
}

#[test]
fn clear_without_archive_deletes_the_content() {
    let f = Fixture::new();
    let (_, id) = f.edited();
    f.store.accept(&id, None).unwrap();
    let cleared = f.store.clear(false, false).unwrap();
    assert_eq!((cleared.archive, cleared.in_flight), (None, 0));
    assert!(!f.entry_dir(&id).exists());
    assert_eq!(f.store.history().unwrap(), []);
    assert_eq!(f.store.clear(true, false).unwrap().archive, None, "empty");
}

#[test]
fn clear_keeps_the_baseline_of_an_edit_under_way() {
    let f = Fixture::new();
    let path = f.file("a.txt");
    fs::write(&path, OLD).unwrap();
    let id = f.begin(&path);
    assert_eq!(f.store.clear(false, false).unwrap().in_flight, 1);
    fs::write(&path, NEW).unwrap();
    assert_eq!(
        f.store.finish_edit(&context(), &path).unwrap(),
        Some(id.clone())
    );
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, NEW));
}

#[test]
fn archives_are_deleted_one_at_a_time_or_all_at_once() {
    let f = Fixture::new();
    let archives: Vec<String> = ["a", "b", "c"]
        .map(|name| {
            f.edit(&f.file(name), NEW);
            f.store.clear(true, true).unwrap().archive.unwrap()
        })
        .into();
    let history = f.dir.path().join("home/history");
    fs::create_dir(history.join("mine")).unwrap();
    for bad in ["..", "mine", "1-x", ""] {
        assert_eq!(f.store.history_delete(bad), Err(EditError::NotFound));
    }
    f.store.history_delete(&archives[1]).unwrap();
    let left: Vec<String> = f
        .store
        .history()
        .unwrap()
        .into_iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(left, [archives[2].clone(), archives[0].clone()]);
    f.store.history_delete_all().unwrap();
    assert_eq!(f.store.history().unwrap(), []);
    assert_eq!(fs::read_dir(&history).unwrap().count(), 1, "only 'mine'");
}

#[test]
fn accept_takes_only_the_content_that_was_seen() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    let seen = bytes(NEW).fingerprint();
    // The second one has the length of NEW.
    for other in [USER, b"now\nline\n", b""] {
        fs::write(&path, other).unwrap();
        assert_eq!(f.store.accept(&id, Some(&seen)), Err(EditError::Conflict));
        assert_eq!(fs::read(&path).unwrap(), other);
    }
    fs::remove_file(&path).unwrap();
    assert_eq!(f.store.accept(&id, Some(&seen)), Err(EditError::Conflict));
    assert!(!path.exists());
    assert_eq!(f.ids(), [vec![id.clone()], none(), none()]);
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, NEW));

    fs::write(&path, NEW).unwrap();
    f.store.accept(&id, Some(&seen)).unwrap();
    assert_eq!(f.ids(), [none(), vec![id], none()]);
}

#[test]
fn accepting_a_deletion_fails_once_the_file_is_back() {
    let f = Fixture::new();
    let (path, id) = f.edited();
    fs::remove_file(&path).unwrap();
    let seen = Content::Absent.fingerprint();
    fs::write(&path, b"").unwrap();
    assert_eq!(f.store.accept(&id, Some(&seen)), Err(EditError::Conflict));
    fs::remove_file(&path).unwrap();
    f.store.accept(&id, Some(&seen)).unwrap();
    assert_eq!(
        f.store.contents(&id).unwrap().proposed,
        Some(Content::Absent)
    );
}

#[test]
fn a_file_over_the_limit_is_accepted_only_while_unchanged() {
    let f = Fixture::new();
    let path = f.file("big.bin");
    let id = f.edit(&path, &vec![b'x'; MAX_CONTENT_BYTES as usize + 1]);
    let seen = f.store.contents(&id).unwrap().proposed.unwrap();
    let file = fs::File::options().write(true).open(&path).unwrap();
    let modified = file.metadata().unwrap().modified().unwrap();
    file.set_modified(modified + Duration::from_secs(1))
        .unwrap();
    let accept = || f.store.accept(&id, Some(&seen.fingerprint()));
    assert_eq!(accept(), Err(EditError::Conflict));
    file.set_modified(modified).unwrap();
    accept().unwrap();
}

#[test]
fn contents_reads_one_entry_and_checks_its_id() {
    let f = Fixture::new();
    let (_, id) = f.edited();
    let broken = f.edit(&f.file("b"), NEW);
    fs::write(f.entry_dir(&broken).join("entry.json"), "{").unwrap();
    assert_eq!(f.store.contents(&id).unwrap(), contents(OLD, NEW));
    let nested = format!("../review/{id}");
    for bad in [
        &broken,
        "../review",
        &nested,
        "",
        ".",
        "00",
        "lock",
        "stamp",
    ] {
        assert_eq!(f.store.contents(bad), Err(EditError::NotFound), "{bad}");
    }
}

#[test]
fn only_windows_takes_paths_that_differ_in_case_for_one_file() {
    let f = Fixture::new();
    // Files and folders that do not exist yet keep the case they were asked with.
    for (first, second) in [
        ("New.txt", "nEW.TXT"),
        ("Deep/Folder/file.rs", "dEEP/folder/FILE.RS"),
        ("\u{dc}bung.txt", "\u{fc}bung.TXT"),
    ] {
        let path = f.file(second);
        let id = f.begin(&f.file(first));
        let other = f.begin(&path);
        assert_eq!(id == other, cfg!(windows), "{second}");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, NEW).unwrap();
        let finished = f.store.finish_edit(&context(), &path).unwrap();
        assert_eq!(finished, Some(other), "{second}");
    }
}

#[test]
fn files_whose_path_hashes_collide_do_not_mix() {
    let f = Fixture::new();
    let [a, b] = ["a.txt", "b.txt"].map(|name| f.file(name));
    fs::write(&a, OLD).unwrap();
    fs::write(&b, USER).unwrap();
    let id_a = f.edit(&a, NEW);
    let id_b = f.begin(&b);
    // An id starts with the hash of its path: give `a`'s entry, the older one, `b`'s.
    assert_ne!(id_a[..16], id_b[..16]);
    let forged = format!("{}{}", &id_b[..16], &id_a[16..]);
    fs::rename(f.entry_dir(&id_a), f.entry_dir(&forged)).unwrap();
    let meta = f.entry_dir(&forged).join("entry.json");
    let json = fs::read_to_string(&meta).unwrap();
    fs::write(&meta, json.replace(&id_a, &forged)).unwrap();

    fs::write(&b, NEW).unwrap();
    let finished = f.store.finish_edit(&context(), &b).unwrap();
    assert_eq!(finished, Some(id_b.clone()));
    assert_eq!(f.store.contents(&id_b).unwrap(), contents(USER, NEW));
    // With nothing of its own pending, `b` still takes up nothing of `a`'s.
    f.store.accept(&id_b, None).unwrap();
    assert_eq!(f.store.finish_edit(&context(), &b).unwrap(), None);
    let next = f.begin(&b);
    assert!(next != forged && next != id_b, "{next}");
    assert_eq!(f.store.contents(&forged).unwrap(), contents(OLD, NEW));
}

#[test]
fn times_keep_rising_when_the_clock_goes_back() {
    let f = Fixture::new();
    let entries = || {
        let list = f.list();
        [list.pending, list.accepted, list.rejected].concat()
    };
    let updated = |id: &str| entries().iter().find(|e| e.id == id).unwrap().updated_ms;
    let newest = || entries().iter().map(|e| e.updated_ms).max().unwrap();
    let stamp = f.dir.path().join("home/review/stamp");

    let a = f.edit(&f.file("a.txt"), NEW);
    // As if the clock had been set back by years since the last change.
    let ahead = updated(&a) + 100_000_000_000;
    fs::write(&stamp, ahead.to_string()).unwrap();
    // A hook does not read the entries of other files, and still stamps after them.
    let b = f.edit(&f.file("b.txt"), NEW);
    assert!(updated(&b) > ahead);
    let c = f.edit(&f.file("c.txt"), NEW);
    assert!(updated(&c) > updated(&b));

    // Without the stamp file a hook goes on from its own file's entries.
    let before = updated(&b);
    fs::remove_file(&stamp).unwrap();
    f.edit(&f.file("b.txt"), USER);
    assert!(updated(&b) > before);

    // A call that reads every entry goes on from the newest, whatever became of the file.
    for lost in [None, Some(""), Some("soon"), Some("1")] {
        let before = newest();
        match lost {
            Some(text) => fs::write(&stamp, text).unwrap(),
            None => fs::remove_file(&stamp).unwrap(),
        }
        f.store.accept(&a, None).unwrap();
        assert!(updated(&a) > before, "{lost:?}");
        f.store.revert(&a, false).unwrap();
    }

    // Clearing takes the entries, not the last time given out.
    let before = newest();
    f.store.clear(false, true).unwrap();
    let d = f.edit(&f.file("d.txt"), NEW);
    assert!(updated(&d) > before);
    assert_eq!(f.list().skipped, []);
}
