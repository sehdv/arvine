//! State of the edit review screen: what is listed and selected, and what each button does.
//!
//! State changes happen in [`EditReview::handle`]; everything that touches the disk is a [`Job`]
//! the caller runs off the UI thread with [`run`] and hands back to [`EditReview::finish`].

mod jobs;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use arvine_mux::edits::{Archive, Cleared, EditContext, EditEntry, EditError, Fingerprint, Wrote};
use arvine_mux::file_tree::{tree_rows, FileStatus, NodeKind, TreeFile, TreeRow};
use arvine_mux::text_diff::FileDiff;

use crate::comment_store::{Holder, Saved};
use crate::line_comments::{message, Comment, LineComments, Side};

pub(crate) use jobs::root_names;
pub use jobs::{run, Done, Job, Loaded, Seen};

pub type File = TreeFile<EditEntry>;
pub type Diff = Result<FileDiff, String>;

/// Busy key of a clear and of deleting all archives; entry and archive ids never look like it.
const SESSION: &str = "session";

/// Why a message has no pane.
const BEFORE_START: &str = "edited before arvine was last started";
const NOT_PENDING: &str = "the change is no longer waiting for review";

/// Comments on a file, to be pasted into a pane or kept as unsent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The file, as the tree names it.
    pub name: String,
    pub text: String,
    /// The pane that wrote the file, or why there is none.
    pub to: Result<EditContext, &'static str>,
}

/// The comments of an entry, with what a message needs once the entry is gone.
#[derive(Debug)]
struct Noted {
    name: String,
    /// Root of its repository.
    repo: PathBuf,
    wrote: Option<Wrote>,
    comments: LineComments,
    /// The comments that came back, with their line as saved and their text as added.
    // shortcut: one rewritten word for word after a delete takes the old time, keep it on
    // the comment itself if that matters.
    taken: Vec<Saved>,
}

impl Noted {
    fn new(file: &File) -> Self {
        Self {
            name: file.path.clone(),
            repo: file.item.root.clone(),
            wrote: file.item.wrote.clone(),
            comments: LineComments::default(),
            taken: Vec::new(),
        }
    }

    /// The comments as they would be saved now, the open input included.
    fn unsent(&self) -> Vec<Saved> {
        let finished = |comment: &Comment| {
            let mut one = LineComments::default();
            one.add(comment.clone(), 0);
            one.take().pop()
        };
        let mut list = self.comments.list().to_vec();
        if let Some((at, typed)) = self.comments.draft() {
            // An emptied input has not removed its comment yet.
            match (at, finished(typed)) {
                (Some(at), Some(typed)) => list[at] = typed,
                (None, Some(typed)) => list.push(typed),
                (_, None) => {}
            }
        }
        // Equal comments can have different times, so the one on its saved line comes first.
        let mut taken: Vec<&Saved> = self.taken.iter().collect();
        let mut saved_at = vec![0; list.len()];
        for on_its_line in [true, false] {
            for (c, at) in list.iter().zip(&mut saved_at).filter(|(_, at)| **at == 0) {
                let its = |t: &&Saved| {
                    (t.side, &t.quoted, &t.text) == (c.side, &c.quoted, &c.text)
                        && (!on_its_line || t.line == c.line)
                };
                if let Some(found) = taken.iter().position(its) {
                    *at = taken.remove(found).saved_at;
                }
            }
        }
        list.into_iter()
            .zip(saved_at)
            .map(|(c, saved_at)| Saved {
                holder: Holder::Edit,
                repo: self.repo.clone(),
                file: self.name.clone(),
                side: c.side,
                line: c.line,
                text: c.text,
                quoted: c.quoted,
                saved_at,
            })
            .collect()
    }
}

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
    /// Shows an entry's whole file, or its changes only; open folds stay.
    ToggleWhole(String),
    /// Selects a file, leaves review-all and a comparison and shows it whole at its first
    /// change; back to changes only if [`EditReview::shows_whole`] it already.
    OpenWhole(String),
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
    /// The content the user means: an accept takes only this, and so does an act confirmed in
    /// a comparison.
    seen: Option<Seen>,
}

