//! The search of the commits section. The text is kept in memory only.

use std::path::PathBuf;
use std::time::Duration;

use arvine_mux::history::{find_commits, Commit};
use gpui::{div, prelude::*, px, AnyElement, Context, KeyDownEvent, MouseButton, Window};

use super::{Commits, Signal, LIMIT};
use crate::gui::edits_rail::small;
use crate::gui::overview::rows_shown;
use crate::gui::ArvineView;
use crate::shortcuts::{is_leader, leader_live};
use crate::terminal_input::{
    insert_cursor_marker, map_keystroke, type_key, AppShortcut, InputAction, Typed,
};
use crate::theme::{Radius, Space};

/// The most characters of the searched text.
pub const MAX_TEXT: usize = 200;
/// The time after the last change before the text is searched.
const PAUSE: Duration = Duration::from_millis(250);

type Found = Result<Vec<Commit>, String>;

/// A search to run off the UI thread.
pub struct SearchJob {
    epoch: u64,
    signal: Signal,
    cwd: PathBuf,
    text: String,
}

impl SearchJob {
    /// Blocking.
    pub fn run(&self) -> Found {
        find_commits(&self.cwd, &self.text, LIMIT)
    }
}

#[derive(Default)]
pub struct Search {
    text: String,
    focused: bool,
    /// Bumped with each change of what is searched; a pause counts for the last one.
    edits: u64,
    /// The pause after the last change is over, or Enter was pressed.
    due: bool,
    /// The text and signal of the last job, unless its answer was dropped.
    asked: Option<(String, Signal)>,
    running: bool,
    hits: Option<Found>,
}

impl Search {
    /// The text as typed.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What is searched; empty for no search.
    fn query(&self) -> &str {
        self.text.trim()
    }

    pub fn focused(&self) -> bool {
        self.focused
    }

    pub fn focus(&mut self) {
        self.focused = true;
    }

    /// Releases the keys and keeps the text; false when the field did not have them.
    pub fn release(&mut self) -> bool {
        std::mem::take(&mut self.focused)
    }

    pub fn searching(&self) -> bool {
        self.running && !self.query().is_empty()
    }

    /// The pause after change `n` is over; false when a later change came.
    pub fn pause_over(&mut self, n: u64) -> bool {
        let last = n == self.edits;
        self.due |= last;
        last
    }

    /// Empties everything for another tab or folder. A running job still counts as running.
    pub(super) fn clear(&mut self) {
        self.text.clear();
        (self.focused, self.due, self.asked, self.hits) = (false, false, None, None);
    }
}

/// No control characters, and nothing that changes the direction or breaks the line.
fn clean(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    text.chars().filter(|c| !hidden(*c)).collect()
}

fn limit(text: &mut String) {
    if let Some((end, _)) = text.char_indices().nth(MAX_TEXT) {
        text.truncate(end);
    }
}

/// Whose a key is while the field has the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyUse {
    /// The app's: a shortcut or the leader.
    Pass,
    Type,
    Paste,
    /// Nobody's: it must not reach the pane.
    Swallow,
}

pub fn key_use(
    key: &str,
    key_char: Option<&str>,
    control: bool,
    shift: bool,
    alt: bool,
    platform: bool,
) -> KeyUse {
    match map_keystroke(key, key_char, control, shift, alt) {
        InputAction::Shortcut(AppShortcut::PasteClipboard) => KeyUse::Paste,
        InputAction::Shortcut(_) => KeyUse::Pass,
        _ if is_leader(key, control, shift, alt) => KeyUse::Pass,
        // Control with Alt is AltGr, which types; either one alone does not.
        _ if platform || control != alt => KeyUse::Swallow,
        _ if !control && matches!(key, "escape" | "enter" | "backspace" | "space") => KeyUse::Type,
        _ if key_char.is_some_and(|typed| !clean(typed).is_empty()) => KeyUse::Type,
        _ => KeyUse::Swallow,
    }
}

/// A text field of the Overview that takes the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// The commit message.
    Message,
    Search,
}

/// Which field has the keys; `None`: they are the terminal's. A search field that is not
/// on screen has none.
pub fn field_with_keys(message: bool, search_focused: bool, on_screen: bool) -> Option<Field> {
    if message {
        Some(Field::Message)
    } else {
        (search_focused && on_screen).then_some(Field::Search)
    }
}

impl Commits {
    /// Whether the rows are those of a search.
    pub fn shows_hits(&self) -> bool {
        self.search.hits.is_some()
    }

    /// Whether the hover-opened panel stays when the pointer leaves it: a closed panel
    /// releases the search field, and the typing would go on into the pane.
    pub fn keeps_panel(&self, typing_reason: bool) -> bool {
        typing_reason || self.search.focused
    }

