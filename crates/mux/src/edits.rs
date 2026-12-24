//! On-disk record of what agents changed, file by file, so each change can be kept or undone.
//!
//! Layout: `<home>/review/<entry id>/` holds `entry.json` and raw content files. Content files
//! are never rewritten, so whatever `entry.json` names is complete. Clearing moves whole entry
//! folders to `<home>/history/<timestamp-id>/`. An entry id starts with a hash of its file's path,
//! and `<home>/review/stamp` holds the last time given out, so a hook reads only its own file's
//! entries.

mod disk;
mod model;

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use disk::{
    canonical, create_private_dir, read, refused, resolve, same_path, sync_parent, write_atomic,
    DiskFile,
};
pub use disk::{Content, MAX_CONTENT_BYTES};
use model::Stored;
pub use model::*;

const META: &str = "entry.json";
/// The file holding the last time given out.
const STAMP: &str = "stamp";
/// Prefix of a folder whose deletion has begun; the next call finishes it.
const DELETED: &str = "deleted-";

/// Every call takes the store's lock, so hook processes and the app can use it at once.
pub struct EditStore {
    review: PathBuf,
    history: PathBuf,
    lock_wait: Duration,
}

impl EditStore {
    pub fn new(home: &Path, lock_wait: Duration) -> Self {
        Self {
            review: home.join("review"),
            history: home.join("history"),
            lock_wait,
        }
    }

    /// Call before an edit. Returns the id of the file's pending entry.
    pub fn begin_edit(&self, context: &EditContext, path: &Path) -> Result<String> {
        let (path, root) = resolve(path)?;
        let store = self.open_only(&path_hash(&path))?;
        let editing = vec![context.clone()];
        let Some(mut entry) = store.pending(&path) else {
            return store.create(editing, &path, &root);
        };
        // An edit this pane still has under way was denied or failed.
        entry.end_edit(context);
        let disk = store.disk(&entry)?.content;
        let baseline = store.load_content(&entry, &entry.baseline)?;
        let edited = entry.latest.is_some() && !store.is_latest(&entry, &baseline)?;
        let idle = entry.editing.is_empty() && !edited;
        if idle && disk == baseline {
            let previous = entry.latest.take();
            entry.context = context.clone();
            entry.outside = false;
            entry.editing = editing;
            store.save(&entry)?;
            store.drop_content(&entry, previous);
            return Ok(entry.id);
        }
        entry.outside |= if edited {
            !store.is_latest(&entry, &disk)?
        } else {
            disk != baseline
        };
        entry.editing.push(context.clone());
        // Saved before it is replaced too: should a crash leave both, the older one is used.
        store.save(&entry)?;
        if !idle {
            return Ok(entry.id);
        }
        let id = store.create(editing, &path, &root)?;
        store.retire(entry)?;
        Ok(id)
    }

    /// Call after an edit, with the context it began with. Returns None when the file has no
    /// pending entry.
    pub fn finish_edit(&self, context: &EditContext, path: &Path) -> Result<Option<String>> {
        let (path, _) = resolve(path)?;
        let store = self.open_only(&path_hash(&path))?;
        let Some(mut entry) = store.pending(&path) else {
            return Ok(None);
        };
        let disk = store.disk(&entry)?;
        let under_way = entry.editing.len();
        entry.end_edit(context);
        // With the begin missed, a user's change before the edit would pass as the agent's.
        // shortcut: a begin left by a denied edit still matches, until the hook input tells
        // edits apart.
        if entry.editing.len() == under_way {
            store.mark_unrecorded(&mut entry, &disk.content)?;
        }
        // An edit that failed or was denied leaves what was on record.
        // shortcut: a user's change since the last edit, or another pane's still under way,
        // counts as this pane's, until begin_edit keeps what each edit started from.
        let known = entry.latest.as_ref().unwrap_or(&entry.baseline);
        // Content that cannot be read counts as changed: naming the writer must not cost the record.
        let changed = !store
            .load_content(&entry, known)
            .is_ok_and(|old| old == disk.content);
        let previous = entry.latest.clone();
        store.record(&mut entry, &disk)?;
        entry.updated_ms = store.stamp();
        if changed {
            entry.wrote = Some(Wrote {
                context: context.clone(),
                ms: entry.updated_ms,
            });
        }
        store.save(&entry)?;
        store.drop_content(&entry, previous);
        Ok(Some(entry.id))
    }

