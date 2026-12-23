//! State of the edit review screen: what is listed and selected, and what each button does.
//!
//! State changes happen in [`EditReview::handle`]; everything that touches the disk is a [`Job`]
//! the caller runs off the UI thread with [`run`] and hands back to [`EditReview::finish`].

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use arvine_mux::edits::{
    Archive, Cleared, Content, EditContents, EditEntry, EditError, EditStore, MAX_CONTENT_BYTES,
};
use arvine_mux::file_tree::{tree_rows, FileStatus, NodeKind, TreeFile, TreeRow};
use arvine_mux::text_diff::{diff, FileDiff};

pub type File = TreeFile<EditEntry>;
pub type Diff = Result<FileDiff, String>;

/// Busy key of a clear and of deleting all archives; entry and archive ids never look like it.
const SESSION: &str = "session";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Pending,
    Accepted,
    Rejected,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Accept,
    Reject,
    Reapply,
    Revert,
}

impl Act {
    /// The tab whose entries offer it.
    pub fn tab(self) -> Tab {
        match self {
            Self::Accept | Self::Reject => Tab::Pending,
            Self::Reapply => Tab::Rejected,
            Self::Revert => Tab::Accepted,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Accept => "Accept",
            Self::Reject => "Reject",
            Self::Reapply => "Re-apply",
            Self::Revert => "Revert to Pending",
        }
    }

