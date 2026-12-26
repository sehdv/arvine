//! The disk work behind the edit review screen.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use arvine_mux::edits::{
    Archive, Cleared, Content, EditContents, EditEntry, EditError, EditState, EditStore,
    Fingerprint, Wrote, MAX_CONTENT_BYTES,
};
use arvine_mux::file_tree::{FileStatus, TreeFile};
use arvine_mux::text_diff::{diff, FileDiff};

use super::{Act, Counts, Diff, File, Target};

/// A result side as it was read: what an accept, or an act after a comparison, is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub(super) fingerprint: Fingerprint,
    /// None when it was only counted, not shown.
    pub(super) content: Option<Arc<Content>>,
}

impl Seen {
    fn shown(content: Content) -> Self {
        Self {
            fingerprint: content.fingerprint(),
            content: Some(Arc::new(content)),
        }
    }
}

#[derive(Debug)]
pub enum Job {
    Load {
        seq: u64,
        counts: HashMap<String, Counts>,
    },
    Diff {
        archive: Option<String>,
        entry: Box<EditEntry>,
        /// Take the result from the disk even if one is recorded.
        live: bool,
    },
    Act {
        target: Target,
        /// Go ahead whatever is on disk; after a comparison, only if it is still what that showed.
        force: bool,
        /// The path of a file being accepted or rejected: also read what a message about its
        /// comments needs, as one can be written while this runs.
        commented: Option<PathBuf>,
    },
    Compare {
        seq: u64,
        target: Target,
        path: PathBuf,
    },
    Clear {
        archive: bool,
        include_pending: bool,
        /// Ids of the pending entries listed when it was confirmed.
        listed: HashSet<String>,
    },
    OpenArchive(String),
    /// None deletes all.
    DeleteArchive(Option<String>),
}

#[derive(Debug)]
pub struct Loaded {
    pub(super) pending: Vec<File>,
    pub(super) accepted: Vec<File>,
    pub(super) rejected: Vec<File>,
    pub(super) archives: Vec<Archive>,
    pub(super) skipped: usize,
    pub(super) counts: HashMap<String, Counts>,
}

#[derive(Debug)]
pub enum Done {
    Loaded {
        seq: u64,
        result: Result<Loaded, EditError>,
    },
    Diff {
        archive: Option<String>,
        entry: Box<EditEntry>,
        diff: Diff,
        /// The result side; None if the diff failed.
        seen: Option<Seen>,
        /// The result was read from the disk.
        live: bool,
    },
    Acted {
        target: Target,
        /// Where replaced content was kept.
        result: Result<Option<PathBuf>, EditError>,
        /// For the comments: who wrote last and the diff, as they were before the act.
        decided: Option<(Option<Option<Wrote>>, Diff)>,
    },
    Compared {
        seq: u64,
        /// The left side is the original.
        original: bool,
        diff: Diff,
        /// The disk side; None if the comparison failed.
        seen: Option<Seen>,
    },
    Cleared {
        archive: bool,
        result: Result<Cleared, EditError>,
    },
    ArchiveOpened {
        id: String,
        result: Result<(Vec<File>, usize), EditError>,
    },
    ArchiveDeleted {
        id: Option<String>,
        result: Result<(), EditError>,
    },
}