/// A question that waits for `Confirm` or `Cancel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// The file differs from what its entry recorded or from what was seen, so the action changed
    /// nothing.
    Conflict(Target),
    Clear {
        pending: usize,
    },
    DeleteArchives,
}

/// What an entry recorded, what was shown or the original (old) against what is on disk (new).
#[derive(Debug)]
pub struct Compare {
    pub target: Target,
    /// None while loading.
    pub diff: Option<Arc<Diff>>,
    /// See [`EditReview::loaded_diff`].
    pub number: u64,
    pub open: HashSet<usize>,
    /// The left side is the original; false while loading.
    original: bool,
    /// The disk side.
    seen: Option<Seen>,
    seq: u64,
}

impl Compare {
    /// What the left side is.
    pub fn left(&self) -> &'static str {
        match self.target.act {
            _ if self.original => "the original",
            Act::Accept => "what was shown",
            _ => "what this entry recorded",
        }
    }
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
    /// Of the result counted.
    fingerprint: Fingerprint,
    /// The result was read from the disk, so these are not reused.
    live: bool,
}

#[derive(Debug, Default)]
struct Slot {
    /// Of the entry the diff was asked for.
    updated_ms: Option<u64>,
    diff: Option<Arc<Diff>>,
    /// Changes whenever `diff` is replaced.
    number: u64,
    /// The result side of `diff`.
    seen: Option<Seen>,
    /// The result is taken from the disk, where a change leaves no trace in the entry.
    live: bool,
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
    /// Ids shown as the whole file.
    whole: HashSet<String>,
    /// The file the view has yet to scroll to its first change.
    scroll: Option<String>,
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
    /// Line comments by entry id.
    comments: HashMap<String, Noted>,
    /// Comments that came back and whose file is not pending.
    waiting: Vec<Saved>,
    /// Messages not yet taken for delivery.
    messages: Vec<Message>,
    /// A writer from before this may name a pane of an earlier run.
    started_ms: u64,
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
            // The clock of the store's entries. Without one, no pane is trusted.
            started_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(u64::MAX, |d| d.as_millis() as u64),
            ..Self::default()
        }
    }

    /// Takes another time than now as the start of this app.
    pub fn started_at(mut self, ms: u64) -> Self {
        self.started_ms = ms;
        self
    }

    pub fn comments(&self, id: &str) -> Option<&LineComments> {
        self.comments.get(id).map(|noted| &noted.comments)
    }

    /// Saved comments of an entry.
    pub fn comment_count(&self, id: &str) -> usize {
        self.comments(id).map_or(0, LineComments::count)
    }

    /// Every comment that was not sent yet, sorted by repository, file and line.
    pub fn unsent(&self) -> Vec<Saved> {
        let mut all = self.waiting.clone();
        all.extend(self.comments.values().flat_map(Noted::unsent));
        all.sort_by(|a, b| {
            let key = |s: &Saved| (s.line, s.side == Side::New, s.saved_at);
            (&a.repo, &a.file, key(a), &a.text).cmp(&(&b.repo, &b.file, key(b), &b.text))
        });
        all
    }

    /// Puts saved comments of this screen back. One whose file is not pending waits for it.
    pub fn take_back(&mut self, list: Vec<Saved>) {
        for saved in list.into_iter().filter(|s| s.holder == Holder::Edit) {
            let there = |w: &Saved| {
                let at = Saved {
                    saved_at: saved.saved_at,
                    ..w.clone()
                };
                at == saved
            };
            if !self.waiting.iter().any(there) {
                self.waiting.push(saved);
            }
        }
        self.restore();
    }

    /// Moves the waiting comments whose file is pending to it.
    fn restore(&mut self) {
        // How many comments each file had before this call: only those can be the same as
        // one that comes back, two that come back together are two.
        let mut had = HashMap::new();
        for saved in std::mem::take(&mut self.waiting) {
            let here = |f: &&File| f.item.root == saved.repo && f.path == saved.file;
            let Some(file) = self.pending.iter().find(here) else {
                self.waiting.push(saved);
                continue;
            };
            let mut one = LineComments::default();
            let comment = Comment {
                side: saved.side,
                line: saved.line,
                quoted: saved.quoted.clone(),
                text: saved.text.clone(),
                lost: false,
            };
            one.add(comment, 0);
            let Some(text) = one.list().first().map(|c| c.text.clone()) else {
                continue;
            };
            let came = Saved { text, ..saved };
            let noted = self.comments.entry(file.item.id.clone());
            let noted = noted.or_insert_with(|| Noted::new(file));
            // Taken before: it may have moved since, or be deleted.
            let before = |t: &Saved| {
                (t.side, t.line, &t.quoted, &t.text)
                    == (came.side, came.line, &came.quoted, &came.text)
            };
            if noted.taken.iter().any(before) {
                continue;
            }
            // A diff already loaded is not read again, so the line is looked up now.
            let slot = self.diffs.get(&file.item.id);
            let slot = slot.filter(|s| s.updated_ms == Some(file.item.updated_ms));
            if let Some(diff) = slot.and_then(|s| s.diff.as_deref()) {
                follow(&mut one, diff);
            }
            let among = *had
                .entry(file.item.id.clone())
                .or_insert(noted.comments.count());
            for comment in one.take() {
                noted.comments.add(comment, among);
            }
            noted.taken.push(came);
        }
    }

    /// Opens the input of a line of a pending file.
    pub fn start_comment(&mut self, id: &str, side: Side, line: usize, quoted: &str) {
        let Some(file) = self.pending.iter().find(|f| f.item.id == id) else {
            return;
        };
        let noted = Noted::new(file);
        self.save_inputs_but(id);
        let noted = self.comments.entry(id.into()).or_insert(noted);
        noted.comments.start(side, line, quoted);
    }

    /// Opens a saved comment.
    pub fn edit_comment(&mut self, id: &str, index: usize) {
        self.save_inputs_but(id);
        if let Some(noted) = self.comments.get_mut(id) {
            noted.comments.edit(index);
        }
    }

    /// True while a comment input owns the keyboard; feeds it one key.
    pub fn comment_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
    ) -> bool {
        let mut all = self.comments.values_mut();
        all.any(|noted| noted.comments.key(key, key_char, ctrl, alt))
    }

    /// The file whose comment input is open and on screen: a pending file drawn whole.
    pub fn draft_of(&self) -> Option<&str> {
        let mut all = self.comments.iter();
        let (id, _) = all.find(|(_, noted)| noted.comments.draft().is_some())?;
        let drawn = self.tab == Tab::Pending
            && self.compare.is_none()
            && self.is_whole(id)
            && self.shown().contains(id);
        drawn.then_some(id.as_str())
    }

    /// Saves an input that is no longer on screen, so that it takes no keys. Call it before
    /// [`EditReview::comment_key`].
    pub fn close_hidden_input(&mut self) {
        if self.draft_of().is_none() {
            for noted in self.comments.values_mut() {
                noted.comments.save();
            }
        }
    }

    /// The messages decisions and vanished files have left since the last call.
    pub fn take_messages(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.messages)
    }

    /// Only one input is open at a time.
    fn save_inputs_but(&mut self, id: &str) {
        for (other, noted) in &mut self.comments {
            if other != id {
                noted.comments.save();
            }
        }
    }

    /// Takes the comments of a file that was accepted or rejected.
    fn decided(&mut self, id: &str, accepted: bool) {
        let Some(mut noted) = self.comments.remove(id) else {
            return;
        };
        let Some(text) = message(&noted.name, accepted, &noted.comments.take()) else {
            return;
        };
        let to = match noted.wrote {
            Some(wrote) if wrote.ms >= self.started_ms => Ok(wrote.context),
            _ => Err(BEFORE_START),
        };
        self.messages.push(Message {
            name: noted.name,
            text,
            to,
        });
    }

    /// Brings the comments up to the loaded list. Those of a file that is no longer pending
    /// become unsent messages, also when its entry could no longer be read.
    fn check_commented(&mut self) {
        let (pending, messages) = (&self.pending, &mut self.messages);
        self.comments.retain(|id, noted| {
            if let Some(file) = pending.iter().find(|f| f.item.id == *id) {
                noted.name.clone_from(&file.path);
                noted.wrote.clone_from(&file.item.wrote);
                return true;
            }
            // No decision was made here, so the header must not claim one.
            if let Some(text) = message(&noted.name, true, &noted.comments.take()) {
                let text = text.replacen(
                    " was accepted. Comments:",
                    " is no longer under review. Comments:",
                    1,
                );
                messages.push(Message {
                    name: noted.name.clone(),
                    text,
                    to: Err(NOT_PENDING),
                });
            }
            false
        });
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
        self.loaded_diff(id).map(|(_, diff)| &**diff)
    }

    /// The diff with a number that no other loaded diff has or had.
    pub fn loaded_diff(&self, id: &str) -> Option<(u64, &Arc<Diff>)> {
        let slot = self.diffs.get(id)?;
        Some((slot.number, slot.diff.as_ref()?))
    }

    pub fn is_whole(&self, id: &str) -> bool {
        self.whole.contains(id)
    }

    /// The file is on screen as the whole file: selected, whole, and neither review-all nor a
    /// comparison is shown.
    pub fn shows_whole(&self, id: &str) -> bool {
        let selected = self.selected.as_deref() == Some(id);
        selected && self.is_whole(id) && !self.review_all && self.compare.is_none()
    }

    /// True once after `OpenWhole` showed this file whole: scroll to its first change.
    pub fn take_scroll(&mut self, id: &str) -> bool {
        self.scroll.take_if(|asked| asked == id).is_some()
    }

    /// Some entries could not be read, so an empty list does not mean that nothing is left.
    pub fn incomplete(&self) -> bool {
        self.load_error.is_some() || self.skipped > 0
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

    /// Shows a message until the next one or the next action on a file; an empty one clears it.
    pub fn say(&mut self, said: String) {
        self.status = Some(said).filter(|s| !s.is_empty());
    }

    pub fn handle(&mut self, action: Action) -> Vec<Job> {
        match action {
            Action::Reload => vec![self.load()],
            Action::Tab(tab) => {
                self.status = None;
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
                toggle(self.open(id), fold);
                Vec::new()
            }
            Action::ToggleWhole(id) => {
                self.scroll.take_if(|asked| *asked == id);
                toggle(&mut self.whole, id);
                Vec::new()
            }
            Action::OpenWhole(id) => {
                if !self.files().iter().any(|f| f.item.id == id) {
                    return Vec::new();
                }
                let back = self.shows_whole(&id);
                self.compare = None;
                self.review_all = false;
                self.selected = Some(id.clone());
                if back {
                    self.whole.remove(&id);
                    self.scroll = None;
                } else {
                    self.whole.insert(id.clone());
                    self.scroll = Some(id);
                }
                self.load_diffs(false)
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
            Action::Act(act, id) if act.tab() == self.tab => {
                let seen = self.seen(&id);
                self.act(act, id, false, seen)
            }
            Action::Act(..) => Vec::new(),
            Action::Compare => self.start_compare(),
            Action::Confirm => match self.ask.take() {
                Some(Ask::Conflict(c)) => self.act(c.act, c.id, true, None),
                Some(Ask::Clear { pending }) => self.clear(pending > 0),
                Some(Ask::DeleteArchives) => self.delete_archive(None),
                None => self.confirm_compared(),
            },
            Action::Cancel => {
                if self.ask.take().is_none() {
                    self.compare = None;
                }
                Vec::new()
            }
            Action::ClearSession if self.pending.is_empty() => self.clear(false),
            Action::ClearSession => {
                let pending = self.pending.len();
                self.raise(Ask::Clear { pending });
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
                if !self.archives.is_empty() {
                    self.raise(Ask::DeleteArchives);
                }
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
                seen,
                live,
            } => {
                let number = self.next_seq();
                let shown = self.archive.as_ref().map(|a| &a.id) == archive.as_ref();
                let slot = self.diffs.get_mut(&entry.id).filter(|_| shown);
                if let Some(slot) = slot.filter(|s| s.updated_ms == Some(entry.updated_ms)) {
                    // Read again and still the same: what is drawn, coloured and seen stays.
                    if seen.is_none() || slot.seen != seen {
                        let noted = self.comments.get_mut(&entry.id);
                        let noted = noted.filter(|_| archive.is_none());
                        if let Some(noted) = noted {
                            follow(&mut noted.comments, &diff);
                        }
                        slot.diff = Some(Arc::new(diff));
                        slot.number = number;
                        slot.seen = seen;
                    }
                    slot.live |= live;
                }
                Vec::new()
            }
            Done::Acted {
                target,
                result,
                decided,
            } => {
                self.busy.remove(&target.id);
                let (act, name) = (target.act, &target.name);
                match result {
                    Ok(kept) => {
                        let mut said = act.said(name);
                        if let Some(kept) = kept {
                            said += &format!(". The replaced content is at {}", kept.display());
                        }
                        self.status = Some(said);
                        if matches!(act, Act::Accept | Act::Reject) {
                            let noted = self.comments.get_mut(&target.id);
                            if let (Some(noted), Some((wrote, diff))) = (noted, decided) {
                                if let Some(wrote) = wrote {
                                    noted.wrote = wrote;
                                }
                                follow(&mut noted.comments, &diff);
                            }
                            self.decided(&target.id, act == Act::Accept);
                        }
                        self.leave(act.tab(), &target.id);
                    }
                    Err(EditError::Conflict) => {
                        // The load that follows then shows what is on disk.
                        let slot = self.diffs.get_mut(&target.id);
                        if let Some(slot) = slot.filter(|_| act == Act::Accept) {
                            slot.live = true;
                        }
                        self.raise(Ask::Conflict(target));
                    }
                    Err(e) => self.status = Some(format!("{} {name}: {e}", act.label())),
                }
                self.settled()
            }
            Done::Compared {
                seq,
                original,
                diff,
                seen,
            } => {
                let number = self.next_seq();
                if let Some(compare) = self.compare.as_mut().filter(|c| c.seq == seq) {
                    compare.diff = Some(Arc::new(diff));
                    compare.number = number;
                    compare.original = original;
                    compare.seen = seen;
                }
                Vec::new()
            }
            Done::Cleared { archive, result } => {
                self.busy.remove(SESSION);
                match result {
                    Ok(cleared) => self.status = Some(said_cleared(archive, &cleared)),
                    Err(EditError::PendingLeft(pending)) => {
                        self.raise(Ask::Clear { pending });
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

    /// Every question starts here. It closes a comparison, whose button sends the same `Confirm`
    /// and would answer the question instead.
    fn raise(&mut self, ask: Ask) {
        self.compare = None;
        self.ask = Some(ask);
    }

    /// The open folds of an entry's diff, or of the comparison while one is shown.
    fn open(&mut self, id: String) -> &mut HashSet<usize> {
        match &mut self.compare {
            Some(compare) => &mut compare.open,
            None => self.open_folds.entry(id).or_default(),
        }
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
    /// failed or that read the disk.
    fn load_diffs(&mut self, again: bool) -> Vec<Job> {
        let shown = self.shown();
        // A scroll still waiting is dropped once another file is selected.
        let (selected, all) = (&self.selected, self.review_all);
        self.scroll
            .take_if(|asked| all || selected.as_deref() != Some(asked.as_str()));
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
            let unsure = matches!(slot.diff.as_deref(), Some(Err(_)))
                || slot.live
                || !entry.agent_version_known();
            if current && !(again && unsure) {
                continue;
            }
            if !current {
                *slot = Slot {
                    updated_ms: Some(entry.updated_ms),
                    ..Slot::default()
                };
            }
            jobs.push(Job::Diff {
                archive: archive.clone(),
                entry: Box::new(entry),
                live: slot.live,
            });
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
        // In review-all the keys need a file, so a removed one hands over to its neighbour.
        let before = self
            .review_all
            .then(|| (tree_order(&self.pending), self.selected.clone()));
        self.pending = loaded.pending;
        self.accepted = loaded.accepted;
        self.rejected = loaded.rejected;
        self.archives = loaded.archives;
        self.skipped = loaded.skipped;
        self.counts = loaded.counts;
        self.drop_missing();
        self.check_commented();
        self.restore();
        // Only here, as a file that is acted on is on no list until the next load.
        let archived = self.archive.as_ref().and_then(|a| a.files.as_deref());
        let lists = [&self.pending, &self.accepted, &self.rejected];
        let files = lists.into_iter().flatten();
        let files = files.chain(archived.into_iter().flatten());
        let listed: HashSet<&String> = files.map(|f| &f.item.id).collect();
        self.whole.retain(|id| listed.contains(id));
        if let (Some((order, Some(was))), None) = (before, &self.selected) {
            let now = tree_order(&self.pending);
            let mut after = order.iter().skip_while(|id| **id != was);
            let next = after.find(|id| now.contains(id));
            self.selected = next.or(now.last()).cloned();
        }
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

    /// The result of a pending file as its diff shows it while it is on screen, where no diff
    /// yet means not seen. Off screen, as last counted. An open comparison is drawn in place of
    /// the diffs, and may be older than its own file, so neither is seen then.
    fn seen(&self, id: &str) -> Option<Seen> {
        let shown = self.shown().iter().any(|shown| shown == id);
        let compare = self.compare.as_ref();
        if compare.is_some_and(|c| shown || c.target.id == id) {
            return None;
        }
        if shown {
            return self.diffs.get(id)?.seen.clone();
        }
        let file = self.pending.iter().find(|f| f.item.id == id)?;
        let counts = self.counts.get(id)?;
        (counts.updated_ms == file.item.updated_ms).then_some(Seen {
            fingerprint: counts.fingerprint,
            content: None,
        })
    }

    fn act(&mut self, act: Act, id: String, force: bool, seen: Option<Seen>) -> Vec<Job> {
        let file = self.list(act.tab()).iter().find(|f| f.item.id == id);
        let Some((name, path)) = file.map(|f| (f.path.clone(), f.item.path.clone())) else {
            return Vec::new();
        };
        if act == Act::Accept && !force && seen.is_none() {
            self.status = Some(format!("{name} was not accepted: it was not shown yet"));
            self.compare = None;
            self.selected = Some(id);
            return self.load_diffs(true);
        }
        if !self.start(&id) {
            return Vec::new();
        }
        let target = Target {
            act,
            id,
            name,
            seen,
        };
        // Also without a comment yet: the first one can be written while the job runs.
        let commented = matches!(act, Act::Accept | Act::Reject).then_some(path);
        vec![Job::Act {
            target,
            force,
            commented,
        }]
    }

    /// Goes ahead after a comparison, for the disk side it showed and nothing newer.
    fn confirm_compared(&mut self) -> Vec<Job> {
        let Some(compare) = self.compare.take_if(|c| c.seen.is_some()) else {
            if let Some(Compare { target, .. }) = &self.compare {
                let (act, name) = (target.act.label(), &target.name);
                self.status = Some(format!("{act} {name}: the comparison is not shown yet"));
            }
            return Vec::new();
        };
        let force = compare.target.act != Act::Accept;
        self.act(compare.target.act, compare.target.id, force, compare.seen)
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
            number: 0,
            open: HashSet::new(),
            original: false,
            seen: None,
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
            listed: self.pending.iter().map(|f| f.item.id.clone()).collect(),
        }]
    }

    fn delete_archive(&mut self, id: Option<String>) -> Vec<Job> {
        if !self.start(id.as_deref().unwrap_or(SESSION)) {
            return Vec::new();
        }
        vec![Job::DeleteArchive(id)]
    }
}

/// Brings comments up to a diff of their file.
fn follow(comments: &mut LineComments, diff: &Diff) {
    match diff {
        Ok(FileDiff::Text(text)) => comments.follow(text),
        _ => comments.lose_new_lines(),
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