    pub fn list(&self) -> Result<EditList> {
        let mut store = self.open()?;
        let all = std::mem::take(&mut store.entries);
        let last_rejection = |e: &EditEntry| {
            let same_file = all.iter().filter(|other| same_path(&other.path, &e.path));
            same_file.filter_map(|other| other.rejected_ms).max() == e.rejected_ms
        };
        let shown = all.iter().filter(|e| match e.state {
            EditState::Pending => store.changed(e),
            EditState::Accepted => true,
            EditState::Rejected => last_rejection(e),
        });
        let shown = shown.cloned().collect();
        Ok(group(shown, std::mem::take(&mut store.skipped)))
    }

    /// Keeps what is on disk now. With `seen`, only if that is still the content it was taken
    /// from; None accepts whatever is there.
    pub fn accept(&self, id: &str, seen: Option<&Fingerprint>) -> Result<()> {
        let store = self.open()?;
        let mut entry = store.get(id, EditState::Pending)?;
        let disk = store.disk(&entry)?;
        if seen.is_some_and(|seen| disk.content.fingerprint() != *seen) {
            return Err(EditError::Conflict);
        }
        store.mark_unrecorded(&mut entry, &disk.content)?;
        store.record(&mut entry, &disk)?;
        store.close(entry, EditState::Accepted)
    }

    /// Restores the baseline; what was on disk becomes the proposal. With `force`, returns where
    /// the replaced content is kept.
    pub fn reject(&self, id: &str, force: bool) -> Result<Option<PathBuf>> {
        let store = self.open()?;
        let mut entry = store.get(id, EditState::Pending)?;
        if entry.too_large() {
            return Err(EditError::TooLarge);
        }
        let kept = store.swap(&mut entry, force)?;
        entry.rejected_ms = Some(store.stamp());
        store.close(entry, EditState::Rejected)?;
        Ok(kept)
    }

    /// Writes a rejected proposal back and returns the entry to Pending. With `force`, returns
    /// where the replaced content is kept.
    pub fn reapply(&self, id: &str, force: bool) -> Result<Option<PathBuf>> {
        let store = self.open()?;
        let mut entry = store.get(id, EditState::Rejected)?;
        let idle = store.idle_pending(&entry.path)?;
        let kept = store.swap(&mut entry, force)?;
        store.reopen(entry, idle)?;
        Ok(kept)
    }

    /// Returns an accepted entry to Pending. Disk is never written, so `force` only waives the
    /// check that the file is still as accepted.
    pub fn revert(&self, id: &str, force: bool) -> Result<()> {
        let store = self.open()?;
        let mut entry = store.get(id, EditState::Accepted)?;
        let idle = store.idle_pending(&entry.path)?;
        let disk = store.disk(&entry)?;
        if !store.is_latest(&entry, &disk.content)? {
            if !force {
                return Err(EditError::Conflict);
            }
            // An edit under way would otherwise record this change as the agent's.
            entry.outside = true;
        }
        store.reopen(entry, idle)
    }

    pub fn contents(&self, id: &str) -> Result<EditContents> {
        entry_contents(self.lock()?, self.review.clone(), id)
    }