/// Blocking: call off the UI thread.
pub fn run(job: Job, store: &EditStore) -> Done {
    match job {
        Job::Load { seq, counts } => Done::Loaded {
            seq,
            result: load(store, counts),
        },
        Job::Diff {
            archive,
            entry,
            live,
        } => {
            let contents = match &archive {
                Some(archive) => store.history_contents(archive, &entry.id),
                None => store.contents(&entry.id),
            };
            let sides = contents
                .map_err(|e| e.to_string())
                .and_then(|c| sides(&entry, c, archive.is_some(), live));
            let live = sides.as_ref().map_or(live, |s| s.live);
            let (diff, seen) = compared(sides.map(|s| (s.old, s.new)));
            Done::Diff {
                archive,
                entry,
                diff,
                seen,
                live,
            }
        }
        Job::Act {
            target,
            force,
            commented,
        } => {
            let id = &target.id;
            let decided = commented.map(|path| as_stored(store, id, &path));
            let result = still_as_shown(store, &target, force).and_then(|()| match target.act {
                Act::Accept => {
                    let seen = target.seen.as_ref().filter(|_| !force);
                    store
                        .accept(id, seen.map(|s| &s.fingerprint))
                        .map(|()| None)
                }
                Act::Reject => store.reject(id, force),
                Act::Reapply => store.reapply(id, force),
                Act::Revert => store.revert(id, force).map(|()| None),
            });
            Done::Acted {
                target,
                result,
                decided,
            }
        }
        Job::Compare { seq, target, path } => {
            let contents = store.contents(&target.id).map_err(|e| e.to_string());
            let sides = contents.and_then(|c| {
                let disk = read_disk(&path)?;
                let entry = listed(store, &target.id).map_err(|e| e.to_string())?;
                let outside = entry.is_some_and(|e| e.outside());
                let shown = target.seen.and_then(|s| s.content);
                // None is the original.
                let old = match target.act {
                    // Never shown: all of the change is new to the user.
                    Act::Accept => shown.map(Arc::unwrap_or_clone),
                    Act::Reapply => None,
                    // A reject also undoes an outside change the record holds; and with the disk
                    // back as recorded, the record would show nothing.
                    Act::Reject if outside || c.proposed.as_ref() == Some(&disk) => None,
                    _ => c.proposed,
                };
                let original = old.is_none();
                Ok((original, (old.unwrap_or(c.baseline), disk)))
            });
            let original = sides.as_ref().is_ok_and(|s| s.0);
            let (diff, seen) = compared(sides.map(|s| s.1));
            Done::Compared {
                seq,
                original,
                diff,
                seen,
            }
        }
        Job::Clear {
            archive,
            include_pending,
            listed,
        } => Done::Cleared {
            archive,
            result: only_listed(store, &listed)
                .and_then(|()| store.clear(archive, include_pending)),
        },
        Job::OpenArchive(id) => {
            let result = store.history_open(&id).map(|list| {
                let entries = [list.pending, list.accepted, list.rejected].concat();
                let contents = |entry: &str| store.history_contents(&id, entry);
                let files = describe(entries, &mut HashMap::new(), &contents, true);
                (files, list.skipped.len())
            });
            Done::ArchiveOpened { id, result }
        }
        Job::DeleteArchive(id) => {
            let result = match &id {
                Some(id) => store.history_delete(id),
                None => store.history_delete_all(),
            };
            Done::ArchiveDeleted { id, result }
        }
    }
}

/// A forced reject, re-apply or revert after a comparison covers only what that showed: a
/// conflict unless the file still holds it. An accept has the store check this itself.
// shortcut: the path is found by listing every entry, so one the list dropped always asks again,
// and the store reads the file once more after this; pass the fingerprint to the store, as
// `accept` takes it, when the store is next changed.
fn still_as_shown(store: &EditStore, target: &Target, force: bool) -> Result<(), EditError> {
    let seen = target.seen.as_ref();
    let Some(seen) = seen.filter(|_| force && target.act != Act::Accept) else {
        return Ok(());
    };
    // A file that can no longer be read is not as shown either.
    let disk = listed(store, &target.id)?.and_then(|e| read_disk(&e.path).ok());
    let same = disk.is_some_and(|disk| disk.fingerprint() == seen.fingerprint);
    same.then_some(()).ok_or(EditError::Conflict)
}

/// Who wrote the entry last, and its original against the disk, which is what an accept keeps and
/// a reject replaces.
// shortcut: the list drops a file that holds its original again, so its writer is not read and the
// last listed one stays; read the entry by id when the store is next changed.
fn as_stored(store: &EditStore, id: &str, path: &Path) -> (Option<Option<Wrote>>, Diff) {
    let wrote = listed(store, id).ok().flatten().map(|e| e.wrote);
    let contents = store.contents(id).map_err(|e| e.to_string());
    let diff = contents.and_then(|c| Ok(diff_contents(&c.baseline, &read_disk(path)?)));
    (wrote, diff)
}

/// The entry with this id, if the list shows it.
fn listed(store: &EditStore, id: &str) -> Result<Option<EditEntry>, EditError> {
    let list = store.list()?;
    let mut entries = [list.pending, list.accepted, list.rejected]
        .into_iter()
        .flatten();
    Ok(entries.find(|e| e.id == id))
}

