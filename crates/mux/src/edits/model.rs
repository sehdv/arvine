//! Types of the edit store.

use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::path::PathBuf;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use super::Content;
use crate::workspace::{PaneId, WorkspaceId};

pub type Result<T> = std::result::Result<T, EditError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    NotFound,
    /// The entry is not in the state the call needs.
    WrongState(EditState),
    /// Disk differs from what the entry last recorded or the caller saw, or that is unknown.
    /// Nothing changed.
    Conflict,
    /// The file has a newer change waiting for review.
    AlreadyPending(String),
    /// Content over the size limit was not stored, so it cannot be restored or saved.
    TooLarge,
    ReadOnly(PathBuf),
    /// The path is not one the store may touch.
    Refused(String),
    /// This many changes still wait for review.
    PendingLeft(usize),
    LockTimeout,
    Io(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(f, "no such entry"),
            Self::WrongState(state) => write!(f, "the change is {state:?}"),
            Self::Conflict => write!(f, "the file changed since it was recorded"),
            Self::AlreadyPending(_) => write!(f, "the file has a newer change to review"),
            Self::TooLarge => write!(f, "the file is too large to restore"),
            Self::ReadOnly(path) => write!(f, "{} is read-only", path.display()),
            Self::Refused(why) => write!(f, "refused {why}"),
            Self::PendingLeft(count) => write!(f, "{count} changes still wait for review"),
            Self::LockTimeout => write!(f, "the review store is busy"),
            Self::Io(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for EditError {}

impl From<std::io::Error> for EditError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditState {
    Pending,
    Accepted,
    Rejected,
}

/// Stands in for a [`Content`], to tell later whether it is still the same one. Keyed with a
/// random key of this process, so it is never stored or passed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint([u64; 2]);

impl Content {
    /// Equal for equal contents; 128 bits, so different ones do not collide in practice.
    pub fn fingerprint(&self) -> Fingerprint {
        static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
        Fingerprint([0u8, 1].map(|half| KEY.hash_one((half, self))))
    }
}

/// Who makes the edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditContext {
    pub agent: String,
    pub workspace: WorkspaceId,
    pub pane: PaneId,
}

/// The last edit that changed the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wrote {
    pub context: EditContext,
    pub ms: u64,
}

/// Recorded content; `File` names a content file in the entry's folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Stored {
    Absent,
    File(String),
    TooLarge { len: u64, modified_ns: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditEntry {
    pub id: String,
    /// Real path, links resolved (on Windows with the `\\?` prefix).
    pub path: PathBuf,
    pub root: PathBuf,
    pub context: EditContext,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub state: EditState,
    /// Absent in entries saved before it was recorded.
    #[serde(default)]
    pub wrote: Option<Wrote>,
    pub(super) baseline: Stored,
    /// Pending: the agent version, None while unknown. Accepted: the accepted content.
    /// Rejected: the proposal.
    pub(super) latest: Option<Stored>,
    /// Content files kept because a forced call replaced them on disk.
    pub(super) saved: Vec<String>,
    /// Last rejection; kept after a re-apply so an older rejection does not resurface.
    pub(super) rejected_ms: Option<u64>,
    /// Who began an edit that has not finished.
    pub(super) editing: Vec<EditContext>,
    /// Holds content not known to be an agent's, from between edits or a forced call; rejecting
    /// would undo that too.
    pub(super) outside: bool,
    /// Unix permissions of the file when last seen, for restoring it after a deletion.
    pub(super) mode: Option<u32>,
}

impl EditEntry {
    /// Such an entry can be accepted, never rejected.
    pub fn too_large(&self) -> bool {
        [Some(&self.baseline), self.latest.as_ref()]
            .into_iter()
            .flatten()
            .any(|c| matches!(c, Stored::TooLarge { .. }))
    }

    /// shortcut: two edits of one file at the same moment inside one pane count as one, until
    /// the hook input tells them apart.
    pub(super) fn end_edit(&mut self, by: &EditContext) {
        self.editing
            .retain(|e| (e.workspace, e.pane) != (by.workspace, by.pane));
    }

    /// False until an edit's result was recorded.
    pub fn agent_version_known(&self) -> bool {
        self.latest.is_some()
    }

    /// A reject would also undo content that is not known to be the agent's.
    pub fn outside(&self) -> bool {
        self.outside
    }
}

/// Entries by state, newest first, and the folders that could not be read.
#[derive(Debug, Default)]
pub struct EditList {
    pub pending: Vec<EditEntry>,
    pub accepted: Vec<EditEntry>,
    pub rejected: Vec<EditEntry>,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditContents {
    pub baseline: Content,
    /// None while the agent version is unknown.
    pub proposed: Option<Content>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cleared {
    /// The new archive, if anything was archived.
    pub archive: Option<String>,
    /// Entries left in place because an edit of the file is under way.
    pub in_flight: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    pub id: String,
    pub cleared_ms: u64,
    pub entries: usize,
}
