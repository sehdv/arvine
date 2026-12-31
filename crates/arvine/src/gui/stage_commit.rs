//! The commit field of the staging page: the message of each tab, the keys it takes, and how
//! it is drawn.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use arvine_mux::barn::flatten_line;
use arvine_mux::commit::{commit, Committed};
use arvine_mux::workspace::WorkspaceId;
use gpui::{div, prelude::*, px, Context, Div, KeyDownEvent, Keystroke, MouseButton};

use super::code_peek_diff::visible;
use super::edits_rail::pill_look;
use super::overview::{overview_visible, OverviewPage};
use super::stage_page::undo::made_by;
use super::stage_page::StagePage;
use super::ArvineView;
use crate::line_comments::is_bidi;
use crate::shortcuts::is_leader;
use crate::terminal_input::{
    insert_cursor_marker, map_keystroke, type_key, AppShortcut, InputAction,
};
use crate::theme::{Radius, Space, Theme};

/// Characters of a commit message.
pub const MAX_MESSAGE: usize = 10_000;
const LINE_H: f32 = 18.0;
/// Lines the field and the reason of a failure grow to before they scroll.
const FIELD_LINES: f32 = 6.0;
const REASON_LINES: f32 = 8.0;

/// What a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Not the field's: it goes on as usual.
    Pass,
    Taken,
    Paste,
    Commit,
}

/// One commit on its way, as it was asked for.
#[derive(Debug, Clone)]
pub struct Sent {
    pub tab: WorkspaceId,
    pub cwd: PathBuf,
    pub message: String,
}

#[derive(Default)]
struct Draft {
    text: String,
    /// The folder of the commit that runs.
    running: Option<PathBuf>,
    /// What the last commit said: it was made, or why not.
    outcome: Option<Result<String, String>>,
}

/// The messages of all tabs, kept in memory only, and which field has the keys.
// shortcut: the cursor is always at the end; a real editor is needed for arrows and selection.
#[derive(Default)]
pub struct Messages {
    focus: Option<WorkspaceId>,
    tabs: HashMap<WorkspaceId, Draft>,
}

impl Messages {
    pub fn text(&self, tab: WorkspaceId) -> &str {
        self.tabs.get(&tab).map_or("", |d| &d.text)
    }

    pub fn outcome(&self, tab: WorkspaceId) -> Option<&Result<String, String>> {
        self.tabs.get(&tab)?.outcome.as_ref()
    }

    pub fn focused(&self) -> Option<WorkspaceId> {
        self.focus
    }

    pub fn focus(&mut self, tab: WorkspaceId) {
        self.focus = Some(tab);
    }

    pub fn release(&mut self) {
        self.focus = None;
    }

    /// Whether a commit of this tab or of this folder runs.
    pub fn busy(&self, tab: WorkspaceId, cwd: &Path) -> bool {
        self.tabs.iter().any(|(id, draft)| {
            let folder = draft.running.as_deref();
            folder.is_some_and(|folder| *id == tab || folder == cwd)
        })
    }

    fn add(&mut self, typed: &str) {
        let Some(tab) = self.focus else {
            return;
        };
        let text = &mut self.tabs.entry(tab).or_default().text;
        let room = MAX_MESSAGE.saturating_sub(text.chars().count());
        text.extend(typed.chars().take(room));
    }

    /// False: no field has the keys, so the text belongs elsewhere.
    pub fn paste(&mut self, pasted: &str) -> bool {
        let lines = pasted.replace("\r\n", "\n").replace('\r', "\n");
        let clean = |line| {
            let line: String = flatten_line(line);
            line.chars().filter(|&c| !is_bidi(c)).collect::<String>()
        };
        let lines: Vec<String> = lines.split('\n').map(clean).collect();
        self.add(&lines.join("\n"));
        self.focus.is_some()
    }

