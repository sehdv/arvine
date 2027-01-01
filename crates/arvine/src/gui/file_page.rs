//! A read-only page over the panes that shows one text file of a repository and goes to a line.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

use gpui::{
    div, prelude::*, px, uniform_list, AnyElement, Context, Div, KeyDownEvent, Keystroke,
    ListHorizontalSizingBehavior, Pixels, Rgba, ScrollStrategy, UniformListScrollHandle, Window,
};

use super::code_peek_diff::visible;
use super::edits::{Opened, PeekView};
use super::edits_diff::{CODE, CODE_FONT, ROW};
use super::sheen::sheen;
use super::tooltips::tip;
use super::{icons, ArvineView};
use crate::repo_files::{self, Text};
use crate::shortcuts::is_leader;
use crate::terminal_input::{map_keystroke, AppShortcut, InputAction};
use crate::theme::{Radius, Space, Theme};

#[derive(Default)]
pub(super) struct FilePage {
    /// Counts the opens: a read only fills the page that asked for it.
    latest: u64,
    open: Option<Open>,
}

struct Open {
    root: PathBuf,
    path: String,
    line: Option<u32>,
    content: Content,
    scroll: UniformListScrollHandle,
}

enum Content {
    Loading,
    Failed(String),
    Shown {
        lines: Vec<String>,
        cut: bool,
        /// The line with the most characters; the list takes its width from it.
        /// shortcut: a line of fewer but wider characters may be clipped; measure them if seen.
        widest: usize,
    },
}

impl Content {
    /// What stands where the lines would, when there are none.
    fn instead(&self) -> Option<String> {
        match self {
            Content::Loading => Some("Loading…".into()),
            Content::Failed(why) => Some(format!("This file cannot be shown: {why}")),
            Content::Shown { lines, .. } => lines.is_empty().then(|| "The file is empty".into()),
        }
    }

    fn below(&self) -> Option<&'static str> {
        matches!(self, Content::Shown { cut: true, .. }).then_some("Only the beginning is shown")
    }
}

impl FilePage {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    fn open(&mut self, root: PathBuf, path: String, line: Option<u32>) -> u64 {
        self.latest += 1;
        self.open = Some(Open {
            root,
            path,
            line,
            content: Content::Loading,
            scroll: UniformListScrollHandle::new(),
        });
        self.latest
    }

    fn close(&mut self) {
        self.open = None;
    }

    /// Takes the result of the read `ticket` asked for; false when the page has moved on.
    fn finish(&mut self, ticket: u64, result: Result<Text, String>) -> bool {
        let latest = self.latest;
        let Some(open) = self.open.as_mut().filter(|_| ticket == latest) else {
            return false;
        };
        open.content = match result {
            Err(why) => Content::Failed(why),
            Ok(Text { lines, cut }) => {
                let widest = lines
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, line)| line.chars().count())
                    .map_or(0, |(row, _)| row);
                if let Some(row) = target_row(open.line, lines.len()) {
                    open.scroll
                        .scroll_to_item_strict(row, ScrollStrategy::Center);
                }
                Content::Shown { lines, cut, widest }
            }
        };
        true
    }

    /// How far the lines are scrolled sideways.
    fn sideways(&self) -> f32 {
        self.open.as_ref().map_or(0., |open| {
            pinned_at(open.scroll.0.borrow().base_handle.offset().x)
        })
    }

    /// Moves the lines by one key.
    fn scroll(&self, by: Move) {
        let Some(open) = &self.open else { return };
        let Content::Shown { lines, .. } = &open.content else {
            return;
        };
        let handle = open.scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        let view = f32::from(handle.bounds().size.height);
        offset.y = px(-scrolled(by, -f32::from(offset.y), lines.len(), view));
        handle.set_offset(offset);
    }
}

