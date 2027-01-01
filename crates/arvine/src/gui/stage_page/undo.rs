//! Takes back the last commit or discard made on the staging page. The page holds at most one,
//! in memory only, and only for the tab and folder it was made from.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arvine_mux::commit::Committed;
use arvine_mux::discarded::{discard, Discarded, LIMIT};
use arvine_mux::undo_commit::{undo_commit, undoable, Undoable};
use arvine_mux::workspace::WorkspaceId;
use gpui::{div, prelude::*, px, Context, Div, MouseButton};

use super::{cut_middle, run, Act, Hold, Job, Page, StagePage, NAME};
use crate::gui::code_peek_diff::visible;
use crate::gui::edits_rail::pill_look;
use crate::gui::stage_commit::Sent;
use crate::theme::Theme;

/// What the page can take back.
#[derive(Debug, Clone)]
pub enum Offer {
    Commit(Undoable),
    Discard(Arc<Discarded>),
}

/// One undo, with everything it needs as the page was when it was asked for.
#[derive(Debug, Clone)]
pub struct UndoJob {
    number: u64,
    tab: WorkspaceId,
    cwd: PathBuf,
    offer: Offer,
    /// What the commit field's line said then.
    said: Option<Result<String, String>>,
}

/// Said with the question before a discard.
pub fn warning() -> String {
    let limit = LIMIT / (1024 * 1024);
    format!("You can undo this right after, unless the file is larger than {limit} MB.")
}

/// Does what a button asked for and keeps what a discard threw away. Starts git.
pub fn run_keeping(job: &Job) -> Result<Option<Discarded>, String> {
    match job.act {
        Act::Discard => {
            let done = discard(&job.cwd, &job.path, &job.part, job.seen);
            done.map_err(|why| visible(&why))
        }
        _ => run(job).map(|()| None),
    }
}

/// The commit just made, to take back. None if HEAD has moved on. Starts git.
pub fn made_by(cwd: &Path, made: &Committed) -> Option<Undoable> {
    undoable(cwd).filter(|at| at.commit.starts_with(&made.id))
}

/// Takes it back; a commit gives its message. Starts git.
pub fn run_undo(job: &UndoJob) -> Result<Option<String>, String> {
    let done = match &job.offer {
        Offer::Commit(made) => undo_commit(&job.cwd, made).map(Some),
        Offer::Discard(discarded) => discarded.undo().map(|()| None),
    };
    done.map_err(|why| visible(&why))
}

impl Page {
    /// "acted" for an action that may have kept what it threw away.
    pub fn acted_keeping(&mut self, number: u64, done: Result<Option<Discarded>, String>) -> bool {
        let (done, kept) = match done {
            Ok(kept) => (Ok(()), kept),
            Err(why) => (Err(why), None),
        };
        let current = self.acted(number, done);
        if current {
            self.undo = kept.map(|kept| Offer::Discard(Arc::new(kept)));
        }
        current
    }

    /// Offers to take back a commit that succeeded, on the page it was made from.
    pub fn offer_commit(&mut self, sent: &Sent, made: Option<Undoable>) {
        let place = self.place.as_ref();
        if place.is_some_and(|(tab, cwd)| *tab == sent.tab && *cwd == sent.cwd) {
            self.undo = made.map(Offer::Commit);
        }
    }

    /// The words of the button. None: it is not drawn.
    pub fn undo_label(&self) -> Option<String> {
        if self.hold == Hold::Acting || self.committing() {
            return None;
        }
        Some(match self.undo.as_ref()? {
            Offer::Commit(_) => "Undo commit".into(),
            Offer::Discard(discarded) => {
                let name = cut_middle(&visible(discarded.path()), NAME);
                format!("Undo discard of {name}")
            }
        })
    }

    /// The undo the button asks for. None: the button is inert now.
    pub fn press_undo(&mut self) -> Option<UndoJob> {
        if self.hold != Hold::Free || self.committing() {
            return None;
        }
        let offer = self.undo.clone()?;
        let (tab, cwd) = self.place.clone()?;
        let said = self.messages.outcome(tab).cloned();
        self.drop_answers();
        self.hold = Hold::Acting;
        self.note = None;
        Some(UndoJob {
            number: self.request,
            tab,
            cwd,
            offer,
            said,
        })
    }

    /// False: the page shows something else by now. A commit's message returns all the same.
    pub fn undone(&mut self, job: &UndoJob, done: Result<Option<String>, String>) -> bool {
        if let Ok(Some(message)) = &done {
            self.messages.take_back(job.tab, &job.said, message);
        }
        if !self.current(job.number) {
            return false;
        }
        match done {
            Ok(_) => self.undo = None,
            // The offer stays, to try again.
            Err(why) => self.note = Some(why),
        }
        self.hold = Hold::Rereading;
        self.last = None;
        true
    }
}

impl StagePage {
    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.page.press_undo() else {
            return;
        };
        cx.notify();
        cx.spawn(async move |view, cx| {
            let asked = job.clone();
            let done = cx
                .background_executor()
                .spawn(async move { run_undo(&asked) })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.page.undone(&job, done);
                cx.notify();
            });
        })
        .detach();
    }

    /// The line with the undo button.
    pub(super) fn undo_line(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let label = self.page.undo_label()?;
        let button = pill_look(t, "stage-undo", label, false)
            .py(px(0.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.undo(cx)),
            );
        Some(div().flex_shrink_0().flex().child(button))
    }
}