    /// Empties the review list into a new archive, or deletes it. Unreadable entries stay.
    pub fn clear(&self, archive: bool, include_pending: bool) -> Result<Cleared> {
        let store = self.open()?;
        let (pending, done): (Vec<_>, Vec<_>) = store
            .entries
            .iter()
            .partition(|e| e.state == EditState::Pending);
        let changed = pending.iter().filter(|e| store.changed(e)).count();
        if changed > 0 && !include_pending {
            return Err(EditError::PendingLeft(changed));
        }
        // An agent may be about to write these; dropping the baseline would lose the edit. One
        // that also holds a change can go once a new entry has taken over the edit.
        let taken_over = |e: &EditEntry| {
            let create = |_| store.create(e.editing.clone(), &e.path, &e.root);
            include_pending && store.changed(e) && store.disk(e).and_then(create).is_ok()
        };
        let (in_flight, idle): (Vec<_>, Vec<_>) = pending
            .into_iter()
            .partition(|e| !e.editing.is_empty() && !taken_over(e));
        let moving: Vec<_> = done.into_iter().chain(idle).collect();
        let mut cleared = Cleared {
            archive: None,
            in_flight: in_flight.len(),
        };
        if archive && !moving.is_empty() {
            let id = format!("{}-{}", store.stamp(), random_id()?);
            let target = self.history.join(&id);
            create_private_dir(&target)?;
            for entry in moving {
                let to = target.join(&entry.id);
                fs::rename(store.dir.join(&entry.id), &to)?;
                sync_parent(&to);
            }
            cleared.archive = Some(id);
        } else {
            for entry in moving {
                delete_dir(&store.dir.join(&entry.id))?;
            }
        }
        Ok(cleared)
    }

    /// Archives, newest first.
    pub fn history(&self) -> Result<Vec<Archive>> {
        let _store = self.open()?;
        self.archives()
    }

    /// Every entry of one archive, as it was when cleared.
    pub fn history_open(&self, archive: &str) -> Result<EditList> {
        let _store = self.open()?;
        let (entries, skipped) = load(&self.archive_dir(archive)?, "")?;
        Ok(group(entries, skipped))
    }

    pub fn history_contents(&self, archive: &str, id: &str) -> Result<EditContents> {
        let lock = self.lock()?;
        entry_contents(lock, self.archive_dir(archive)?, id)
    }

    pub fn history_delete(&self, archive: &str) -> Result<()> {
        let _store = self.open()?;
        delete_dir(&self.archive_dir(archive)?)
    }

    pub fn history_delete_all(&self) -> Result<()> {
        let _store = self.open()?;
        for archive in self.archives()? {
            delete_dir(&self.history.join(archive.id))?;
        }
        Ok(())
    }

    fn archives(&self) -> Result<Vec<Archive>> {
        let mut archives = Vec::new();
        for id in folders(&self.history)? {
            if id.starts_with(DELETED) {
                let _ = fs::remove_dir_all(self.history.join(&id));
                continue;
            }
            if let Some(cleared_ms) = cleared_ms(&id) {
                let entries = folders(&self.history.join(&id))?.len();
                archives.push(Archive {
                    id,
                    cleared_ms,
                    entries,
                });
            }
        }
        archives.sort_by_key(|a| std::cmp::Reverse(a.cleared_ms));
        Ok(archives)
    }

    /// Only a listed archive has a folder, so an id can never name another path.
    fn archive_dir(&self, id: &str) -> Result<PathBuf> {
        // A folder being deleted has no time in its name.
        let known = cleared_ms(id).is_some() && folders(&self.history)?.iter().any(|n| n == id);
        known
            .then(|| self.history.join(id))
            .ok_or(EditError::NotFound)
    }

    fn open(&self) -> Result<Session> {
        self.open_only("")
    }

    /// Reads only the entries whose ids start with `prefix`.
    fn open_only(&self, prefix: &str) -> Result<Session> {
        let lock = self.lock()?;
        let (entries, skipped) = load(&self.review, prefix)?;
        Ok(Session {
            _lock: lock,
            dir: self.review.clone(),
            entries,
            skipped,
        })
    }