/// A clear covers only the pending entries listed when it was confirmed: with any other one it
/// takes nothing, and the question is put again with the new number.
// shortcut: `clear` locks the store again, so a change that arrives in between is still taken;
// give `clear` the ids when the store is next changed.
fn only_listed(store: &EditStore, listed: &HashSet<String>) -> Result<(), EditError> {
    let pending = store.list()?.pending;
    let all = pending.iter().all(|e| listed.contains(&e.id));
    all.then_some(())
        .ok_or(EditError::PendingLeft(pending.len()))
}

fn load(store: &EditStore, mut counts: HashMap<String, Counts>) -> Result<Loaded, EditError> {
    let list = store.list()?;
    let archives = store.history()?;
    let contents = |id: &str| store.contents(id);
    let mut files = |entries| describe(entries, &mut counts, &contents, false);
    let (pending, accepted) = (files(list.pending), files(list.accepted));
    let rejected = files(list.rejected);
    let listed: HashSet<&str> = [&pending, &accepted, &rejected]
        .into_iter()
        .flatten()
        .map(|f| f.item.id.as_str())
        .collect();
    counts.retain(|id, _| listed.contains(id.as_str()));
    Ok(Loaded {
        pending,
        accepted,
        rejected,
        archives,
        skipped: list.skipped.len(),
        counts,
    })
}

/// Adds the tree names, status and counts. An entry that cannot be read is listed without counts.
// shortcut: an archive shows only after every entry is read and counted; list first and count
// later if that gets slow.
fn describe(
    entries: Vec<EditEntry>,
    counts: &mut HashMap<String, Counts>,
    contents: &dyn Fn(&str) -> Result<EditContents, EditError>,
    archived: bool,
) -> Vec<File> {
    let mut names: HashMap<PathBuf, (String, String)> = HashMap::new();
    let mut files = Vec::new();
    for entry in entries {
        // A result read from the disk can change under the same time.
        let known = counts.remove(&entry.id);
        let known = known.filter(|c| c.updated_ms == entry.updated_ms && !c.live);
        let found = known.or_else(|| {
            let sides = sides(&entry, contents(&entry.id).ok()?, archived, false).ok()?;
            Some(count(&entry, &sides))
        });
        if let Some(found) = &found {
            counts.insert(entry.id.clone(), found.clone());
        }
        let (status, added, removed) = found.map_or((FileStatus::Modified, 0, 0), |c| {
            (c.status, c.added, c.removed)
        });
        let (repo, worktree) = names
            .entry(entry.root.clone())
            .or_insert_with(|| root_names(&entry.root))
            .clone();
        let path = entry.path.strip_prefix(&entry.root).unwrap_or(&entry.path);
        files.push(TreeFile {
            repo,
            worktree,
            path: path.to_string_lossy().into_owned(),
            status,
            added,
            removed,
            item: entry,
        });
    }
    files
}

fn count(entry: &EditEntry, Sides { old, new, live }: &Sides) -> Counts {
    let (added, removed) = match diff_contents(old, new) {
        FileDiff::Text(text) => (text.added, text.removed),
        FileDiff::Binary | FileDiff::TooLarge => (0, 0),
    };
    Counts {
        updated_ms: entry.updated_ms,
        status: match (old, new) {
            (Content::Absent, _) => FileStatus::Added,
            (_, Content::Absent) => FileStatus::Deleted,
            _ => FileStatus::Modified,
        },
        added,
        removed,
        fingerprint: new.fingerprint(),
        live: *live,
    }
}

/// The original and the result.
struct Sides {
    old: Content,
    new: Content,
    /// The result was read from the disk.
    live: bool,
}

/// The disk has the result until one is recorded, and when `live` asks for it. A pending entry
/// whose recorded result changes nothing is listed because the disk differs, so there too.
fn sides(
    entry: &EditEntry,
    contents: EditContents,
    archived: bool,
    live: bool,
) -> Result<Sides, String> {
    let old = contents.baseline;
    let unchanged = |new: &Content| entry.state == EditState::Pending && *new == old;
    let (new, live) = match contents.proposed {
        Some(new) if archived || !(live || unchanged(&new)) => (new, false),
        None if archived => return Err("the result of this edit was not recorded".into()),
        _ => (read_disk(&entry.path)?, true),
    };
    Ok(Sides { old, new, live })
}