    pub fn key(&mut self, stroke: &Keystroke, held: bool) -> Key {
        let Some(tab) = self.focus else {
            return Key::Pass;
        };
        let m = stroke.modifiers;
        // Cmd counts as Ctrl, so a macOS shortcut types nothing.
        let ctrl = m.control || m.platform;
        let key = stroke.key.to_ascii_lowercase();
        let typed = stroke.key_char.as_deref();
        let action = map_keystroke(&key, typed, m.control, m.shift, m.alt);
        match key.as_str() {
            "escape" => self.release(),
            "enter" if ctrl && !m.alt => return if held { Key::Taken } else { Key::Commit },
            "enter" => self.add("\n"),
            "v" if ctrl && !m.alt => return Key::Paste,
            _ if action == InputAction::Shortcut(AppShortcut::PasteClipboard) => return Key::Paste,
            // App shortcuts go on working, the leader among them.
            _ if matches!(action, InputAction::Shortcut(_)) => return Key::Pass,
            // Not Cmd: the window reads Cmd+Space as a space for the pane.
            _ if is_leader(&key, m.control, m.shift, m.alt) => return Key::Pass,
            "backspace" => {
                let text = &mut self.tabs.entry(tab).or_default().text;
                type_key(text, &key, None, ctrl, m.alt);
            }
            _ => {
                // AltGr arrives as Ctrl with Alt.
                let alt_gr = m.control && m.alt;
                let mut one = String::new();
                type_key(&mut one, &key, typed, ctrl && !alt_gr, m.alt && !alt_gr);
                self.add(&one);
            }
        }
        Key::Taken
    }

    /// Marks the commit of this tab as running.
    pub(super) fn send(&mut self, tab: WorkspaceId, cwd: PathBuf) -> Sent {
        let draft = self.tabs.entry(tab).or_default();
        draft.running = Some(cwd.clone());
        draft.outcome = None;
        Sent {
            tab,
            cwd,
            message: draft.text.clone(),
        }
    }

    /// The commit of this tab was undone: its message returns to an empty field, and the line
    /// that told of it, "said", says so unless a newer commit has spoken.
    pub(super) fn take_back(
        &mut self,
        tab: WorkspaceId,
        said: &Option<Result<String, String>>,
        message: &str,
    ) {
        let draft = self.tabs.entry(tab).or_default();
        if draft.text.is_empty() {
            draft.text = message.chars().take(MAX_MESSAGE).collect();
        }
        if draft.running.is_none() && draft.outcome == *said {
            let line = "Commit taken back: its changes are staged again";
            draft.outcome = Some(Ok(line.into()));
        }
    }

    pub(super) fn answer(&mut self, sent: &Sent, done: Result<Committed, String>) {
        let draft = self.tabs.entry(sent.tab).or_default();
        draft.running = None;
        if done.is_ok() && draft.text == sent.message {
            draft.text.clear();
        }
        // Git's and the hooks' words hold untrusted text.
        draft.outcome = Some(match done {
            Ok(made) => Ok(visible(&format!("Committed {}: {}", made.id, made.summary))),
            Err(why) => Err(why.split('\n').map(visible).collect::<Vec<_>>().join("\n")),
        });
    }
}