    /// The list in use: the hits of a search, else the newest commits.
    pub(super) fn rows(&self) -> Option<&Found> {
        self.search.hits.as_ref().or(self.list.as_ref())
    }

    /// How many of [`Commits::rows`] are shown. All hits are.
    pub(super) fn row_limit(&self, expanded: bool) -> usize {
        if self.shows_hits() {
            LIMIT
        } else {
            rows_shown(super::PREVIEW, expanded)
        }
    }

    /// Closes the open commit when the list in use does not have it.
    pub(super) fn close_unlisted(&mut self) {
        let gone = match (&self.open, self.rows()) {
            (Some(open), Some(Ok(list))) => !list.iter().any(|c| c.id == *open),
            _ => false,
        };
        if gone {
            self.open = None;
        }
    }

    /// The search to start now, after [`Commits::sync`].
    pub fn search_job(&mut self, visible: bool) -> Option<SearchJob> {
        let (_, cwd) = self.tab.as_ref().filter(|_| visible)?;
        let search = &mut self.search;
        let text = search.text.trim();
        let same = |(asked, signal): &(String, Signal)| asked == text && *signal == self.signal;
        if search.running
            || !search.due
            || text.is_empty()
            || search.asked.as_ref().is_some_and(same)
        {
            return None;
        }
        let text = text.to_string();
        search.asked = Some((text.clone(), self.signal));
        search.running = true;
        Some(SearchJob {
            epoch: self.epoch,
            signal: self.signal,
            cwd: cwd.clone(),
            text,
        })
    }

    pub fn finish_search(&mut self, job: &SearchJob, found: Found) {
        self.search.running = false;
        if job.epoch != self.epoch || job.text != self.search.query() {
            self.search.asked = None;
            return;
        }
        self.search.asked = Some((job.text.clone(), job.signal));
        self.search.hits = Some(found);
        self.close_unlisted();
    }

    /// A key of [`KeyUse::Type`]. Returns the number of the pause to wait for.
    pub fn type_search(&mut self, key: &str, key_char: Option<&str>, held: bool) -> Option<u64> {
        let before = self.search.query().to_string();
        let search = &mut self.search;
        if key == "escape" {
            // A repeat is left from an Escape that closed something else.
            if held {
                return None;
            }
            if search.text.is_empty() {
                search.focused = false;
            } else {
                search.text.clear();
            }
        } else {
            let typed = key_char.or((key == "space").then_some(" ")).map(clean);
            match type_key(&mut search.text, key, typed.as_deref(), false, false) {
                Typed::Save => search.due = true,
                Typed::Edited | Typed::Cancel => limit(&mut search.text),
            }
        }
        self.search_changed(&before)
    }

    /// Adds the first line of `text`. Returns the number of the pause to wait for.
    pub fn paste_search(&mut self, text: &str) -> Option<u64> {
        let before = self.search.query().to_string();
        let line = text.split(['\n', '\r']).next().unwrap_or_default();
        self.search.text.push_str(&clean(line));
        limit(&mut self.search.text);
        self.search_changed(&before)
    }

    fn search_changed(&mut self, before: &str) -> Option<u64> {
        let search = &mut self.search;
        if search.query() == before {
            return None;
        }
        search.edits += 1;
        search.due = false;
        if search.query().is_empty() {
            (search.asked, search.hits) = (None, None);
            self.close_unlisted();
            return None;
        }
        Some(search.edits)
    }
}

impl ArvineView {
    /// The field of the Overview that has the keys.
    fn field(&mut self, cx: &mut Context<Self>) -> Option<Field> {
        let message = self.message_has_keys(cx);
        let search = self.commits.search.focused();
        field_with_keys(message, search, self.commits_on_screen())
    }

    /// Whether no key may reach a pane because a field of the Overview has them.
    pub(in crate::gui) fn field_has_keys(&mut self, cx: &mut Context<Self>) -> bool {
        self.field(cx).is_some()
    }

    /// Pastes into the field that has the keys; false: the paste is the pane's.
    pub(in crate::gui) fn paste_field(&mut self, cx: &mut Context<Self>) -> bool {
        match self.field(cx) {
            Some(Field::Message) => self.paste_message(cx),
            Some(Field::Search) => {
                self.paste_into_search(cx);
                cx.notify();
                true
            }
            None => false,
        }
    }

    /// The letter after the leader. The Code tab drops a paste, which is for its hidden pane;
    /// the search field over it still takes one.
    pub(in crate::gui) fn leader_shortcut(
        &mut self,
        shortcut: AppShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if shortcut == AppShortcut::PasteClipboard && self.field(cx) == Some(Field::Search) {
            self.paste_into_search(cx);
        } else {
            self.run_shortcut(shortcut, window, cx);
        }
    }