    /// Held until the file is dropped.
    fn lock(&self) -> Result<File> {
        create_private_dir(&self.review)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.review.join("lock"))?;
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(TryLockError::Error(e)) => return Err(e.into()),
                Err(TryLockError::WouldBlock) => {}
            }
            let left = self.lock_wait.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Err(EditError::LockTimeout);
            }
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
    }
}

/// The entries a call needs, as read under the lock, which is held until this is dropped.
struct Session {
    _lock: File,
    dir: PathBuf,
    entries: Vec<EditEntry>,
    skipped: Vec<Skipped>,
}

impl Session {
    fn get(&self, id: &str, state: EditState) -> Result<EditEntry> {
        let entry = self.entries.iter().find(|e| e.id == id);
        let entry = entry.ok_or(EditError::NotFound)?;
        if entry.state != state {
            return Err(EditError::WrongState(entry.state));
        }
        Ok(entry.clone())
    }

    /// The oldest one, should a crash have left two: it has the original baseline.
    fn pending(&self, path: &Path) -> Option<EditEntry> {
        let pending = self
            .entries
            .iter()
            .filter(|e| e.state == EditState::Pending && same_path(&e.path, path));
        pending.min_by_key(|e| e.created_ms).cloned()
    }

    /// The file's pending entry if it holds no change yet; one that does is an error.
    fn idle_pending(&self, path: &Path) -> Result<Option<EditEntry>> {
        match self.pending(path) {
            Some(entry) if self.changed(&entry) => Err(EditError::AlreadyPending(entry.id)),
            other => Ok(other),
        }
    }

