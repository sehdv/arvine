//! Connects the edit review state to Code Peek: which view shows, when the list loads, background
//! jobs and keys.

pub(super) mod menu;

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arvine_mux::edits::EditStore;
use arvine_mux::review::PendingReview;
use gpui::{prelude::*, Context, ElementId, KeyDownEvent, Modifiers};

use super::code_peek_view::button;
use super::comment_messages::Messages;
use super::edits_diff::{Colours, DiffView, Plain};
use super::edits_rail::Scroll;
use super::pane_io::GuiPaneIo;
use super::settings_overlay::pending_files;
use super::ArvineView;
use crate::edit_review::{run, Act, Action, EditReview, Job, Tab};
use crate::line_comments::{Comment, Side};
use crate::shortcuts::leader_live;
use crate::theme::{save_ui_prefs, Theme, UiPrefs};

const LOAD_GAP: Duration = Duration::from_secs(1);
/// Longer than a hook holds the store.
const LOCK_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum PeekView {
    #[default]
    Edits,
    Pr,
}

/// What brought Code Peek, or one of its views, up.
#[derive(Debug, Clone, Copy)]
pub(super) enum Opened {
    Button,
    /// A held review was picked.
    Review,
    /// An agent's command was just held.
    NewReview,
}

pub(super) struct Edits {
    pub view: PeekView,
    pub review: EditReview,
    /// What is on screen of `review`; synced in `edits_changed`.
    pub diff: DiffView,
    pub scroll: Scroll,
    /// Comment messages on their way to panes, and those that did not arrive.
    pub messages: Messages,
    /// The key that closed the comment input, until another is pressed.
    pub(super) closer: Option<String>,
    /// Open right-click menu of a file row.
    menu: Option<menu::FileMenu>,
    store: Arc<EditStore>,
    loads: Loads,
    queue: Queue,
    /// Manager revision the list was last loaded for.
    revision: Option<u64>,
}

impl Edits {
    pub fn new(home: &Path, prefs: UiPrefs) -> Self {
        Self {
            view: PeekView::default(),
            review: EditReview::new(prefs.auto_advance, prefs.keep_history),
            diff: DiffView::default(),
            scroll: Scroll::default(),
            messages: Messages::default(),
            closer: None,
            menu: None,
            store: Arc::new(EditStore::new(home, LOCK_WAIT)),
            loads: Loads::default(),
            queue: Queue::default(),
            revision: None,
        }
    }

    pub fn opened(&mut self, how: Opened) {
        self.menu = None;
        self.view = match how {
            Opened::Button => PeekView::Edits,
            Opened::Review | Opened::NewReview => PeekView::Pr,
        };
    }
}

/// Lets one load run at a time, their starts at least [`LOAD_GAP`] apart.
#[derive(Debug, Default)]
struct Loads {
    /// One waits for its start or runs.
    busy: bool,
    again: bool,
    /// When the last one starts or started.
    start: Option<Instant>,
}

impl Loads {
    /// How long to wait before starting a load; None if one that is already on its way will do.
    fn ask(&mut self, now: Instant) -> Option<Duration> {
        if self.busy {
            // One that has not started yet will see the change.
            self.again |= self.start.is_some_and(|start| now >= start);
            return None;
        }
        let next = self.start.map_or(now, |start| start + LOAD_GAP);
        let wait = next.saturating_duration_since(now);
        self.busy = true;
        self.start = Some(now + wait);
        Some(wait)
    }

    fn done(&mut self, now: Instant) -> Option<Duration> {
        self.busy = false;
        let again = std::mem::take(&mut self.again);
        again.then(|| self.ask(now)).flatten()
    }
}

/// Jobs waiting for an earlier one on the same entry; an entry is a key while one of its jobs runs.
#[derive(Debug, Default)]
struct Queue(HashMap<String, VecDeque<Job>>);

impl Queue {
    /// The job if it can run now, else it waits its turn.
    fn start(&mut self, job: Job) -> Option<Job> {
        let Some(id) = entry_id(&job) else {
            return Some(job);
        };
        let Some(waiting) = self.0.get_mut(id) else {
            self.0.insert(id.into(), VecDeque::new());
            return Some(job);
        };
        if matches!(job, Job::Diff { .. }) {
            // Only the newest is shown, so slow ones must not pile up.
            waiting.retain(|other| !matches!(other, Job::Diff { .. }));
        }
        waiting.push_back(job);
        None
    }

    /// Call when a job on the entry ended; returns the one to run now.
    fn next(&mut self, id: &str) -> Option<Job> {
        let job = self.0.get_mut(id)?.pop_front();
        if job.is_none() {
            self.0.remove(id);
        }
        job
    }
}