    /// An image has no text: it goes nowhere.
    fn paste_into_search(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let pause = self.commits.paste_search(&text);
            self.wait_for_pause(pause, cx);
        }
    }

    /// True if the key was for the search field.
    pub(in crate::gui) fn search_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        // An overlay, another input or an armed leader has the keyboard.
        if !self.commits.search.focused()
            || !self.commits_on_screen()
            || self.show_palette
            || self.rename_edit.is_some()
            || self.show_menu
            || self.show_view_settings
            || leader_live(self.leader_armed, std::time::Instant::now())
        {
            return false;
        }
        let ks = &ev.keystroke;
        let (key, key_char, m) = (ks.key.as_str(), ks.key_char.as_deref(), ks.modifiers);
        match key_use(key, key_char, m.control, m.shift, m.alt, m.platform) {
            KeyUse::Pass => return false,
            KeyUse::Swallow => {}
            KeyUse::Paste => self.paste_into_search(cx),
            KeyUse::Type => {
                let pause = self.commits.type_search(key, key_char, ev.is_held);
                // Held, the key that closed the field must not reach the pane behind.
                if !self.commits.search.focused() {
                    self.wiring.edits.closer = Some(ks.key.clone());
                }
                self.wait_for_pause(pause, cx);
            }
        }
        cx.notify();
        true
    }

    /// Starts a timer only for a change of the text, so nothing runs while idle.
    fn wait_for_pause(&self, pause: Option<u64>, cx: &mut Context<Self>) {
        let Some(n) = pause else {
            return;
        };
        let timer = cx.background_executor().timer(PAUSE);
        cx.spawn(async move |view, cx| {
            timer.await;
            let _ = view.update(cx, |this, cx| {
                if this.commits.search.pause_over(n) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn run_search(&mut self, visible: bool, cx: &mut Context<Self>) {
        let Some(job) = self.commits.search_job(visible) else {
            return;
        };
        let task = cx.background_executor().spawn(async move {
            let found = job.run();
            (job, found)
        });
        cx.spawn(async move |view, cx| {
            let (job, found) = task.await;
            let _ = view.update(cx, |this, cx| {
                this.commits.finish_search(&job, found);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_search_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let search = &self.commits.search;
        let text = search.text();
        let shown = if search.focused() {
            insert_cursor_marker(text, text.chars().count())
        } else if text.is_empty() {
            "Search commits".to_string()
        } else {
            text.to_string()
        };
        let typed = search.focused() || !text.is_empty();
        div()
            .id("ov-commit-search")
            .px(Space::xs())
            .py(px(3.))
            .rounded(Radius::sm())
            .border_1()
            .border_color(if search.focused() {
                t.border_focus()
            } else {
                t.border()
            })
            .flex()
            .flex_row()
            .items_center()
            .gap(Space::xs())
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.rename_edit = None;
                    this.commits.search.focus();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.commits.search.release() {
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .text_color(if typed {
                        t.text_primary()
                    } else {
                        t.text_muted()
                    })
                    .child(shown),
            )
            .when(search.searching(), |el| el.child(small(t, "Searching...")))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Instant;

    use arvine_mux::history::CommitChanges;

    use super::*;
    use crate::gui::commits::{Job, Loaded};

    fn commit(n: u8) -> Commit {
        Commit {
            id: n.to_string(),
            short_id: n.to_string(),
            author: "ann".into(),
            time: 1,
            subject: "s".into(),
            merge: false,
        }
    }

    /// The pull request panel keeps a file's peek only while this answers yes.
    #[test]
    fn a_file_of_any_hit_is_shown_collapsed_too_and_none_of_an_unlisted_commit() {
        let tab = Some((1, Path::new("a")));
        let mut c = Commits::default();
        for job in c.sync(tab, Some((1, Instant::now())), true) {
            c.finish(&job, Loaded::List(Ok((0..9).map(commit).collect())));
        }
        c.paste_search("x");
        c.search.due = true;
        let job = c.search_job(true).expect("a search");
        c.finish_search(&job, Ok((10..20).map(commit).collect()));
        c.toggle("18");
        for job in c.sync(tab, c.signal, true) {
            assert!(matches!(job, Job::Changes { .. }));
            let changes = CommitChanges {
                message: String::new(),
                files: vec![arvine_mux::git::FileDiffStat {
                    path: "f".into(),
                    insertions: 0,
                    deletions: 0,
                }],
                diff: Ok(String::new()),
            };
            c.finish(&job, Loaded::Changes(Ok(changes)));
        }
        let shows = |c: &Commits| {
            [false, true].map(|all| c.shows_file((1, Path::new("a")), all, "18", "f"))
        };
        assert_eq!(shows(&c), [true, true]);
        c.type_search("escape", None, false);
        assert_eq!(shows(&c), [false, false]);
    }
}