    fn said(self, name: &str) -> String {
        match self {
            Self::Accept => format!("Accepted {name}"),
            Self::Reject => format!("Rejected {name}. The proposal is kept"),
            Self::Reapply => format!("{name} is back on disk and pending"),
            Self::Revert => format!("{name} is pending again, against its original"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Reload,
    /// Shows a tab with its first file selected.
    Tab(Tab),
    /// In review-all, the view sends this for the topmost file.
    Select(String),
    /// Opens or closes a tree row by its key.
    ToggleFolder(String),
    /// Opens or closes a fold of an entry's diff, or of the comparison while one is shown.
    ToggleFold(String, usize),
    ToggleReviewAll,
    Act(Act, String),
    /// Conflict warning: show the entry against the disk.
    Compare,
    /// Goes ahead with what the warning or the comparison is about.
    Confirm,
    /// Drops the warning, or closes the comparison.
    Cancel,
    ClearSession,
    OpenArchive(String),
    CloseArchive,
    DeleteArchive(String),
    DeleteAllArchives,
}

/// An action and the entry it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub act: Act,
    pub id: String,
    pub name: String,
}

/// A question that waits for `Confirm` or `Cancel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// The file differs from what its entry recorded, so the action changed nothing.
    Conflict(Target),
    Clear {
        pending: usize,
    },
    DeleteArchives,
}

/// What an entry recorded (old) against what is on disk (new).
#[derive(Debug)]
pub struct Compare {
    pub target: Target,
    /// None while loading.
    pub diff: Option<Diff>,
    pub open: HashSet<usize>,
    seq: u64,
}

#[derive(Debug, Default)]
pub struct OpenArchive {
    pub id: String,
    /// None while loading.
    pub files: Option<Vec<File>>,
    skipped: usize,
}

#[derive(Debug, Clone)]
pub struct Counts {
    updated_ms: u64,
    status: FileStatus,
    added: usize,
    removed: usize,
}

#[derive(Debug)]
pub enum Job {
    Load {
        seq: u64,
        counts: HashMap<String, Counts>,
    },
    Diff {
        archive: Option<String>,
        entry: EditEntry,
    },
    Act {
        target: Target,
        force: bool,
    },
    Compare {
        seq: u64,
        target: Target,
        path: PathBuf,
    },
    Clear {
        archive: bool,
        include_pending: bool,
    },
    OpenArchive(String),
    /// None deletes all.
    DeleteArchive(Option<String>),
}

#[derive(Debug)]
pub struct Loaded {
    pending: Vec<File>,
    accepted: Vec<File>,
    rejected: Vec<File>,
    archives: Vec<Archive>,
    skipped: usize,
    counts: HashMap<String, Counts>,
}

#[derive(Debug)]
pub enum Done {
    Loaded {
        seq: u64,
        result: Result<Loaded, EditError>,
    },
    Diff {
        archive: Option<String>,
        entry: EditEntry,
        diff: Diff,
    },
    Acted {
        target: Target,
        /// Where replaced content was kept.
        result: Result<Option<PathBuf>, EditError>,
    },
    Compared {
        seq: u64,
        diff: Diff,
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

#[derive(Debug, Default)]
struct Slot {
    /// Of the entry the diff was asked for.
    updated_ms: Option<u64>,
    diff: Option<Diff>,
}

#[derive(Debug, Default)]
pub struct EditReview {
    pub tab: Tab,
    pub pending: Vec<File>,
    pub accepted: Vec<File>,
    pub rejected: Vec<File>,
    pub archives: Vec<Archive>,
    pub archive: Option<OpenArchive>,
    /// The file the keys act on; in review-all, the topmost one.
    pub selected: Option<String>,
    pub review_all: bool,
    pub closed: HashSet<String>,
    /// Open folds by entry id.
    pub open_folds: HashMap<String, HashSet<usize>>,
    pub ask: Option<Ask>,
    pub compare: Option<Compare>,
    pub auto_advance: bool,
    pub keep_history: bool,
    status: Option<String>,
    load_error: Option<String>,
    skipped: usize,
    /// Diffs of the files on screen.
    diffs: HashMap<String, Slot>,
    counts: HashMap<String, Counts>,
    /// What an action is running on.
    busy: HashSet<String>,
    seq: u64,
    /// Loads up to this one are out of date.
    applied: u64,
}

impl EditReview {
    pub fn new(auto_advance: bool, keep_history: bool) -> Self {
        Self {
            auto_advance,
            keep_history,
            ..Self::default()
        }
    }

    /// Files of the shown tab; for History, those of the open archive.
    pub fn files(&self) -> &[File] {
        self.list(self.tab)
    }

    pub fn rows(&self) -> Vec<TreeRow> {
        tree_rows(self.files(), &self.closed)
    }

    /// Ids whose diffs are on screen, top to bottom.
    pub fn shown(&self) -> Vec<String> {
        if self.review_all {
            tree_order(&self.pending)
        } else {
            self.selected.iter().cloned().collect()
        }
    }

    /// None while loading.
    pub fn diff(&self, id: &str) -> Option<&Diff> {
        self.diffs.get(id)?.diff.as_ref()
    }

    pub fn status(&self) -> Vec<String> {
        let skipped = match &self.archive {
            Some(archive) => archive.skipped,
            None => self.skipped,
        };
        let skipped = (skipped > 0).then(|| format!("Entries that could not be read: {skipped}"));
        let lines = [self.status.clone(), self.load_error.clone(), skipped];
        lines.into_iter().flatten().collect()
    }

    pub fn handle(&mut self, action: Action) -> Vec<Job> {
        match action {
            Action::Reload => vec![self.load()],
            Action::Tab(tab) => {
                self.show(tab);
                self.selected = tree_order(self.files()).into_iter().next();
                self.load_diffs(false)
            }
            Action::Select(id) => {
                if !self.files().iter().any(|f| f.item.id == id) {
                    return Vec::new();
                }
                self.compare = None;
                self.selected = Some(id);
                self.load_diffs(false)
            }
            Action::ToggleFolder(key) => {
                toggle(&mut self.closed, key);
                Vec::new()
            }
            Action::ToggleFold(id, fold) => {
                let open = match &mut self.compare {
                    Some(compare) => &mut compare.open,
                    None => self.open_folds.entry(id).or_default(),
                };
                toggle(open, fold);
                Vec::new()
            }
            Action::ToggleReviewAll => {
                if self.review_all {
                    self.review_all = false;
                } else if !self.pending.is_empty() {
                    self.show(Tab::Pending);
                    self.review_all = true;
                    self.selected = tree_order(&self.pending).into_iter().next();
                }
                self.load_diffs(false)
            }
            Action::Act(act, id) if act.tab() == self.tab => self.act(act, id, false),
            Action::Act(..) => Vec::new(),
            Action::Compare => self.start_compare(),
            Action::Confirm => {
                let compare = &mut self.compare;
                let compared = || Some(Ask::Conflict(compare.take()?.target));
                match self.ask.take().or_else(compared) {
                    Some(Ask::Conflict(c)) => self.act(c.act, c.id, true),
                    Some(Ask::Clear { pending }) => self.clear(pending > 0),
                    Some(Ask::DeleteArchives) => self.delete_archive(None),
                    None => Vec::new(),
                }
            }
            Action::Cancel => {
                if self.ask.take().is_none() {
                    self.compare = None;
                }
                Vec::new()
            }
            Action::ClearSession if self.pending.is_empty() => self.clear(false),
            Action::ClearSession => {
                let pending = self.pending.len();
                self.ask = Some(Ask::Clear { pending });
                Vec::new()
            }
            Action::OpenArchive(id) => {
                self.show(Tab::History);
                self.selected = None;
                self.archive = Some(OpenArchive {
                    id: id.clone(),
                    ..OpenArchive::default()
                });
                vec![Job::OpenArchive(id)]
            }
            Action::CloseArchive => {
                self.archive = None;
                self.drop_missing();
                self.load_diffs(false)
            }
            Action::DeleteArchive(id) => self.delete_archive(Some(id)),
            Action::DeleteAllArchives => {
                self.ask = (!self.archives.is_empty()).then_some(Ask::DeleteArchives);
                Vec::new()
            }
        }
    }

    /// Takes a job's result; returns the jobs that follow from it.
    pub fn finish(&mut self, done: Done) -> Vec<Job> {
        match done {
            Done::Loaded { seq, result } => self.loaded(seq, result),
            Done::Diff {
                archive,
                entry,
                diff,
            } => {
                let shown = self.archive.as_ref().map(|a| &a.id) == archive.as_ref();
                let slot = self.diffs.get_mut(&entry.id).filter(|_| shown);
                if let Some(slot) = slot.filter(|s| s.updated_ms == Some(entry.updated_ms)) {
                    slot.diff = Some(diff);
                }
                Vec::new()
            }
            Done::Acted { target, result } => {
                self.busy.remove(&target.id);
                let (act, name) = (target.act, &target.name);
                match result {
                    Ok(kept) => {
                        let mut said = act.said(name);
                        if let Some(kept) = kept {
                            said += &format!(". The replaced content is at {}", kept.display());
                        }
                        self.status = Some(said);
                        self.leave(act.tab(), &target.id);
                    }
                    Err(EditError::Conflict) => self.ask = Some(Ask::Conflict(target)),
                    Err(e) => self.status = Some(format!("{} {name}: {e}", act.label())),
                }
                self.settled()
            }
            Done::Compared { seq, diff } => {
                if let Some(compare) = self.compare.as_mut().filter(|c| c.seq == seq) {
                    compare.diff = Some(diff);
                }
                Vec::new()
            }
            Done::Cleared { archive, result } => {
                self.busy.remove(SESSION);
                match result {
                    Ok(cleared) => self.status = Some(said_cleared(archive, &cleared)),
                    Err(EditError::PendingLeft(pending)) => {
                        self.ask = Some(Ask::Clear { pending });
                    }
                    Err(e) => self.status = Some(format!("Clear session: {e}")),
                }
                self.settled()
            }
            Done::ArchiveOpened { id, result } => {
                let Some(open) = self.archive.as_mut().filter(|a| a.id == id) else {
                    return Vec::new();
                };
                match result {
                    Ok((files, skipped)) => {
                        self.selected = tree_order(&files).into_iter().next();
                        open.files = Some(files);
                        open.skipped = skipped;
                        self.load_diffs(false)
                    }
                    Err(e) => {
                        self.archive = None;
                        self.status = Some(format!("Open archive: {e}"));
                        vec![self.load()]
                    }
                }
            }
            Done::ArchiveDeleted { id, result } => {
                self.busy.remove(id.as_deref().unwrap_or(SESSION));
                self.status = Some(match (result, &id) {
                    (Err(e), _) => format!("Delete history: {e}"),
                    (Ok(()), Some(_)) => "Archive deleted".into(),
                    (Ok(()), None) => "All history deleted".into(),
                });
                self.settled()
            }
        }
    }

    fn list(&self, tab: Tab) -> &[File] {
        match tab {
            Tab::Pending => &self.pending,
            Tab::Accepted => &self.accepted,
            Tab::Rejected => &self.rejected,
            Tab::History => {
                let files = self.archive.as_ref().and_then(|a| a.files.as_deref());
                files.unwrap_or_default()
            }
        }
    }

    fn show(&mut self, tab: Tab) {
        self.tab = tab;
        self.review_all = false;
        self.archive = None;
        self.compare = None;
    }

    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn load(&mut self) -> Job {
        Job::Load {
            seq: self.next_seq(),
            counts: self.counts.clone(),
        }
    }

    /// After an action: loads that began before it ended may show the old lists.
    fn settled(&mut self) -> Vec<Job> {
        self.applied = self.seq;
        let mut jobs = vec![self.load()];
        jobs.extend(self.load_diffs(false));
        jobs
    }

    /// Asks for the diffs on screen that are missing or outdated. `again` also repeats those that
    /// failed or that read the disk, where a change leaves no trace in the entry.
    fn load_diffs(&mut self, again: bool) -> Vec<Job> {
        let shown = self.shown();
        self.diffs.retain(|id, _| shown.contains(id));
        let archive = self.archive.as_ref().map(|a| a.id.clone());
        let files = self.list(self.tab).iter();
        let listed: HashMap<_, _> = files.map(|f| (&f.item.id, &f.item)).collect();
        let entries = shown.iter().filter_map(|id| listed.get(id).copied());
        let entries: Vec<EditEntry> = entries.cloned().collect();
        let mut jobs = Vec::new();
        for entry in entries {
            let slot = self.diffs.entry(entry.id.clone()).or_default();
            let current = slot.updated_ms == Some(entry.updated_ms);
            let unsure = matches!(slot.diff, Some(Err(_))) || !entry.agent_version_known();
            if current && !(again && unsure) {
                continue;
            }
            if !current {
                slot.updated_ms = Some(entry.updated_ms);
                slot.diff = None;
            }
            let archive = archive.clone();
            jobs.push(Job::Diff { archive, entry });
        }
        jobs
    }

    fn loaded(&mut self, seq: u64, result: Result<Loaded, EditError>) -> Vec<Job> {
        // While an action runs the lists may be half way; it loads them again when it ends.
        if seq <= self.applied || !self.busy.is_empty() {
            return Vec::new();
        }
        self.applied = seq;
        let loaded = match result {
            Ok(loaded) => loaded,
            Err(e) => {
                self.load_error = Some(format!("The review list could not be read: {e}"));
                return Vec::new();
            }
        };
        self.load_error = None;
        self.pending = loaded.pending;
        self.accepted = loaded.accepted;
        self.rejected = loaded.rejected;
        self.archives = loaded.archives;
        self.skipped = loaded.skipped;
        self.counts = loaded.counts;
        self.drop_missing();
        self.load_diffs(true)
    }

    /// Lets go of whatever is no longer listed.
    fn drop_missing(&mut self) {
        let kept = |open: &OpenArchive| self.archives.iter().any(|a| a.id == open.id);
        self.archive = self.archive.take().filter(kept);
        self.review_all &= !self.pending.is_empty();
        let listed = |tab, id: &str| self.list(tab).iter().any(|f| f.item.id == id);
        let gone = |c: &Target| !listed(c.act.tab(), &c.id);
        let selection_gone = self.selected.as_ref().is_some_and(|s| !listed(self.tab, s));
        let compare_gone = self.compare.as_ref().is_some_and(|c| gone(&c.target));
        let ask_gone = matches!(&self.ask, Some(Ask::Conflict(c)) if gone(c));
        if selection_gone {
            self.selected = None;
        }
        if compare_gone {
            self.compare = None;
        }
        if ask_gone {
            self.ask = None;
        }
        if let Some(Ask::Clear { pending }) = &mut self.ask {
            *pending = self.pending.len();
        }
    }

    /// Takes an acted file off its list and moves the selection on if it was on that file.
    fn leave(&mut self, tab: Tab, id: &str) {
        if self.tab == tab && self.selected.as_deref() == Some(id) {
            let order = tree_order(self.list(tab));
            let at = order.iter().position(|other| other == id);
            let next =
                at.and_then(|at| order.get(at + 1).or_else(|| order.get(at.checked_sub(1)?)));
            let advance = self.auto_advance || self.review_all;
            self.selected = next.filter(|_| advance).cloned();
        }
        for list in [&mut self.pending, &mut self.accepted, &mut self.rejected] {
            list.retain(|f| f.item.id != id);
        }
        self.drop_missing();
    }

    /// False when an action is already running on the same thing.
    fn start(&mut self, key: &str) -> bool {
        let started = self.busy.insert(key.into());
        if started {
            self.status = None;
        }
        started
    }

    fn act(&mut self, act: Act, id: String, force: bool) -> Vec<Job> {
        let file = self.list(act.tab()).iter().find(|f| f.item.id == id);
        let Some(name) = file.map(|f| f.path.clone()) else {
            return Vec::new();
        };
        if !self.start(&id) {
            return Vec::new();
        }
        let target = Target { act, id, name };
        vec![Job::Act { target, force }]
    }

    fn start_compare(&mut self) -> Vec<Job> {
        let conflict = |ask: &mut Ask| matches!(ask, Ask::Conflict(_));
        let Some(Ask::Conflict(target)) = self.ask.take_if(conflict) else {
            return Vec::new();
        };
        let files = self.list(target.act.tab());
        let Some(file) = files.iter().find(|f| f.item.id == target.id) else {
            return Vec::new();
        };
        let path = file.item.path.clone();
        let seq = self.next_seq();
        self.compare = Some(Compare {
            target: target.clone(),
            diff: None,
            open: HashSet::new(),
            seq,
        });
        vec![Job::Compare { seq, target, path }]
    }

    fn clear(&mut self, include_pending: bool) -> Vec<Job> {
        if !self.start(SESSION) {
            return Vec::new();
        }
        vec![Job::Clear {
            archive: self.keep_history,
            include_pending,
        }]
    }

    fn delete_archive(&mut self, id: Option<String>) -> Vec<Job> {
        if !self.start(id.as_deref().unwrap_or(SESSION)) {
            return Vec::new();
        }
        vec![Job::DeleteArchive(id)]
    }
}

fn toggle<T: std::hash::Hash + Eq>(set: &mut HashSet<T>, value: T) {
    if !set.remove(&value) {
        set.insert(value);
    }
}

/// Ids in the order the tree lists them, closed folders included.
fn tree_order(files: &[File]) -> Vec<String> {
    let rows = tree_rows(files, &HashSet::new());
    rows.iter()
        .filter_map(|row| match row.kind {
            NodeKind::File(index) => files.get(index).map(|f| f.item.id.clone()),
            _ => None,
        })
        .collect()
}

fn said_cleared(archive: bool, cleared: &Cleared) -> String {
    let mut said = match (&cleared.archive, archive) {
        (Some(_), _) => "Session archived under History".to_string(),
        (None, true) => "There was nothing to archive".to_string(),
        (None, false) => "Session cleared. History is off, so nothing was kept".to_string(),
    };
    let editing = cleared.in_flight;
    if editing > 0 {
        said += &format!(". Still being edited, so not cleared: {editing}");
    }
    said
}

/// Blocking: call off the UI thread.
pub fn run(job: Job, store: &EditStore) -> Done {
    match job {
        Job::Load { seq, counts } => Done::Loaded {
            seq,
            result: load(store, counts),
        },
        Job::Diff { archive, entry } => {
            let contents = match &archive {
                Some(archive) => store.history_contents(archive, &entry.id),
                None => store.contents(&entry.id),
            };
            let diff = contents
                .map_err(|e| e.to_string())
                .and_then(|c| sides(&entry, c, archive.is_some()))
                .map(|(old, new)| diff_contents(&old, &new));
            Done::Diff {
                archive,
                entry,
                diff,
            }
        }
        Job::Act { target, force } => {
            let id = &target.id;
            let result = match target.act {
                // Accepting never writes the file, so there is nothing to force.
                Act::Accept => store.accept(id).map(|()| None),
                Act::Reject => store.reject(id, force),
                Act::Reapply => store.reapply(id, force),
                Act::Revert => store.revert(id, force).map(|()| None),
            };
            Done::Acted { target, result }
        }
        Job::Compare { seq, target, path } => {
            let contents = store.contents(&target.id).map_err(|e| e.to_string());
            let diff = contents.and_then(|c| {
                let recorded = match target.act {
                    Act::Reapply => c.baseline,
                    _ => c.proposed.unwrap_or(c.baseline),
                };
                Ok(diff_contents(&recorded, &read_disk(&path)?))
            });
            Done::Compared { seq, diff }
        }
        Job::Clear {
            archive,
            include_pending,
        } => Done::Cleared {
            archive,
            result: store.clear(archive, include_pending),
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
// shortcut: each uncached entry opens the store, which reads all entries; batch it in the store
// if first loads of many hundred files get slow.
fn describe(
    entries: Vec<EditEntry>,
    counts: &mut HashMap<String, Counts>,
    contents: &dyn Fn(&str) -> Result<EditContents, EditError>,
    archived: bool,
) -> Vec<File> {
    let mut names: HashMap<PathBuf, (String, String)> = HashMap::new();
    let mut files = Vec::new();
    for entry in entries {
        let known = counts.get(&entry.id);
        let known = known.filter(|c| c.updated_ms == entry.updated_ms).cloned();
        let found = known.or_else(|| {
            let (old, new) = sides(&entry, contents(&entry.id).ok()?, archived).ok()?;
            let found = count(&entry, &old, &new);
            // Otherwise the result is read from disk, which can change under the same time.
            if entry.agent_version_known() {
                counts.insert(entry.id.clone(), found.clone());
            }
            Some(found)
        });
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

fn count(entry: &EditEntry, old: &Content, new: &Content) -> Counts {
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
    }
}

/// The original and the result. Until the result is recorded, the disk has it.
fn sides(
    entry: &EditEntry,
    contents: EditContents,
    archived: bool,
) -> Result<(Content, Content), String> {
    let new = match contents.proposed {
        Some(proposed) => proposed,
        None if archived => return Err("the result of this edit was not recorded".into()),
        None => read_disk(&entry.path)?,
    };
    Ok((contents.baseline, new))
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

/// For display only; the store does its own checked reads before it acts.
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
        return Ok(Content::TooLarge {
            len: meta.len(),
            modified_ns: 0,
        });
    }
    fs::read(path).map(Content::Bytes).map_err(said)
}

/// Repository and worktree name of a root.
fn root_names(root: &Path) -> (String, String) {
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