impl StagePage {
    fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(sent) = self.page.start_commit() else {
            return;
        };
        cx.notify();
        cx.spawn(async move |view, cx| {
            let asked = sent.clone();
            let (done, made) = cx
                .background_executor()
                .spawn(async move {
                    let done = commit(&asked.cwd, &asked.message);
                    let made = done.as_ref().ok().and_then(|c| made_by(&asked.cwd, c));
                    (done, made)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.page.committed(&sent, done);
                this.page.offer_commit(&sent, made);
                cx.notify();
            });
        })
        .detach();
    }

    /// The message field, the Commit button and what the last commit said.
    pub(super) fn commit_area(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let tab = self.page.tab()?;
        let messages = &self.page.messages;
        let focused = messages.focused() == Some(tab);
        let text = messages.text(tab);
        let mut lines: Vec<String> = text.split('\n').map(visible).collect();
        if let Some(last) = lines.last_mut().filter(|_| focused) {
            *last = insert_cursor_marker(last, usize::MAX);
        }
        let empty = !focused && text.is_empty();
        if empty {
            lines = vec!["Commit message".into()];
        }
        let line = |text: String| div().min_h(px(LINE_H)).child(text);
        let boxed = |id: &'static str, most: f32| {
            div()
                .id(id)
                .flex_shrink_0()
                .max_h(px(LINE_H * most + 10.))
                .overflow_y_scroll()
                .line_height(px(LINE_H))
                .px(Space::xs())
                .py(px(4.))
                .border_1()
                .rounded(Radius::sm())
        };
        let field = boxed("commit-message", FIELD_LINES)
            .track_scroll(&self.message_scroll)
            .bg(t.bg_base())
            .border_color(if focused {
                t.border_focus()
            } else {
                t.border()
            })
            .when(empty, |f| f.text_color(t.text_muted()))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.page.messages.focus(tab);
                    cx.notify();
                }),
            )
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.page.messages.release();
                cx.notify();
            }))
            .children(lines.into_iter().map(line));
        let ready = self.page.can_commit();
        let label = if self.page.committing() {
            "Committing..."
        } else {
            "Commit"
        };
        let button = if ready {
            pill_look(t, "commit", label, true).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.commit(cx)),
            )
        } else {
            pill_look(t, "commit", label, false)
                .text_color(t.text_muted())
                .opacity(0.5)
                .cursor_default()
        };
        let said = messages.outcome(tab).map(|outcome| match outcome {
            Ok(made) => div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_color(t.text_muted())
                .child(made.clone())
                .into_any_element(),
            Err(why) => boxed("commit-failed", REASON_LINES)
                .border_color(t.border())
                .text_color(t.diff_del())
                .children(why.split('\n').map(|l| line(l.to_string())))
                .into_any_element(),
        });
        let area = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(Space::xs())
            .child(field)
            .child(div().flex().justify_end().child(button))
            .children(said);
        Some(area)
    }
}

impl ArvineView {
    /// Whether the commit field takes the keys. A field that is no longer on screen, or
    /// belongs to another tab, gives them back here.
    pub(super) fn message_has_keys(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.stage.read(cx).page.messages.focused() else {
            return false;
        };
        let active = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
        };
        let open = overview_visible(self.overview_mode, self.overview_hover)
            && self.overview_page == OverviewPage::Diff;
        self.stage.update(cx, |view, cx| {
            let shown = open && view.on && active == Some(tab) && view.page.tab() == Some(tab);
            if !shown {
                view.page.messages.release();
                cx.notify();
            }
            shown
        })
    }

    /// True if the key was for the commit field.
    pub(super) fn message_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.message_has_keys(cx) {
            return false;
        }
        // Else the field's own last key would count as held over, and could not repeat.
        if !event.is_held {
            self.wiring.edits.closer = None;
        }
        if self.typing_elsewhere(event) {
            return false;
        }
        let key = self.stage.update(cx, |view, cx| {
            let key = view.page.messages.key(&event.keystroke, event.is_held);
            match key {
                Key::Pass => return key,
                Key::Commit => view.commit(cx),
                Key::Taken => view.message_scroll.scroll_to_bottom(),
                Key::Paste => {}
            }
            cx.notify();
            key
        });
        if key == Key::Pass {
            return false;
        }
        if key == Key::Paste {
            self.paste_message(cx);
        }
        // Held, the key that let go or committed must not reach the pane behind.
        if key == Key::Commit || self.stage.read(cx).page.messages.focused().is_none() {
            self.wiring.edits.closer = Some(event.keystroke.key.clone());
        }
        true
    }

    /// Pastes into the commit field if it has the keys; false: the paste is the pane's.
    pub(super) fn paste_message(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.message_has_keys(cx) {
            return false;
        }
        // An image has no text: it goes nowhere.
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        self.stage.update(cx, |view, cx| {
            view.page.messages.paste(&text.unwrap_or_default());
            view.message_scroll.scroll_to_bottom();
            cx.notify();
        });
        true
    }
}