    /// A time later than any given out before, so ordering survives clock changes.
    fn stamp(&self) -> u64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |d| d.as_millis() as u64);
        let file = self.dir.join(STAMP);
        let last = fs::read_to_string(&file).ok().and_then(|t| t.parse().ok());
        // The loaded entries stand in should the file be missing or unreadable.
        let newest = last.max(self.entries.iter().map(|e| e.updated_ms).max());
        let stamp = now.max(newest.map_or(0, |ms: u64| ms.saturating_add(1)));
        // Not worth failing a call over: the entries read still keep their order.
        let _ = fs::write(&file, stamp.to_string());
        stamp
    }

    /// A new entry for the edits under way, at least one; it carries the first one's context.
    fn create(&self, editing: Vec<EditContext>, path: &Path, root: &Path) -> Result<String> {
        let disk = read(path)?;
        let now = self.stamp();
        let mut entry = EditEntry {
            id: format!("{}{}", path_hash(path), random_id()?),
            path: path.to_path_buf(),
            root: root.to_path_buf(),
            context: editing[0].clone(),
            created_ms: now,
            updated_ms: now,
            state: EditState::Pending,
            wrote: None,
            baseline: Stored::Absent,
            latest: None,
            saved: Vec::new(),
            rejected_ms: None,
            editing,
            outside: false,
            mode: disk.mode,
        };
        let dir = self.dir.join(&entry.id);
        create_private_dir(&dir)?;
        let stored = self.store(&entry, &disk.content).and_then(|baseline| {
            entry.baseline = baseline;
            self.save(&entry)
        });
        if let Err(e) = stored {
            let _ = fs::remove_dir_all(&dir);
            return Err(e);
        }
        Ok(entry.id)
    }

    fn save(&self, entry: &EditEntry) -> Result<()> {
        let json = serde_json::to_vec_pretty(entry).map_err(|e| EditError::Io(e.to_string()))?;
        let dir = self.dir.join(&entry.id);
        write_atomic(&dir.join(META), &dir.join("tmp"), &json, None, || Ok(()))
    }

    fn store(&self, entry: &EditEntry, content: &Content) -> Result<Stored> {
        Ok(match content {
            Content::Absent => Stored::Absent,
            Content::TooLarge { len, modified_ns } => Stored::TooLarge {
                len: *len,
                modified_ns: *modified_ns,
            },
            Content::Bytes(bytes) => {
                let name = random_id()?;
                let dir = self.dir.join(&entry.id);
                write_atomic(&dir.join(&name), &dir.join("tmp"), bytes, None, || Ok(()))?;
                Stored::File(name)
            }
        })
    }

    fn load_content(&self, entry: &EditEntry, stored: &Stored) -> Result<Content> {
        Ok(match stored {
            Stored::Absent => Content::Absent,
            Stored::TooLarge { len, modified_ns } => Content::TooLarge {
                len: *len,
                modified_ns: *modified_ns,
            },
            Stored::File(name) => Content::Bytes(fs::read(self.dir.join(&entry.id).join(name))?),
        })
    }

    fn contents(&self, id: &str) -> Result<EditContents> {
        let entry = self.entries.iter().find(|e| e.id == id);
        let entry = entry.ok_or(EditError::NotFound)?;
        let proposed = entry.latest.as_ref();
        Ok(EditContents {
            baseline: self.load_content(entry, &entry.baseline)?,
            proposed: proposed.map(|p| self.load_content(entry, p)).transpose()?,
        })
    }

    /// Reads the entry's file, refusing it if a link was put in its path since.
    fn disk(&self, entry: &EditEntry) -> Result<DiskFile> {
        if !same_path(&canonical(&entry.path)?, &entry.path) {
            return Err(refused(&entry.path, "the path now leads elsewhere"));
        }
        read(&entry.path)
    }

    fn is_latest(&self, entry: &EditEntry, content: &Content) -> Result<bool> {
        match &entry.latest {
            Some(latest) => Ok(self.load_content(entry, latest)? == *content),
            None => Ok(false),
        }
    }

    /// What was not on record is not known to be the agent's, so a later reject must ask. Call
    /// before `record`.
    fn mark_unrecorded(&self, entry: &mut EditEntry, disk: &Content) -> Result<()> {
        let known = entry.latest.as_ref().unwrap_or(&entry.baseline);
        entry.outside |= self.load_content(entry, known)? != *disk;
        Ok(())
    }

    /// Makes what is on disk the entry's latest content.
    fn record(&self, entry: &mut EditEntry, disk: &DiskFile) -> Result<()> {
        entry.mode = disk.mode.or(entry.mode);
        if !self.is_latest(entry, &disk.content)? {
            entry.latest = Some(self.store(entry, &disk.content)?);
        }
        Ok(())
    }

    /// Deletes a former latest content, unless the entry still names it.
    fn drop_content(&self, entry: &EditEntry, previous: Option<Stored>) {
        if let Some(Stored::File(name)) = previous.filter(|p| Some(p) != entry.latest.as_ref()) {
            if !entry.saved.contains(&name) {
                let _ = fs::remove_file(self.dir.join(&entry.id).join(name));
            }
        }
    }

    /// Whether there is anything to review. A file that cannot be read counts, so it is seen.
    fn changed(&self, entry: &EditEntry) -> bool {
        let differs = || -> Result<bool> {
            let baseline = self.load_content(entry, &entry.baseline)?;
            let edited = entry.latest.is_some() && !self.is_latest(entry, &baseline)?;
            Ok(edited || self.disk(entry)?.content != baseline)
        };
        differs().unwrap_or(true)
    }

    /// Puts the other side of the entry on disk: the baseline of a pending entry, the proposal
    /// of a rejected one. The replaced content is on record before the file is touched. The
    /// caller saves the new state; until then a crash leaves a call that can be repeated.
    fn swap(&self, entry: &mut EditEntry, force: bool) -> Result<Option<PathBuf>> {
        let rejecting = entry.state == EditState::Pending;
        let disk = self.disk(entry)?;
        let contents = self.contents(&entry.id)?;
        let baseline = Some(contents.baseline);
        let (recorded, target) = if rejecting {
            (contents.proposed, baseline)
        } else {
            (baseline, contents.proposed)
        };
        let target = target.ok_or(EditError::NotFound)?;
        if entry.latest.is_some() && disk.content == target {
            return Ok(None);
        }
        let expected = recorded.as_ref() == Some(&disk.content);
        if !force && (!expected || rejecting && entry.outside) {
            return Err(EditError::Conflict);
        }
        if matches!(disk.content, Content::TooLarge { .. }) {
            return Err(EditError::TooLarge);
        }
        if disk.readonly {
            return Err(EditError::ReadOnly(entry.path.clone()));
        }

        let before = entry.clone();
        entry.mode = disk.mode.or(entry.mode);
        let replaced = match (expected, rejecting) {
            (false, _) => self.store(entry, &disk.content)?,
            (true, true) => entry.latest.clone().unwrap_or(Stored::Absent),
            (true, false) => entry.baseline.clone(),
        };
        if rejecting {
            entry.latest = Some(replaced.clone());
            // Content that was not on record is not known to be the agent's.
            entry.outside |= !expected;
        }
        let mut kept = None;
        if let (true, Stored::File(name)) = (force, replaced) {
            kept = Some(self.dir.join(&entry.id).join(&name));
            entry.saved.push(name);
        }
        self.save(entry)?;
        if let Err(e) = self.put(entry, &disk.content, &target) {
            let _ = self.save(&before);
            return Err(e);
        }
        Ok(kept)
    }

    /// Writes or deletes the entry's file, unless it stopped being `expected` meanwhile.
    fn put(&self, entry: &EditEntry, expected: &Content, target: &Content) -> Result<()> {
        let path = &entry.path;
        let unchanged = || {
            let same = self.disk(entry)?.content == *expected;
            same.then_some(()).ok_or(EditError::Conflict)
        };
        match target {
            Content::TooLarge { .. } => Err(EditError::TooLarge),
            Content::Absent => {
                unchanged()?;
                fs::remove_file(path)?;
                sync_parent(path);
                Ok(())
            }
            Content::Bytes(bytes) => {
                if let Some(folder) = path.parent() {
                    fs::create_dir_all(folder)?;
                }
                let tmp = path.with_file_name(format!(".review-{}.tmp", entry.id));
                write_atomic(path, &tmp, bytes, entry.mode, unchanged)
            }
        }
    }

    /// Saves the review decision. For edits under way the baseline is taken now, because their
    /// begin_edit came before the decision.
    fn close(&self, mut entry: EditEntry, state: EditState) -> Result<()> {
        let editing = std::mem::take(&mut entry.editing);
        entry.state = state;
        entry.updated_ms = self.stamp();
        self.save(&entry)?;
        if !editing.is_empty() {
            // The decision is saved; failing here must not report it as failed.
            let _ = self.create(editing, &entry.path, &entry.root);
        }
        Ok(())
    }

    /// Returns the entry to Pending, in place of the file's idle pending entry.
    fn reopen(&self, mut entry: EditEntry, idle: Option<EditEntry>) -> Result<()> {
        entry.state = EditState::Pending;
        entry.updated_ms = self.stamp();
        entry.editing = idle.as_ref().map_or(Vec::new(), |i| i.editing.clone());
        self.save(&entry)?;
        idle.map_or(Ok(()), |idle| self.retire(idle))
    }

    /// Takes a pending entry without a change off the list.
    fn retire(&self, mut idle: EditEntry) -> Result<()> {
        if idle.saved.is_empty() {
            return delete_dir(&self.dir.join(idle.id));
        }
        // It keeps content the user may want back.
        idle.state = EditState::Accepted;
        idle.editing.clear();
        self.save(&idle)
    }
}