/// The row of `line`, which counts from 1; a line past the end is the last row.
fn target_row(line: Option<u32>, rows: usize) -> Option<usize> {
    let line = usize::try_from(line?).unwrap_or(usize::MAX);
    Some(line.saturating_sub(1).min(rows.checked_sub(1)?))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Move {
    Up,
    Down,
    PageUp,
    PageDown,
    Top,
    Bottom,
}

/// How far down the first visible pixel is after `by`, from `top`, in a view `view` high.
fn scrolled(by: Move, top: f32, rows: usize, view: f32) -> f32 {
    let end = (rows as f32 * ROW - view).max(0.);
    // One row of the last page stays in sight.
    let page = (view - ROW).max(ROW);
    let to = match by {
        Move::Up => top - ROW,
        Move::Down => top + ROW,
        Move::PageUp => top - page,
        Move::PageDown => top + page,
        Move::Top => 0.,
        Move::Bottom => end,
    };
    to.clamp(0., end)
}

#[derive(Debug, PartialEq)]
enum PageKey {
    /// An app shortcut or the leader: the page closes and the key acts as always.
    Leave,
    Close,
    Scroll(Move),
    /// Goes nowhere, so no pane behind the page gets it.
    Swallow,
}

fn page_key(ks: &Keystroke) -> PageKey {
    let m = ks.modifiers;
    let action = map_keystroke(&ks.key, ks.key_char.as_deref(), m.control, m.shift, m.alt);
    // Paste is a shortcut too, but it writes into the pane.
    let app = matches!(action, InputAction::Shortcut(s) if s != AppShortcut::PasteClipboard);
    if !m.platform && (app || is_leader(&ks.key, m.control, m.shift, m.alt)) {
        return PageKey::Leave;
    }
    if m.control || m.alt || m.platform {
        return PageKey::Swallow;
    }
    match ks.key.to_ascii_lowercase().as_str() {
        "escape" => PageKey::Close,
        "up" => PageKey::Scroll(Move::Up),
        "down" => PageKey::Scroll(Move::Down),
        "pageup" => PageKey::Scroll(Move::PageUp),
        "pagedown" => PageKey::Scroll(Move::PageDown),
        "home" => PageKey::Scroll(Move::Top),
        "end" => PageKey::Scroll(Move::Bottom),
        _ => PageKey::Swallow,
    }
}

/// Room for the number of the last of `rows` lines in the code font.
fn number_width(rows: usize) -> f32 {
    let digits = rows.max(1).ilog10() + 1;
    digits as f32 * CODE * 0.6
}

/// The page in a window of this size: most of it, but no wider or higher than is easy to read.
fn page_size(width: f32, height: f32) -> (f32, f32) {
    ((width * 0.8).min(1100.), (height * 0.8).min(800.))
}

/// Room below the lines when no footer is, so that the square ground of a number does not paint
/// over the card's rounded corner.
fn corner_room(footer: bool) -> Pixels {
    if footer {
        px(0.)
    } else {
        Radius::lg() - px(1.)
    }
}

/// Runs a read, turning a panic in it into a failure the page can show.
fn caught(read: impl FnOnce() -> Result<Text, String>) -> Result<Text, String> {
    catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| Err("reading it failed".into()))
}

/// Holds the list of lines. The code font is set here and not on the list: the list measures
/// its widest line with the text style around it.
fn code_area() -> Div {
    div()
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .font_family(CODE_FONT)
        .text_size(px(CODE))
        .line_height(px(ROW))
}

/// The surface of the page, the same as the command search.
fn card(t: Theme) -> Div {
    div()
        .bg(t.bg_floating())
        .shadow_lg()
        .border_1()
        .border_color(t.border())
        .rounded(Radius::lg())
        .flex()
        .flex_col()
}

fn button(t: Theme, id: &'static str) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .px(Space::sm())
        .py(px(3.))
        .rounded(Radius::sm())
        .text_xs()
        .text_color(t.text_muted())
        .cursor_pointer()
        .hover(|s| s.bg(t.bg_card_active()))
}

/// One numbered line; `marked` is the line the page was opened at.
/// `at` is how far the lines are scrolled sideways.
fn line_row(t: Theme, row: usize, line: &str, numbers: f32, marked: bool, at: f32) -> Div {
    div()
        .w_full()
        .h(px(ROW))
        .flex()
        .items_center()
        .pr(Space::md())
        .when(marked, |el| el.bg(t.bg_card_active()))
        // Holds the room of the number; the one seen is drawn last, above the text.
        .child(number_cell(t, numbers, String::new(), marked).invisible())
        .child(
            div()
                .whitespace_nowrap()
                .text_color(t.text_primary())
                .child(line.to_string()),
        )
        .child(pinned_cell(t, row, numbers, marked, at))
}

/// The number of a line with the edge of the marked one.
fn number_cell(t: Theme, numbers: f32, number: String, marked: bool) -> Div {
    div()
        .h(px(ROW))
        .flex_shrink_0()
        .flex()
        .items_center()
        .pl(Space::sm())
        .pr(Space::md())
        .border_l_2()
        .border_color(gpui::transparent_black())
        .when(marked, |el| el.border_color(t.border_focus()))
        .child(
            div()
                .w(px(numbers))
                .flex()
                .justify_end()
                .text_color(t.text_muted())
                .child(number),
        )
}

/// The number cell at the left edge of a list scrolled `at` pixels sideways.
fn pinned_cell(t: Theme, row: usize, numbers: f32, marked: bool, at: f32) -> Div {
    number_cell(t, numbers, (row + 1).to_string(), marked)
        .absolute()
        .top_0()
        .left(px(at))
        // Only then is there text under it.
        .when(at > 0., |el| {
            let solid = Rgba {
                a: 1.,
                ..t.bg_floating()
            };
            el.bg(if marked {
                solid.blend(t.bg_card_active())
            } else {
                solid
            })
        })
}

/// Where the number cell stands in its row for the list's sideways offset, which is 0 or less.
fn pinned_at(offset: Pixels) -> f32 {
    (-f32::from(offset)).max(0.)
}