fn entry_id(job: &Job) -> Option<&str> {
    match job {
        Job::Diff { entry, .. } => Some(&entry.id),
        Job::Act { target, .. } | Job::Compare { target, .. } => Some(&target.id),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum EditKey {
    /// Not for this view.
    Pass,
    Swallow,
    Do(Action),
}

/// The open app menu takes Escape and nothing else. A repeat of the key that closed it, or an
/// input, is no new key for the input left open.
fn menu_takes(show_menu: bool, closer: Option<&str>, event: &KeyDownEvent) -> bool {
    let key = &event.keystroke.key;
    show_menu && key.eq_ignore_ascii_case("escape") || event.is_held && closer == Some(key.as_str())
}

/// `view` is None while Code Peek is hidden; `typing`: an input or overlay has the keyboard.
fn edit_key(
    view: Option<PeekView>,
    typing: bool,
    review: &EditReview,
    event: &KeyDownEvent,
) -> EditKey {
    if view != Some(PeekView::Edits) || typing {
        return EditKey::Pass;
    }
    let asking = review.ask.is_some() || review.compare.is_some();
    let ctrl = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    let act = match event.keystroke.key.as_str() {
        "escape" if asking && !event.is_held => return EditKey::Do(Action::Cancel),
        "escape" if asking => return EditKey::Swallow,
        "enter" => Act::Accept,
        "backspace" => Act::Reject,
        _ => return EditKey::Pass,
    };
    if event.keystroke.modifiers != ctrl {
        return EditKey::Pass;
    }
    let blocked = asking || event.is_held || review.tab != Tab::Pending;
    match &review.selected {
        Some(id) if !blocked => EditKey::Do(Action::Act(act, id.clone())),
        _ => EditKey::Swallow,
    }
}

/// True for a repeat of the key that closed the comment input: held, Enter would reach the pane
/// behind and could approve something there. Any fresh press forgets the key.
fn repeats_closer(closer: &mut Option<String>, event: &KeyDownEvent) -> bool {
    if !event.is_held {
        *closer = None;
    }
    closer.as_ref() == Some(&event.keystroke.key)
}

/// Gives the key to the open comment input while the Edits view has the keyboard. None: no input
/// was open, or a question is. Some(false): one was, but its file had left the screen, so it closed
/// without the key.
/// Cmd counts as Ctrl, so a macOS shortcut types nothing.
fn comment_input(
    view: Option<PeekView>,
    typing: bool,
    review: &mut EditReview,
    closer: &mut Option<String>,
    event: &KeyDownEvent,
) -> Option<bool> {
    let open = review.pending.iter().any(|file| {
        let comments = review.comments(&file.item.id);
        comments.is_some_and(|comments| comments.draft().is_some())
    });
    if view != Some(PeekView::Edits) || typing || !open {
        return None;
    }
    review.close_hidden_input();
    // A question comes first: Escape cancels it and the typed text stays.
    if review.ask.is_some() && review.draft_of().is_some() {
        return None;
    }
    let ks = &event.keystroke;
    let ctrl = ks.modifiers.control || ks.modifiers.platform;
    let taken = review.comment_key(&ks.key, ks.key_char.as_deref(), ctrl, ks.modifiers.alt);
    if taken && review.draft_of().is_none() {
        *closer = Some(ks.key.clone());
    }
    Some(taken)
}

/// Files that wait for a decision: agent edits, and files of held commits and merges.
fn pending_number<'a>(review: &EditReview, held: impl Iterator<Item = &'a PendingReview>) -> usize {
    review.pending.len() + pending_files(held)
}

/// The place in the list of the comment of the lowest line, the old side first on one line.
fn first_comment(comments: &[Comment]) -> Option<usize> {
    let listed = comments.iter().enumerate();
    let first = listed.min_by_key(|(_, c)| (c.line, c.side == Side::New));
    first.map(|(index, _)| index)
}

pub(super) fn action_button(
    t: Theme,
    id: impl Into<ElementId>,
    label: impl IntoElement,
    action: Action,
    cx: &mut Context<ArvineView>,
) -> gpui::Stateful<gpui::Div> {
    let run = move |view: &mut ArvineView, cx: &mut Context<ArvineView>| {
        view.on_edit_action(action.clone(), cx);
    };
    button(t, id, label, move |view, _, cx| run(view, cx), cx)
}

/// What an entry of a tab offers.
pub(super) fn acts(tab: Tab) -> impl Iterator<Item = Act> {
    [Act::Reject, Act::Accept, Act::Reapply, Act::Revert]
        .into_iter()
        .filter(move |act| act.tab() == tab)
}

impl ArvineView {
    pub(super) fn pending_number(&self) -> usize {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        pending_number(&self.wiring.edits.review, mgr.reviews())
    }

    pub(super) fn open_edits(&mut self, cx: &mut Context<Self>) {
        self.wiring.edits.opened(Opened::Button);
        self.load_edits(cx);
        let review = &self.wiring.edits.review;
        let idle = review.selected.is_none() && review.compare.is_none() && !review.review_all;
        if idle && review.tab == Tab::Pending {
            self.on_edit_action(Action::Tab(Tab::Pending), cx); // selects the first file
        }
        cx.notify();
    }

    /// Loads the list again when anything in the manager changed, such as a new feed entry.
    pub(super) fn poll_edits(&mut self, cx: &mut Context<Self>) {
        let revision = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            Some(mgr.revision())
        };
        if self.wiring.edits.revision != revision {
            self.wiring.edits.revision = revision;
            self.load_edits(cx);
        }
    }

    /// For clicks and keys.
    pub(super) fn on_edit_action(&mut self, action: Action, cx: &mut Context<Self>) {
        self.wiring.edits.diff.before(&action);
        self.do_edit_action(action, cx);
    }

    pub(super) fn do_edit_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let jobs = self.wiring.edits.review.handle(action);
        self.wiring.edits.review.close_hidden_input();
        self.wiring.edits.drop_gone_menu();
        self.run_edit_jobs(jobs, cx);
        self.edits_changed(cx);
    }

    /// Opens the comment input of a line.
    pub(super) fn start_comment(
        &mut self,
        id: &str,
        side: Side,
        line: usize,
        quoted: &str,
        cx: &mut Context<Self>,
    ) {
        let edits = &mut self.wiring.edits;
        // Only notes the place, so that the rows do not jump.
        edits.diff.before(&Action::ToggleFold(id.into(), 0));
        edits.review.start_comment(id, side, line, quoted);
        self.edits_changed(cx);
    }

    /// Opens a saved comment.
    pub(super) fn edit_comment(&mut self, id: &str, index: usize, cx: &mut Context<Self>) {
        let edits = &mut self.wiring.edits;
        edits.diff.before(&Action::ToggleFold(id.into(), 0));
        edits.review.edit_comment(id, index);
        self.edits_changed(cx);
    }

    /// Shows the file whole and opens its comment of the lowest line.
    pub(super) fn show_comments(&mut self, id: &str, cx: &mut Context<Self>) {
        // `OpenWhole` on a file already shown whole would go back to the changes.
        if !self.wiring.edits.review.shows_whole(id) {
            self.on_edit_action(Action::OpenWhole(id.into()), cx);
        }
        let comments = self.wiring.edits.review.comments(id);
        if let Some(index) = comments.and_then(|c| first_comment(c.list())) {
            self.edit_comment(id, index, cx);
        }
    }

    /// Call after every change of the review state, so the rows on screen are never of a diff
    /// other than the one an accept takes.
    fn edits_changed(&mut self, cx: &mut Context<Self>) {
        let edits = &mut self.wiring.edits;
        let plain = edits.diff.sync(&mut edits.review);
        self.colour(PeekView::Edits, plain, cx);
        cx.notify();
    }

    /// Colours new texts of a view in the background.
    pub(super) fn colour(&mut self, view: PeekView, texts: Vec<Plain>, cx: &mut Context<Self>) {
        for plain in texts {
            let (id, number) = (plain.id, plain.number);
            let task = cx
                .background_executor()
                .spawn(async move { Colours::of(&plain.path, &plain.diff) });
            cx.spawn(async move |this, cx| {
                let colours = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.wiring.diff_of(view).coloured(&id, number, colours);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// True if a comment input must not get this key: an input or overlay outside Code Peek has
    /// the keyboard, or the key is the app menu's.
    pub(super) fn typing_elsewhere(&self, event: &KeyDownEvent) -> bool {
        self.show_palette
            || self.rename_edit.is_some()
            || self.worktree_input.is_some()
            || menu_takes(self.show_menu, self.wiring.edits.closer.as_deref(), event)
            || self.show_view_settings
            || leader_live(self.leader_armed, Instant::now())
    }

    /// True if the key was for the Edits view.
    pub(super) fn edits_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        // First, whatever is on screen by now.
        if repeats_closer(&mut self.wiring.edits.closer, event) {
            return true;
        }
        if self.key_closes_file_menu(event, cx) {
            return true;
        }
        // This Escape closes the app menu; its repeats must not cancel the input behind.
        if menu_takes(self.show_menu, None, event) {
            self.wiring.edits.closer = Some(event.keystroke.key.clone());
        }
        let view = self.wiring.tab.shown().then_some(self.wiring.edits.view);
        let typing = self.wiring.code_peek.reason.is_some() || self.typing_elsewhere(event);
        // Accept and reject wait while the app menu is open, whatever the key.
        let waiting = typing || self.show_menu;
        let edits = &mut self.wiring.edits;
        let commented = comment_input(view, typing, &mut edits.review, &mut edits.closer, event);
        if commented.is_some() {
            self.edits_changed(cx);
        }
        if commented == Some(true) {
            return true;
        }
        match edit_key(view, waiting, &self.wiring.edits.review, event) {
            EditKey::Pass => return false,
            EditKey::Swallow => {}
            EditKey::Do(action) => self.on_edit_action(action, cx),
        }
        true
    }

    pub(super) fn set_edit_prefs(
        &mut self,
        auto_advance: bool,
        keep_history: bool,
        cx: &mut Context<Self>,
    ) {
        self.theme.auto_advance = auto_advance;
        self.theme.keep_history = keep_history;
        self.wiring.edits.review.auto_advance = auto_advance;
        self.wiring.edits.review.keep_history = keep_history;
        let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
        cx.notify();
    }

    fn load_edits(&mut self, cx: &mut Context<Self>) {
        let wait = self.wiring.edits.loads.ask(Instant::now());
        self.load_edits_after(wait, cx);
    }

    fn load_edits_after(&mut self, wait: Option<Duration>, cx: &mut Context<Self>) {
        let Some(wait) = wait else { return };
        cx.spawn(async move |view, cx| {
            cx.background_executor().timer(wait).await;
            let _ = view.update(cx, |this, cx| {
                for job in this.wiring.edits.review.handle(Action::Reload) {
                    this.spawn_edit_job(job, cx);
                }
            });
        })
        .detach();
    }

    fn run_edit_jobs(&mut self, jobs: Vec<Job>, cx: &mut Context<Self>) {
        for job in jobs {
            if matches!(job, Job::Load { .. }) {
                self.load_edits(cx); // takes its turn; a new job is made when it starts
            } else if let Some(job) = self.wiring.edits.queue.start(job) {
                self.spawn_edit_job(job, cx);
            }
        }
    }

    fn spawn_edit_job(&mut self, job: Job, cx: &mut Context<Self>) {
        let store = Arc::clone(&self.wiring.edits.store);
        let entry = entry_id(&job).map(String::from);
        let load = matches!(job, Job::Load { .. });
        let task = cx
            .background_executor()
            .spawn(async move { run(job, &store) });
        cx.spawn(async move |view, cx| {
            let done = task.await;
            let _ = view.update(cx, |this, cx| {
                let edits = &mut this.wiring.edits;
                let jobs = edits.review.finish(done);
                edits.review.close_hidden_input();
                edits.drop_gone_menu();
                // Decisions and reloads, the only sources of messages, both end up here.
                let new = edits.review.take_messages();
                if !new.is_empty() {
                    let io = GuiPaneIo {
                        ptys: Arc::clone(&this.ptys),
                        failures: Arc::clone(&this.spawn_failures),
                    };
                    edits
                        .messages
                        .deliver(new, |pane, text| io.paste(pane, text));
                }
                if let Some(next) = entry.and_then(|id| edits.queue.next(&id)) {
                    this.spawn_edit_job(next, cx);
                }
                if load {
                    let wait = this.wiring.edits.loads.done(Instant::now());
                    this.load_edits_after(wait, cx);
                }
                this.run_edit_jobs(jobs, cx);
                this.edits_changed(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use arvine_mux::edits::{EditContext, EditEntry};
    use arvine_mux::review::{ReviewFile, ReviewKind};
    use gpui::Keystroke;
    use tempfile::TempDir;

    use super::*;
    use crate::edit_review::Ask;

    fn drive(edits: &mut Edits, action: Action) {
        let mut jobs = VecDeque::from(edits.review.handle(action));
        while let Some(job) = jobs.pop_front() {
            let done = run(job, &edits.store);
            jobs.extend(edits.review.finish(done));
        }
    }

    /// Two files an agent changed, the first one selected.
    fn two_pending() -> (TempDir, Edits) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
        let mut edits = Edits::new(&dir.path().join("home"), UiPrefs::default());
        let context = EditContext {
            agent: "agent".into(),
            workspace: 1,
            pane: 2,
        };
        for name in ["a", "b"] {
            let path = dir.path().join("repo").join(name);
            edits.store.begin_edit(&context, &path).unwrap();
            fs::write(&path, "new\n").unwrap();
            edits.store.finish_edit(&context, &path).unwrap();
        }
        drive(&mut edits, Action::Reload);
        drive(&mut edits, Action::Tab(Tab::Pending));
        (dir, edits)
    }

    fn press(keys: &'static str) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke::parse(keys).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }
    }

    /// A key press that also types `typed`.
    fn typing_press(keys: &'static str, typed: &str) -> KeyDownEvent {
        let mut event = press(keys);
        event.keystroke.key_char = Some(typed.into());
        event
    }

    fn feed(edits: &mut Edits, event: &KeyDownEvent) -> Option<bool> {
        let view = Some(PeekView::Edits);
        comment_input(view, false, &mut edits.review, &mut edits.closer, event)
    }

    /// The open input's text and the number of saved comments of a file.
    fn noted(edits: &Edits, id: &str) -> (Option<String>, usize) {
        let comments = edits.review.comments(id);
        let draft = comments.and_then(|c| c.draft().map(|(_, c)| c.text.clone()));
        (draft, edits.review.comment_count(id))
    }

    /// `two_pending` with an input open on the selected file.
    fn commenting() -> (TempDir, Edits, String) {
        let (dir, mut edits) = two_pending();
        let id = edits.review.selected.clone().unwrap();
        // An input only stays open on a file shown whole.
        drive(&mut edits, Action::OpenWhole(id.clone()));
        edits.review.start_comment(&id, Side::New, 1, "line");
        (dir, edits, id)
    }

    #[test]
    fn an_open_input_takes_every_key_and_nothing_is_decided() {
        let (_dir, mut edits, id) = commenting();
        for event in [
            typing_press("a", "a"),
            typing_press("space", " "),
            typing_press("b", "b"),
            press("ctrl-backspace"),
            typing_press("c", "c"),
            typing_press("cmd-v", "v"),
            typing_press("ctrl-x", "x"),
            typing_press("alt-y", "y"),
            press("tab"),
        ] {
            assert_eq!(
                feed(&mut edits, &event),
                Some(true),
                "{:?}",
                event.keystroke
            );
        }
        // Backspace took the "b" and "c" was typed; shortcuts typed nothing.
        assert_eq!(noted(&edits, &id), (Some("a c".into()), 0));
        assert_eq!(feed(&mut edits, &press("ctrl-enter")), Some(true));
        assert_eq!(noted(&edits, &id), (None, 1));
        assert_eq!(edits.review.pending.len(), 2);
        // With the input closed the same key accepts again.
        assert_eq!(feed(&mut edits, &press("ctrl-enter")), None);
        let key = edit_key(
            Some(PeekView::Edits),
            false,
            &edits.review,
            &press("ctrl-enter"),
        );
        assert_eq!(key, EditKey::Do(Action::Act(Act::Accept, id)));
    }

    #[test]
    fn the_app_menu_takes_only_escape_from_an_open_input() {
        // What `typing_elsewhere` gets from the menu decides for both inputs: the edits one here,
        // the held one through `peek_takes`.
        for menu in [false, true] {
            for (keys, typed) in [
                ("escape", None),
                ("a", Some("a")),
                ("enter", None),
                ("ctrl-enter", None),
            ] {
                let mut event = press(keys);
                event.keystroke.key_char = typed.map(String::from);
                let kept = menu && keys == "escape";
                assert_eq!(menu_takes(menu, None, &event), kept, "{menu} {keys}");

                let (_dir, mut edits, id) = commenting();
                assert_eq!(feed(&mut edits, &typing_press("x", "x")), Some(true));
                let typing = menu_takes(menu, edits.closer.as_deref(), &event);
                let view = Some(PeekView::Edits);
                let got = comment_input(view, typing, &mut edits.review, &mut edits.closer, &event);
                assert_eq!(got, (!kept).then_some(true), "{menu} {keys}");
                let want = match keys {
                    _ if kept => (Some("x".into()), 0),
                    "escape" => (None, 0),
                    "a" => (Some("xa".into()), 0),
                    _ => (None, 1),
                };
                assert_eq!(noted(&edits, &id), want, "{menu} {keys}");
            }
        }
    }

    #[test]
    fn repeats_of_the_escape_that_closed_the_menu_reach_no_input() {
        let held = |keys| KeyDownEvent {
            is_held: true,
            ..press(keys)
        };
        for menu in [false, true] {
            assert!(menu_takes(menu, Some("escape"), &held("escape")));
            assert!(!menu_takes(menu, Some("escape"), &held("a")));
            assert!(!menu_takes(menu, None, &held("a")));
        }
        // A fresh press is a new key.
        assert!(!menu_takes(false, Some("escape"), &press("escape")));
        assert!(!menu_takes(false, None, &held("escape")));
    }

    #[test]
    fn a_question_gets_the_keys_and_the_typed_text_stays() {
        let (_dir, mut edits, id) = commenting();
        assert_eq!(feed(&mut edits, &typing_press("a", "a")), Some(true));
        edits.review.ask = Some(Ask::DeleteArchives);
        for (keys, want) in [
            ("escape", EditKey::Do(Action::Cancel)),
            ("ctrl-enter", EditKey::Swallow),
            ("ctrl-backspace", EditKey::Swallow),
        ] {
            assert_eq!(feed(&mut edits, &press(keys)), None, "{keys}");
            let key = edit_key(Some(PeekView::Edits), false, &edits.review, &press(keys));
            assert_eq!(key, want, "{keys}");
            assert_eq!(noted(&edits, &id), (Some("a".into()), 0), "{keys}");
        }
    }

    #[test]
    fn a_held_closing_key_is_swallowed_until_a_fresh_press() {
        let held = |keys| KeyDownEvent {
            is_held: true,
            ..press(keys)
        };
        for (closing, other) in [
            ("enter", "escape"),
            ("escape", "enter"),
            ("ctrl-enter", "backspace"),
        ] {
            let (_dir, mut edits, _id) = commenting();
            assert_eq!(feed(&mut edits, &press(closing)), Some(true), "{closing}");
            let mut repeat = held(closing);
            // Ctrl may be let go before the key.
            repeat.keystroke.modifiers = Modifiers::default();
            for _ in 0..2 {
                assert!(repeats_closer(&mut edits.closer, &repeat), "{closing}");
            }
            assert!(!repeats_closer(&mut edits.closer, &held(other)), "{other}");
            assert!(!repeats_closer(&mut edits.closer, &press(closing)));
            assert!(!repeats_closer(&mut edits.closer, &held(closing)));
        }
        // Saved without a key, as by a click elsewhere: nothing is swallowed.
        let (_dir, mut edits, id) = commenting();
        assert_eq!(feed(&mut edits, &typing_press("a", "a")), Some(true));
        edits.review.start_comment(&id, Side::New, 2, "other");
        for keys in ["enter", "escape", "a"] {
            assert!(!repeats_closer(&mut edits.closer, &held(keys)), "{keys}");
        }
    }

    #[test]
    fn enter_cmd_enter_and_escape_close_the_input() {
        for (keys, saved) in [("enter", 1), ("cmd-enter", 1), ("escape", 0)] {
            let (_dir, mut edits, id) = commenting();
            assert_eq!(feed(&mut edits, &typing_press("a", "a")), Some(true));
            assert_eq!(feed(&mut edits, &press(keys)), Some(true), "{keys}");
            assert_eq!(noted(&edits, &id), (None, saved), "{keys}");
        }
    }

    #[test]
    fn without_an_input_or_the_keyboard_no_key_is_taken() {
        let (_dir, mut edits) = two_pending();
        for keys in ["ctrl-enter", "ctrl-backspace", "escape", "a"] {
            assert_eq!(feed(&mut edits, &press(keys)), None, "{keys}");
        }
        let (_dir, mut edits, id) = commenting();
        for (view, typing) in [
            (None, false),
            (Some(PeekView::Pr), false),
            (Some(PeekView::Edits), true),
        ] {
            let event = typing_press("a", "a");
            let taken = comment_input(view, typing, &mut edits.review, &mut edits.closer, &event);
            assert_eq!(taken, None, "{view:?} {typing}");
            assert_eq!(noted(&edits, &id), (Some(String::new()), 0));
        }
    }

    #[test]
    fn an_input_whose_file_left_the_screen_closes_and_lets_the_key_through() {
        let (_dir, mut edits, id) = commenting();
        assert_eq!(feed(&mut edits, &typing_press("a", "a")), Some(true));
        let other = edits.review.pending.iter().find(|f| f.item.id != id);
        let other = other.unwrap().item.id.clone();
        drive(&mut edits, Action::Select(other));
        assert_eq!(feed(&mut edits, &typing_press("b", "b")), Some(false));
        assert_eq!(noted(&edits, &id), (None, 1));
    }

    #[test]
    fn loads_run_one_at_a_time_and_a_second_apart() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut loads = Loads::default();
        assert_eq!(loads.ask(t0), Some(ms(0)));
        // Any number of changes during a load cause one more.
        assert_eq!(loads.ask(t0 + ms(10)), None);
        assert_eq!(loads.ask(t0 + ms(20)), None);
        assert_eq!(loads.done(t0 + ms(300)), Some(ms(700)));
        // One before that load starts is covered by it.
        assert_eq!(loads.ask(t0 + ms(400)), None);
        assert_eq!(loads.done(t0 + ms(1100)), None);
        assert_eq!(loads.ask(t0 + ms(1500)), Some(ms(500)));
        assert_eq!(loads.done(t0 + ms(2100)), None);
        assert_eq!(loads.ask(t0 + ms(9000)), Some(ms(0)));
    }

    #[test]
    fn jobs_on_one_entry_wait_for_each_other() {
        let (_dir, mut edits) = two_pending();
        let id = edits.review.selected.clone().unwrap();
        let entries: Vec<_> = edits
            .review
            .pending
            .iter()
            .map(|f| f.item.clone())
            .collect();
        let mine = entries.iter().find(|e| e.id == id).unwrap();
        let other = entries.iter().find(|e| e.id != id).unwrap();
        let accept = Action::Act(Act::Accept, id.clone());
        let accept = edits.review.handle(accept).remove(0);
        let diff = |entry: &EditEntry| Job::Diff {
            archive: None,
            entry: Box::new(entry.clone()),
            live: false,
        };
        let mut queue = Queue::default();
        assert!(queue.start(diff(mine)).is_some());
        assert!(queue.start(diff(other)).is_some());
        assert!(queue.start(diff(mine)).is_none());
        assert!(queue.start(accept).is_none());
        assert!(queue.start(diff(mine)).is_none());
        assert!(queue.start(Job::DeleteArchive(None)).is_some());
        // The older waiting diff gave way to the newer one.
        assert!(matches!(queue.next(&id), Some(Job::Act { .. })));
        assert!(matches!(queue.next(&id), Some(Job::Diff { .. })));
        assert!(queue.next(&id).is_none());
        assert!(queue.start(diff(mine)).is_some());
    }

    /// Syncs and says how many texts need colours.
    fn sync(edits: &mut Edits) -> usize {
        edits.diff.sync(&mut edits.review).len()
    }

    #[test]
    fn a_reload_of_the_same_content_keeps_the_rows_and_new_content_replaces_them() {
        let (dir, mut edits) = two_pending();
        let id = edits.review.selected.clone().unwrap();
        let number = |edits: &Edits| edits.review.loaded_diff(&id).unwrap().0;
        assert_eq!((sync(&mut edits), sync(&mut edits)), (1, 0));
        let first = number(&edits);
        let entry = edits.review.pending.iter().find(|f| f.item.id == id);
        let job = |entry: &EditEntry| Job::Diff {
            archive: None,
            entry: Box::new(entry.clone()),
            live: true,
        };
        let job = job(&entry.unwrap().item);
        let again = run(job, &edits.store);
        edits.review.finish(again);
        assert_eq!((number(&edits), sync(&mut edits)), (first, 0));

        fs::write(dir.path().join("repo/a"), "newer\n").unwrap();
        drive(&mut edits, Action::Reload);
        assert_ne!(number(&edits), first);
        assert_eq!(sync(&mut edits), 1);
    }

    #[test]
    fn the_whole_file_toggle_leaves_the_folds() {
        let (_dir, mut edits) = two_pending();
        let id = edits.review.selected.clone().unwrap();
        drive(&mut edits, Action::ToggleFold(id.clone(), 1));
        for want in [true, false, true] {
            drive(&mut edits, Action::ToggleWhole(id.clone()));
            assert_eq!(edits.review.is_whole(&id), want);
            assert_eq!(edits.review.open_folds[&id].len(), 1);
        }
    }

    #[test]
    fn keys_act_on_the_selected_pending_file_in_the_edits_view_only() {
        let (_dir, mut edits) = two_pending();
        let id = edits.review.selected.clone().unwrap();
        let shown = Some(PeekView::Edits);
        let key = |edits: &Edits, keys| edit_key(shown, false, &edits.review, &press(keys));
        let accept = EditKey::Do(Action::Act(Act::Accept, id.clone()));
        assert_eq!(key(&edits, "ctrl-enter"), accept);
        let reject = EditKey::Do(Action::Act(Act::Reject, id));
        assert_eq!(key(&edits, "ctrl-backspace"), reject);
        for keys in ["enter", "ctrl-shift-enter", "ctrl-alt-backspace", "escape"] {
            assert_eq!(key(&edits, keys), EditKey::Pass, "{keys}");
        }
        // PR view, hidden, or a deny reason, rename or palette open.
        for (view, typing) in [(Some(PeekView::Pr), false), (None, false), (shown, true)] {
            for keys in ["ctrl-enter", "ctrl-backspace", "escape"] {
                let got = edit_key(view, typing, &edits.review, &press(keys));
                assert_eq!(got, EditKey::Pass, "{view:?} {typing} {keys}");
            }
        }
        let held = KeyDownEvent {
            is_held: true,
            ..press("ctrl-enter")
        };
        let got = edit_key(shown, false, &edits.review, &held);
        assert_eq!(got, EditKey::Swallow);
        drive(&mut edits, Action::Tab(Tab::Accepted));
        assert_eq!(key(&edits, "ctrl-enter"), EditKey::Swallow);
    }

    #[test]
    fn an_open_question_takes_only_escape() {
        let (_dir, mut edits) = two_pending();
        drive(&mut edits, Action::ClearSession);
        assert_eq!(edits.review.ask, Some(Ask::Clear { pending: 2 }));
        let key = |keys| edit_key(Some(PeekView::Edits), false, &edits.review, &press(keys));
        assert_eq!(key("ctrl-enter"), EditKey::Swallow);
        assert_eq!(key("ctrl-backspace"), EditKey::Swallow);
        assert_eq!(key("escape"), EditKey::Do(Action::Cancel));
    }

    #[test]
    fn a_comparison_takes_only_escape() {
        let (dir, mut edits) = two_pending();
        let id = edits.review.selected.clone().unwrap();
        for name in ["a", "b"] {
            fs::write(dir.path().join("repo").join(name), "newer\n").unwrap();
        }
        drive(&mut edits, Action::Act(Act::Accept, id));
        drive(&mut edits, Action::Compare);
        assert!(edits.review.ask.is_none() && edits.review.compare.is_some());
        let key = |keys| edit_key(Some(PeekView::Edits), false, &edits.review, &press(keys));
        assert_eq!(key("ctrl-enter"), EditKey::Swallow);
        assert_eq!(key("escape"), EditKey::Do(Action::Cancel));
    }

    #[test]
    fn the_pending_number_counts_edits_and_held_files() {
        let (_dir, mut edits) = two_pending();
        let held = PendingReview {
            id: 0,
            ws_id: 1,
            pane_id: 2,
            cwd: "repo".into(),
            kind: ReviewKind::GitCommit,
            argv: Vec::new(),
            files: vec![ReviewFile { path: "c".into() }],
            snapshot: String::new(),
            verdicts: Default::default(),
        };
        assert_eq!(pending_number(&edits.review, [].into_iter()), 2);
        assert_eq!(pending_number(&edits.review, [held].iter()), 3);
        let id = edits.review.selected.clone().unwrap();
        drive(&mut edits, Action::Act(Act::Accept, id));
        assert_eq!(pending_number(&edits.review, [].into_iter()), 1);
    }

    #[test]
    fn each_way_of_opening_shows_its_view() {
        let mut edits = Edits::new(Path::new("home"), UiPrefs::default());
        assert_eq!(edits.view, PeekView::Edits);
        for (how, view) in [
            (Opened::Review, PeekView::Pr),
            (Opened::Button, PeekView::Edits),
            (Opened::NewReview, PeekView::Pr),
        ] {
            edits.opened(how);
            assert_eq!(edits.view, view, "{how:?}");
        }
    }

    #[test]
    fn an_unusable_home_is_one_status_line() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        let mut edits = Edits::new(&file.join("home"), UiPrefs::default());
        drive(&mut edits, Action::Reload);
        assert_eq!(edits.review.status().len(), 1);
        assert_eq!(pending_number(&edits.review, [].into_iter()), 0);
    }

    #[test]
    fn the_first_comment_is_the_one_of_the_lowest_line() {
        use Side::{New, Old};
        type Case = (&'static [(Side, usize)], Option<usize>);
        // Comments in the order of adding, and the place of the one to open.
        let cases: [Case; 8] = [
            (&[], None),
            (&[(New, 7)], Some(0)),
            (&[(New, 2), (New, 5), (New, 9)], Some(0)),
            (&[(New, 9), (New, 5), (New, 2)], Some(2)),
            (&[(New, 4), (Old, 4)], Some(1)),
            (&[(Old, 4), (New, 4)], Some(0)),
            (&[(Old, 8), (New, 3)], Some(1)),
            (&[(New, 6), (New, 1), (Old, 1), (Old, 5)], Some(2)),
        ];
        for (added, want) in cases {
            let comments: Vec<Comment> = added
                .iter()
                .map(|&(side, line)| Comment {
                    side,
                    line,
                    quoted: String::new(),
                    text: "note".into(),
                    lost: false,
                })
                .collect();
            assert_eq!(first_comment(&comments), want, "{added:?}");
        }
    }
}