/// Reads only this entry's folder, so another broken entry does not matter.
fn entry_contents(lock: File, dir: PathBuf, id: &str) -> Result<EditContents> {
    let folder = dir.join(id);
    // Ids are ours: hex only, so one can never lead to another folder.
    let ours = id.bytes().all(|b| b.is_ascii_hexdigit())
        && fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir());
    let entry = ours.then(|| load_entry(&folder, id).ok()).flatten();
    let store = Session {
        _lock: lock,
        dir,
        entries: entry.into_iter().collect(),
        skipped: Vec::new(),
    };
    store.contents(id)
}

/// The time an archive was cleared, from its folder name.
fn cleared_ms(archive: &str) -> Option<u64> {
    archive.split_once('-').and_then(|(ms, _)| ms.parse().ok())
}

fn group(mut entries: Vec<EditEntry>, skipped: Vec<Skipped>) -> EditList {
    entries.sort_by_key(|e| std::cmp::Reverse(e.updated_ms));
    let mut list = EditList {
        skipped,
        ..EditList::default()
    };
    for entry in entries {
        match entry.state {
            EditState::Pending => list.pending.push(entry),
            EditState::Accepted => list.accepted.push(entry),
            EditState::Rejected => list.rejected.push(entry),
        }
    }
    list
}