impl ArvineView {
    /// Shows the file at `path` in the repository at `root`, at `line` when one is given.
    pub(super) fn open_file_page(
        &mut self,
        root: PathBuf,
        path: String,
        line: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        // A leader still waiting for its letter would take the next key behind the page.
        self.leader_armed = None;
        let ticket = self.file_page.open(root.clone(), path.clone(), line);
        let read = cx.background_spawn(async move { caught(|| repo_files::read(&root, &path)) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                if this.file_page.finish(ticket, result) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows the file the window was asked for, if any. Call it on a wake and never while
    /// drawing: it notifies the view.
    pub(super) fn show_requested_file(&mut self, cx: &mut Context<Self>) {
        let asked = {
            let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.take_file_to_show()
        };
        let Some(file) = asked else {
            return;
        };
        if self.show_palette {
            self.toggle_palette(cx);
        }
        if self.show_view_settings {
            self.show_view_settings = false;
            self.end_dragging_opacity();
        }
        self.show_menu = false;
        self.worktree_input = None;
        self.close_context_menu();
        // The Edits view's file menu is drawn above the page. Opening the view it already shows
        // closes that menu and changes nothing else.
        if self.wiring.edits.view == PeekView::Edits {
            self.wiring.edits.opened(Opened::Button);
        }
        self.open_file_page(file.root, file.path, file.line, cx);
    }

    /// Takes the keys of the open page; true when nothing else may have this one.
    pub(super) fn file_page_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.file_page.is_open() {
            return false;
        }
        let key = page_key(&event.keystroke);
        match key {
            PageKey::Leave | PageKey::Close => self.file_page.close(),
            PageKey::Scroll(by) => self.file_page.scroll(by),
            PageKey::Swallow => {}
        }
        cx.notify();
        key != PageKey::Leave
    }

    pub(super) fn render_file_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.file_page.open.as_ref()?;
        let t = self.theme;
        let viewport = window.viewport_size();
        let (width, height) = page_size(viewport.width.into(), viewport.height.into());
        let (root, path) = (open.root.clone(), open.path.clone());
        let shown_path = visible(&path);
        let whole_path = shown_path.clone();

        let head = div()
            .flex_shrink_0()
            .px(Space::md())
            .py(Space::sm())
            .border_b_1()
            .border_color(t.border())
            .flex()
            .items_center()
            .gap(Space::sm())
            .child(icons::file_icon(t, &path))
            .child(
                div()
                    .id("file-page-path")
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_sm()
                    .text_color(t.text_primary())
                    .tooltip(tip(t, whole_path))
                    .child(shown_path),
            )
            .child(
                button(t, "file-page-reveal")
                    .child("Show in file explorer")
                    .on_click(move |_, _, cx| {
                        // Reveal only: never open or run what is in the repository.
                        if let Some(file) = crate::opener::resolve_repo_file(&root, &path) {
                            cx.reveal_path(&crate::opener::shell_path(&file));
                        }
                    }),
            )
            .child(
                button(t, "file-page-close")
                    .child(icons::icon(icons::CLOSE, 14., t.icon()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.file_page.close();
                        cx.notify();
                    })),
            );

        let note = |text: String| {
            div()
                .p(Space::md())
                .text_sm()
                .text_color(t.text_muted())
                .child(text)
        };
        let body = match (open.content.instead(), &open.content) {
            (None, Content::Shown { lines, widest, .. }) => {
                let marked = target_row(open.line, lines.len());
                let numbers = number_width(lines.len());
                let rows = cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                    let shown = this.file_page.open.as_ref().map(|open| &open.content);
                    let Some(Content::Shown { lines, .. }) = shown else {
                        return Vec::new();
                    };
                    let at = this.file_page.sideways();
                    let rows = lines.iter().enumerate().skip(range.start).take(range.len());
                    rows.map(|(row, line)| {
                        line_row(this.theme, row, line, numbers, marked == Some(row), at)
                    })
                    .collect()
                });
                let list = uniform_list("file-page-lines", lines.len(), rows)
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .with_width_from_item(Some(*widest))
                    .track_scroll(&open.scroll)
                    .flex_1()
                    .min_h(px(0.));
                code_area().child(list).into_any_element()
            }
            (text, _) => note(text.unwrap_or_default()).flex_1().into_any_element(),
        };

        let footer = open.content.below();
        let page = card(t)
            .id("file-page-card")
            .w(px(width))
            .h(px(height))
            .pb(corner_room(footer.is_some()))
            .overflow_hidden()
            .child(sheen(Radius::lg() - px(1.), t.light))
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(head)
            .child(body)
            .children(footer.map(|text| {
                note(text.to_string())
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(t.border())
            }));

        let backdrop = div()
            .id("file-page-backdrop")
            .occlude()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .bg(t.scrim(0x66))
            .flex()
            .items_center()
            .justify_center()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.file_page.close();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(page);
        Some(backdrop.into_any_element())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_file_page.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_file_page_sideways.rs"]
mod sideways;

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_file_page_corner.rs"]
mod corner;