/// The diff of two sides, and the newer one as seen.
fn compared(sides: Result<(Content, Content), String>) -> (Diff, Option<Seen>) {
    match sides {
        Ok((old, new)) => (Ok(diff_contents(&old, &new)), Some(Seen::shown(new))),
        Err(e) => (Err(e), None),
    }
}

fn diff_contents(old: &Content, new: &Content) -> FileDiff {
    match (old, new) {
        (Content::Absent, Content::Absent) => diff(None, None),
        (Content::Absent, Content::Bytes(new)) => diff(None, Some(new)),
        (Content::Bytes(old), Content::Absent) => diff(Some(old), None),
        (Content::Bytes(old), Content::Bytes(new)) => diff(Some(old), Some(new)),
        _ => FileDiff::TooLarge,
    }
}

/// For display and [`still_as_shown`]; the store does its own checked reads before it acts.
fn read_disk(path: &Path) -> Result<Content, String> {
    let said = |e: std::io::Error| format!("the file could not be read: {e}");
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Content::Absent),
        Err(e) => return Err(said(e)),
    };
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    if meta.len() > MAX_CONTENT_BYTES {
        // The same values as the store takes, or the fingerprints would differ.
        let modified = meta.modified().map_err(said)?.duration_since(UNIX_EPOCH);
        return Ok(Content::TooLarge {
            len: meta.len(),
            modified_ns: modified.map_or(0, |d| d.as_nanos() as u64),
        });
    }
    fs::read(path).map(Content::Bytes).map_err(said)
}

/// Repository and worktree name of a root.
pub(crate) fn root_names(root: &Path) -> (String, String) {
    let name = root.file_name().unwrap_or(root.as_os_str());
    let name = name.to_string_lossy().into_owned();
    (main_repo(root).unwrap_or_else(|| name.clone()), name)
}