/// Reads the entry folders in `dir` whose names start with `prefix`; the ones that cannot be
/// trusted are reported, not touched.
fn load(dir: &Path, prefix: &str) -> Result<(Vec<EditEntry>, Vec<Skipped>)> {
    let (mut entries, mut skipped) = (Vec::new(), Vec::new());
    let wanted = |name: &String| name.starts_with(prefix) || name.starts_with(DELETED);
    for name in folders(dir)?.into_iter().filter(wanted) {
        let path = dir.join(&name);
        if name.starts_with(DELETED) {
            let _ = fs::remove_dir_all(&path);
            continue;
        }
        match load_entry(&path, &name) {
            Ok(entry) => entries.push(entry),
            Err(reason) => skipped.push(Skipped { path, reason }),
        }
    }
    Ok((entries, skipped))
}

fn load_entry(dir: &Path, name: &str) -> std::result::Result<EditEntry, String> {
    let json = fs::read(dir.join(META)).map_err(|e| format!("{META}: {e}"))?;
    let entry: EditEntry = serde_json::from_slice(&json).map_err(|e| format!("{META}: {e}"))?;
    if entry.id != name || !entry.root.is_absolute() || !entry.path.starts_with(&entry.root) {
        return Err(format!("{META}: id or path does not fit"));
    }
    for stored in [Some(&entry.baseline), entry.latest.as_ref()] {
        if let Some(Stored::File(file)) = stored {
            // Names are ours: hex only, so one can never lead to another folder.
            let ours = file.bytes().all(|b| b.is_ascii_hexdigit());
            if !ours || !dir.join(file).is_file() {
                return Err(format!("content {file} is missing"));
            }
        }
    }
    Ok(entry)
}

fn folders(dir: &Path) -> Result<Vec<String>> {
    let read = match fs::read_dir(dir) {
        Ok(read) => read,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut names = Vec::new();
    for item in read {
        let item = item?;
        if item.file_type()?.is_dir() {
            names.extend(item.file_name().into_string().ok());
        }
    }
    Ok(names)
}

/// Renames first, so a deletion cut short never leaves half an entry under its own name.
fn delete_dir(dir: &Path) -> Result<()> {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    let doomed = dir.with_file_name(format!("{DELETED}{name}"));
    fs::rename(dir, &doomed)?;
    Ok(fs::remove_dir_all(&doomed)?)
}

/// Starts the ids of a file's entries, so they can be told by folder name alone. Equal for the
/// canonical paths `same_path` calls equal. Ids are stored, so this is FNV-1a: the standard
/// library's hasher may differ between toolchains.
fn path_hash(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.into_owned()
    };
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn random_id() -> Result<String> {
    let mut bytes = [0u8; 8];
    getrandom::getrandom(&mut bytes).map_err(|e| EditError::Io(format!("random id: {e}")))?;
    Ok(format!("{:016x}", u64::from_ne_bytes(bytes)))
}