/// Name of the repository a linked worktree belongs to: its `.git` file names
/// `<repository>/.git/worktrees/<name>`. None for anything else, such as a submodule.
fn main_repo(root: &Path) -> Option<String> {
    let link = root.join(".git");
    if !link.is_file() {
        return None;
    }
    let text = fs::read_to_string(link).ok()?;
    let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    let target = root.join(target);
    // Resolves the `..` of a relative link.
    let target = fs::canonicalize(&target).unwrap_or(target);
    let worktrees = target.parent().filter(|p| p.ends_with("worktrees"))?;
    let git = worktrees.parent()?;
    let inside = git.parent().filter(|_| git.ends_with(".git"));
    let repo = inside.unwrap_or(git);
    Some(repo.file_name()?.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    use arvine_mux::edits::{EditContext, EditError, EditStore};
    use arvine_mux::text_diff::FileDiff;
    use tempfile::TempDir;

    use super::{run, Act, Done, Job, Seen, Target};
    use crate::edit_review::{Action, Ask, EditReview};

    fn context() -> EditContext {
        EditContext {
            agent: "agent".into(),
            workspace: 1,
            pane: 2,
        }
    }

    #[test]
    fn a_later_change_is_compared_with_the_recorded_result() {
        let dir = tempfile::tempdir().unwrap();
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let path = dir.path().join("a");
        let context = EditContext {
            agent: "agent".into(),
            workspace: 1,
            pane: 2,
        };
        fs::write(&path, "old\n").unwrap();
        let id = store.begin_edit(&context, &path).unwrap();
        fs::write(&path, "new\n").unwrap();
        store.finish_edit(&context, &path).unwrap();
        fs::write(&path, "new\nmine\n").unwrap();

        let target = Target {
            act: Act::Reject,
            id,
            name: "a".into(),
            seen: None,
        };
        let job = Job::Compare {
            seq: 0,
            target,
            path,
        };
        let Done::Compared {
            diff: Ok(FileDiff::Text(text)),
            ..
        } = run(job, &store)
        else {
            panic!("no comparison");
        };
        // From the original it would be two lines added and one removed.
        assert_eq!((text.added, text.removed), (1, 0));
    }

    /// "a", changed by an agent from "old" to "new" and put in the state that offers `act`.
    struct Entry {
        dir: TempDir,
        store: EditStore,
        id: String,
    }

    impl Entry {
        fn new(act: Act) -> Self {
            Self::with(act, true)
        }

        /// Without `recorded`, the agent's edit is begun and never finished.
        fn with(act: Act, recorded: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
            let id = String::new();
            let mut new = Self { dir, store, id };
            new.put(Some("old\n"));
            new.id = if recorded {
                new.agent_writes("new\n")
            } else {
                new.store.begin_edit(&context(), &new.path()).unwrap()
            };
            match act {
                Act::Reapply => drop(new.store.reject(&new.id, false).unwrap()),
                Act::Revert => new.store.accept(&new.id, None).unwrap(),
                Act::Accept | Act::Reject => {}
            }
            new
        }

        fn path(&self) -> PathBuf {
            self.dir.path().join("a")
        }

        /// Writes "a", or removes it.
        fn put(&self, text: Option<&str>) {
            match text {
                Some(text) => fs::write(self.path(), text).unwrap(),
                None => drop(fs::remove_file(self.path())),
            }
        }

        fn disk(&self) -> Option<String> {
            fs::read_to_string(self.path()).ok()
        }

        /// Returns the entry of the change.
        fn agent_writes(&self, text: &str) -> String {
            self.agent_writes_to("a", text)
        }

        fn agent_writes_to(&self, name: &str, text: &str) -> String {
            let path = self.dir.path().join(name);
            let id = self.store.begin_edit(&context(), &path).unwrap();
            fs::write(&path, text).unwrap();
            self.store.finish_edit(&context(), &path).unwrap();
            id
        }

        fn target(&self, act: Act, seen: Option<Seen>) -> Target {
            Target {
                act,
                id: self.id.clone(),
                name: "a".into(),
                seen,
            }
        }

        /// What a comparison of the entry shows now.
        fn compare(&self, act: Act) -> Option<Seen> {
            let job = Job::Compare {
                seq: 0,
                target: self.target(act, None),
                path: self.path(),
            };
            match run(job, &self.store) {
                Done::Compared { seen, .. } => seen,
                done => panic!("{done:?}"),
            }
        }

        fn act(&self, act: Act, seen: Option<Seen>, force: bool) -> Result<(), EditError> {
            let target = self.target(act, seen);
            let job = Job::Act {
                target,
                force,
                commented: None,
            };
            match run(job, &self.store) {
                Done::Acted { result, .. } => result.map(drop),
                done => panic!("{done:?}"),
            }
        }
    }

    /// What was seen of the result when the act was tried.
    #[derive(Debug, Clone, Copy)]
    enum Shown {
        Nothing,
        Counts,
        Text,
    }

    #[test]
    fn a_comparison_says_when_its_left_side_is_the_original() {
        // The left side's text and its name.
        let original = ("old", "the original");
        let entry = ("new", "what this entry recorded");
        // Act, seen before, whether the result was recorded, on disk at the comparison.
        for (act, shown, recorded, disk, (left, said)) in [
            (
                Act::Accept,
                Shown::Text,
                true,
                "mine\n",
                ("new", "what was shown"),
            ),
            (Act::Accept, Shown::Counts, true, "mine\n", original),
            (Act::Accept, Shown::Nothing, true, "mine\n", original),
            (Act::Reject, Shown::Nothing, true, "mine\n", entry),
            // The disk is as recorded, so the record would show nothing.
            (Act::Reject, Shown::Nothing, true, "new\n", original),
            (Act::Reject, Shown::Nothing, false, "mine\n", original),
            (Act::Revert, Shown::Nothing, true, "mine\n", entry),
            (Act::Reapply, Shown::Nothing, true, "mine\n", original),
        ] {
            let case = format!("{act:?}, {shown:?}, {recorded}, {disk:?}");
            let fixture = Entry::with(act, recorded);
            let seen = match shown {
                Shown::Nothing => None,
                Shown::Counts => fixture.compare(act).map(|s| Seen { content: None, ..s }),
                Shown::Text => fixture.compare(act),
            };
            fixture.put(Some(disk));
            let mut review = EditReview::new(true, true);
            let mut jobs = review.handle(Action::Reload);
            while let Some(job) = jobs.pop() {
                jobs.extend(review.finish(run(job, &fixture.store)));
            }
            review.ask = Some(Ask::Conflict(fixture.target(act, seen)));
            for job in review.handle(Action::Compare) {
                review.finish(run(job, &fixture.store));
            }

            let compare = review.compare.expect(&case);
            assert_eq!(compare.left(), said, "{case}");
            let Some(Ok(FileDiff::Text(text))) = compare.diff.as_deref() else {
                panic!("{case}: no diff");
            };
            let first = text.pair(0).and_then(|(old, ..)| old).unwrap();
            assert_eq!(first.text, left, "{case}");
        }
    }

    #[test]
    fn a_reject_comparison_starts_from_the_original_for_an_outside_change() {
        // The user changes the file between two of the agent's edits.
        fn between(entry: &Entry) {
            entry.put(Some("new\nmine\n"));
            entry.agent_writes("new\nmine\nagent\n");
        }
        // Name, act, whether the result was recorded, what happens before the comparison, then
        // its lines added and removed and whether its left side is the original.
        type Case = (&'static str, Act, bool, fn(&Entry), (usize, usize, bool));
        let cases: [Case; 5] = [
            (
                "between the edits",
                Act::Reject,
                true,
                between,
                (3, 1, true),
            ),
            (
                "after the edit",
                Act::Reject,
                true,
                |e| e.put(Some("new\nmine\n")),
                (1, 0, false),
            ),
            (
                "between and after",
                Act::Reject,
                true,
                |e| {
                    between(e);
                    e.put(Some("new\nmine\nagent\nlater\n"));
                },
                (4, 1, true),
            ),
            (
                "none recorded",
                Act::Reject,
                false,
                |e| e.put(Some("mine\n")),
                (1, 1, true),
            ),
            // Only a reject undoes the outside change: a revert compares with the record.
            (
                "accepted, then changed",
                Act::Revert,
                true,
                |e| {
                    between(e);
                    e.store.accept(&e.id, None).unwrap();
                    e.put(Some("new\nmine\nagent\nlater\n"));
                },
                (1, 0, false),
            ),
        ];
        for (name, act, recorded, before, expected) in cases {
            let entry = Entry::with(Act::Reject, recorded);
            before(&entry);
            let job = Job::Compare {
                seq: 0,
                target: entry.target(act, None),
                path: entry.path(),
            };
            let Done::Compared {
                original,
                diff: Ok(FileDiff::Text(text)),
                ..
            } = run(job, &entry.store)
            else {
                panic!("{name}: no comparison");
            };
            assert_eq!((text.added, text.removed, original), expected, "{name}");
        }
    }

    #[test]
    fn a_forced_act_after_a_comparison_takes_only_what_it_showed() {
        // On disk at the comparison and at the confirm; None is no file.
        let cases = [
            (Some("mine\n"), Some("mine\n")),
            (Some("mine\n"), Some("mine\nlater\n")),
            (Some("mine\n"), None),
            (None, Some("mine\n")),
            (None, None),
        ];
        for act in [Act::Reject, Act::Reapply, Act::Revert] {
            for (shown, now) in cases {
                let entry = Entry::new(act);
                entry.put(shown);
                let seen = entry.compare(act);
                entry.put(now);

                let result = entry.act(act, seen, true);
                let case = format!("{act:?}: shown {shown:?}, then {now:?}: {result:?}");
                let left = match (shown == now, act) {
                    (true, Act::Reject) => Some("old\n"),
                    (true, Act::Reapply) => Some("new\n"),
                    // A conflict writes nothing, and a revert never does.
                    _ => now,
                };
                assert_eq!(entry.disk().as_deref(), left, "{case}");
                match result {
                    Ok(()) => assert!(shown == now, "{case}"),
                    Err(EditError::Conflict) => assert!(shown != now, "{case}"),
                    Err(_) => panic!("{case}"),
                }
            }
        }
    }

    #[test]
    fn only_a_forced_reject_reapply_or_revert_is_held_to_what_was_shown() {
        // Act, whether it carries what a comparison showed, forced, on disk at the confirm.
        for (act, compared, force, now) in [
            // The warning's own confirm has shown nothing.
            (Act::Reject, false, true, "later\n"),
            (Act::Reapply, false, true, "later\n"),
            (Act::Revert, false, true, "later\n"),
            // Not forced, the store alone decides, and the disk is as the entry recorded it.
            (Act::Reject, true, false, "new\n"),
            (Act::Reapply, true, false, "old\n"),
            (Act::Revert, true, false, "new\n"),
            // A forced accept takes what is there.
            (Act::Accept, true, true, "later\n"),
        ] {
            let entry = Entry::new(act);
            entry.put(Some("mine\n"));
            let seen = entry.compare(act).filter(|_| compared);
            entry.put(Some(now));

            let result = entry.act(act, seen, force);
            assert!(result.is_ok(), "{act:?}, {compared}, {force}: {result:?}");
        }
    }

    #[test]
    fn an_entry_the_list_dropped_is_not_taken_unchecked() {
        let entry = Entry::new(Act::Reapply);
        entry.put(Some("mine\n"));
        let seen = entry.compare(Act::Reapply);
        // A later rejection of the same file takes this one off the list.
        let newer = entry.agent_writes("agent\n");
        entry.store.reject(&newer, false).unwrap();
        entry.put(Some("later\n"));

        let result = entry.act(Act::Reapply, seen, true);
        assert!(matches!(result, Err(EditError::Conflict)), "{result:?}");
        assert_eq!(entry.disk().as_deref(), Some("later\n"));
    }

    #[test]
    fn a_clear_takes_nothing_while_a_pending_entry_is_outside_its_ids() {
        // Confirmed or not, the entries whose ids the job gets (0 is accepted, 1 and 2 are
        // pending), and the number its refusal names.
        let cases: [(bool, &[usize], Option<usize>); 6] = [
            (true, &[1, 2], None),
            // An id that is no longer pending does not stop it.
            (true, &[0, 1, 2], None),
            (true, &[1], Some(2)),
            (true, &[], Some(2)),
            (false, &[], Some(2)),
            // Not confirmed, listed changes still wait.
            (false, &[1, 2], Some(2)),
        ];
        for archive in [true, false] {
            for (include_pending, given, refused) in cases {
                let entry = Entry::new(Act::Revert);
                let ids = [
                    entry.id.clone(),
                    entry.agent_writes_to("b", "new\n"),
                    entry.agent_writes_to("c", "new\n"),
                ];
                let job = Job::Clear {
                    archive,
                    include_pending,
                    listed: given.iter().map(|&i| ids[i].clone()).collect(),
                };
                let Done::Cleared { result, .. } = run(job, &entry.store) else {
                    panic!("not a clear");
                };

                let case = format!("{archive}, {include_pending}, {given:?}: {result:?}");
                let list = entry.store.list().unwrap();
                let archives = entry.store.history().unwrap().len();
                let left = (list.accepted.len(), list.pending.len(), archives);
                match refused {
                    None => assert_eq!(left, (0, 0, usize::from(archive)), "{case}"),
                    Some(count) => {
                        let said = matches!(result, Err(EditError::PendingLeft(n)) if n == count);
                        assert!(said, "{case}");
                        assert_eq!(left, (1, 2, 0), "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_refused_clear_is_asked_again_with_the_new_number() {
        let entry = Entry::new(Act::Reject);
        let mut review = EditReview::new(true, true);
        // The question, the pending files and the archives after the action.
        let mut press = |action| {
            let mut jobs = review.handle(action);
            while let Some(job) = jobs.pop() {
                jobs.extend(review.finish(run(job, &entry.store)));
            }
            (
                review.ask.clone(),
                review.pending.len(),
                review.archives.len(),
            )
        };
        press(Action::Reload);
        let asked = |pending| Some(Ask::Clear { pending });
        assert_eq!(press(Action::ClearSession), (asked(1), 1, 0));
        entry.agent_writes_to("b", "new\n");
        assert_eq!(press(Action::Confirm), (asked(2), 2, 0));
        assert_eq!(press(Action::Confirm), (None, 0, 1));
    }

    /// Keeps clippy's large_enum_variant quiet: a job result is moved by value.
    #[test]
    fn done_stays_small() {
        let size = std::mem::size_of::<Done>();
        assert!(size <= 300, "Done is {size} bytes");
    }
}
