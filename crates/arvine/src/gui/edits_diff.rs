//! The right side of the Edits view: status, an open question, and the diffs on screen. The PR view
//! shows its files in the same rows. Paths and contents are untrusted and only ever drawn as text.

mod colour;
mod controls;
mod question;
mod title;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use arvine_mux::file_tree::TreeFile;
use arvine_mux::syntax::Token;
use arvine_mux::text_diff::{FileDiff, Line, LineEnd, RowAt, Side, TextDiff, WholeRow};
use gpui::{
    div, font, pattern_slash, point, prelude::*, px, uniform_list, AnyElement, App, Context, Div,
    Entity, HighlightStyle, Rgba, ScrollEvent, StyledText, UniformListScrollHandle, Window,
};

pub(super) use colour::Colours;
use colour::{paint, token_colour};
use controls::{bar, head, pill, tool_line, view_toggle};
use question::{comparison, question};
use title::title;

use super::code_peek_diff::visible;
use super::comment_messages;
use super::edits::PeekView;
use super::pr_list::badge;
use super::whole_file::{self, At, Kind, Note, GUTTER};
use super::wiring::Wiring;
use super::ArvineView;
#[cfg(test)]
use crate::edit_review::Act;
use crate::edit_review::{Action, Ask, Diff, EditReview, File, Tab};
use crate::theme::{Space, Theme};

/// Height of every row.
pub(super) const ROW: f32 = 20.;
pub(super) const CODE: f32 = 11.;
pub(super) const CODE_FONT: &str = "Consolas";
/// Width of a line number with its gap.
const NUMBER: f32 = 52.;
/// Room after the longest line, enough for a line end label.
const AFTER: f32 = 90.;

/// The status messages as drawn; they name files.
fn status_lines(review: &EditReview) -> Vec<String> {
    review.status().iter().map(|s| visible(s)).collect()
}

/// What the rows are of; scroll positions are kept by it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
enum Key {
    #[default]
    All,
    File(String),
    /// A comparison or a pull request's file; its position goes when something else shows.
    Compare(String),
}

/// The syntax colours of a line: byte ranges and what is in them.
pub(super) type Spans = [(Range<usize>, Token)];

/// One file's part of the rows.
#[derive(Debug, Default)]
struct Section {
    id: String,
    path: String,
    /// None for a comparison and in the PR view.
    file: Option<File>,
    /// Has a row of its own above the others.
    head: bool,
    /// 0 while loading.
    number: u64,
    diff: Option<Arc<Diff>>,
    open: HashSet<usize>,
    rows: Vec<RowAt>,
    /// Shown as the whole file.
    is_whole: bool,
    /// Rows of the whole file, drawn instead of `rows`; empty while the changes are shown.
    whole: Vec<WholeRow>,
    /// Lines can be commented on: a pending file.
    commentable: bool,
    /// Saved comments, for the pill beside the view toggle.
    comments: usize,
    /// Rows of the comments and the input, between those of `whole`.
    notes: Vec<Note>,
    /// Row this section starts at.
    first: usize,
    colours: Option<Colours>,
}

impl Section {
    /// The only one of its view.
    fn single(id: &str, path: &str, number: u64, diff: Option<&Arc<Diff>>) -> Self {
        Self {
            id: id.into(),
            path: path.into(),
            number,
            diff: diff.cloned(),
            ..Self::default()
        }
    }

    fn text(&self) -> Option<&TextDiff> {
        match self.diff.as_deref() {
            Some(Ok(FileDiff::Text(text))) => Some(text),
            _ => None,
        }
    }

    /// Stands in for the rows where there are none.
    fn note(&self) -> String {
        match self.diff.as_deref() {
            None => "Loading...".into(),
            Some(Err(e)) => visible(e),
            Some(Ok(FileDiff::Binary)) => "Binary file, no text to compare".into(),
            Some(Ok(FileDiff::TooLarge)) => "The file is too large to compare".into(),
            Some(Ok(FileDiff::Text(_))) => "Empty file".into(),
        }
    }

    /// Whether there are lines to compare and count, as far as is known yet.
    fn has_lines(&self) -> bool {
        let diff = self.diff.as_deref();
        !matches!(diff, Some(Ok(FileDiff::Binary | FileDiff::TooLarge)))
    }

    fn len(&self) -> usize {
        let rows = if self.whole.is_empty() && self.notes.is_empty() {
            self.rows.len()
        } else {
            self.whole.len() + self.notes.len()
        };
        usize::from(self.head) + rows.max(1)
    }

    /// Which half of the view toggle is marked, true for the whole file; None without the toggle.
    fn toggle(&self) -> Option<bool> {
        self.text().map(|_| self.is_whole)
    }

    /// The row of the whole file that the first change starts at.
    fn first_change(&self) -> Option<usize> {
        let text = self.text()?;
        let changed = |at: &WholeRow| text.pair(at.pair).is_some_and(|(.., changed)| changed);
        let line = self.whole.iter().position(changed)?;
        Some(whole_file::row_of(&self.notes, line))
    }

    /// The row that shows a line, or the fold that hides it. `side` is None if the line was
    /// noted side by side, where one row has both.
    fn row_of(&self, pair: usize, side: Option<Side>) -> usize {
        if self.whole.is_empty() {
            let after = self.rows.partition_point(|r| pair_of(r) <= pair);
            return after.saturating_sub(1);
        }
        let side = side.unwrap_or(Side::New);
        let exact = self
            .whole
            .iter()
            .position(|at| *at == WholeRow { pair, side });
        // A removed line has no new side, and an unchanged one no old row.
        let other = || self.whole.iter().position(|at| at.pair == pair);
        let line = exact.or_else(other).unwrap_or(0);
        whole_file::row_of(&self.notes, line)
    }

    /// The line of `whole` at a row, or above the row of a comment; the first line above those
    /// at the top.
    fn line_at(&self, row: usize) -> usize {
        let line = |row| match whole_file::at(&self.notes, row) {
            At::Line(line) => Some(line),
            At::Note(_) => None,
        };
        (0..=row).rev().find_map(line).unwrap_or(0)
    }

    /// The row `lead` rows from a line's, if that is still a comment's; else the line's.
    fn beside(&self, row: usize, lead: isize) -> usize {
        let note = |row: &usize| matches!(whole_file::at(&self.notes, *row), At::Note(_));
        row.checked_add_signed(lead).filter(note).unwrap_or(row)
    }

    fn updated_ms(&self) -> u64 {
        self.file.as_ref().map_or(0, |f| f.item.updated_ms)
    }
}

/// First pair that a row shows or hides.
fn pair_of(row: &RowAt) -> usize {
    match row {
        RowAt::Pair(i) => *i,
        RowAt::Fold { start, .. } => *start,
    }
}

/// What is at the top of the view, in terms that outlive a new layout.
#[derive(Debug, Clone, Default)]
struct Place {
    id: String,
    updated_ms: u64,
    number: u64,
    /// Within the section.
    row: usize,
    /// See [`pair_of`]; means something only for the same diff.
    pair: Option<usize>,
    /// Which line of the pair, in the whole file only.
    side: Option<Side>,
    /// Rows from that line down to the one at the top, which is a comment's then.
    lead: isize,
    /// Pixels of the row above the edge.
    part: f32,
}

/// A loaded diff that needs its colours.
pub(super) struct Plain {
    pub id: String,
    pub number: u64,
    pub path: String,
    pub diff: Arc<Diff>,
}

/// The rows on screen and where they are scrolled to.
#[derive(Default)]
pub(super) struct DiffView {
    key: Key,
    sections: Vec<Section>,
    places: HashMap<Key, Place>,
    /// The selection the rows were last scrolled to, or that scrolling made.
    followed: Option<String>,
    /// The file and row the input was last brought into view at.
    input: Option<(String, usize)>,
    scroll: UniformListScrollHandle,
    /// Of the list when it was last drawn; 0 before that.
    height: f32,
    /// How far both halves are moved to the left.
    x: f32,
}

impl DiffView {
    /// Lays out what the state shows now, reusing what did not change. Returns new texts to colour.
    pub fn sync(&mut self, review: &mut EditReview) -> Vec<Plain> {
        let closed = HashSet::new();
        let mut wanted = Vec::new();
        let key = if let Some(compare) = &review.compare {
            let (id, name) = (&compare.target.id, &compare.target.name);
            let mut section = Section::single(id, name, compare.number, compare.diff.as_ref());
            section.is_whole = review.is_whole(id);
            wanted.push((section, &compare.open));
            Key::Compare(id.clone())
        } else {
            let files = review.files().iter().map(|f| (f.item.id.as_str(), f));
            let files: HashMap<&str, &File> = files.collect();
            for id in review.shown() {
                let Some(file) = files.get(id.as_str()) else {
                    continue;
                };
                let loaded = review.loaded_diff(&id);
                let open = review.open_folds.get(&id).unwrap_or(&closed);
                let section = Section {
                    path: file.path.clone(),
                    file: Some((*file).clone()),
                    head: review.review_all,
                    is_whole: review.is_whole(&id),
                    commentable: review.tab == Tab::Pending,
                    comments: match review.tab {
                        Tab::Pending => review.comment_count(&id),
                        _ => 0,
                    },
                    number: loaded.map_or(0, |(number, _)| number),
                    diff: loaded.map(|(_, diff)| Arc::clone(diff)),
                    id,
                    ..Section::default()
                };
                wanted.push((section, open));
            }
            match &review.selected {
                Some(id) if !review.review_all => Key::File(id.clone()),
                _ => Key::All,
            }
        };
        let selected = review.selected.as_deref();
        let plain = self.lay_out(key, wanted, review.review_all, selected, Some(review));
        if review.compare.is_none() {
            self.scroll_to_change(|id| review.take_scroll(id));
        }
        self.show_input();
        plain
    }

    /// Puts the first change of a file just opened whole at the top, once its rows are there.
    /// `take` answers once for the id of that file.
    pub fn scroll_to_change(&mut self, mut take: impl FnMut(&str) -> bool) {
        let mut sections = self.sections.iter();
        let Some(section) = sections.find(|s| s.number > 0 && take(&s.id)) else {
            return;
        };
        // Without a change, the top of the file.
        let row = section
            .first_change()
            .map_or(0, |row| usize::from(section.head) + row);
        let y = (section.first + row) as f32 * ROW;
        let handle = self.scroll.0.borrow().base_handle.clone();
        handle.set_offset(point(px(0.), px(-y)));
        if let Some(place) = self.place(y) {
            self.places.insert(self.key.clone(), place);
        }
    }

    /// Like [`Self::sync`], for one file that is no edit. `diff` is None while loading; a new one
    /// needs a new number.
    pub fn sync_file(
        &mut self,
        path: &str,
        number: u64,
        diff: Option<&Arc<Diff>>,
        open: &HashSet<usize>,
        whole: bool,
    ) -> Vec<Plain> {
        let number = diff.map_or(0, |_| number);
        let mut section = Section::single(path, path, number, diff);
        section.is_whole = whole;
        let key = Key::Compare(path.into());
        self.lay_out(key, vec![(section, open)], false, None, None)
    }

    /// Scrolls the least that brings the input wholly into view, once it is new or has another
    /// last row. Without a height yet, [`Self::fit`] comes back to it.
    fn show_input(&mut self) {
        let input = self.sections.iter().find_map(|s| {
            let last = |n: &&Note| matches!(n.kind, Kind::Draft { last: true });
            let row = usize::from(s.head) + s.notes.iter().find(last)?.row;
            Some((s.id.clone(), row, s.first + row))
        });
        let seen = input.as_ref().map(|(id, row, _)| (id.clone(), *row));
        if seen == self.input || (seen.is_some() && self.height <= 0.) {
            return;
        }
        self.input = seen;
        let Some((.., row)) = input else {
            return;
        };
        let top = row as f32 * ROW;
        let y = self.y();
        let to = y.min(top).max(top + ROW - self.height);
        if to != y {
            let handle = self.scroll.0.borrow().base_handle.clone();
            handle.set_offset(point(px(0.), px(-to)));
            if let Some(place) = self.place(to) {
                self.places.insert(self.key.clone(), place);
            }
        }
    }

    /// `selected` matters only in review-all. `review` has the comments; None for a file that is
    /// no edit.
    fn lay_out(
        &mut self,
        key: Key,
        wanted: Vec<(Section, &HashSet<usize>)>,
        review_all: bool,
        selected: Option<&str>,
        review: Option<&EditReview>,
    ) -> Vec<Plain> {
        let old = std::mem::take(&mut self.sections).into_iter();
        let mut old: HashMap<String, Section> = old.map(|s| (s.id.clone(), s)).collect();
        let mut plain = Vec::new();
        let mut first = 0;
        for (mut section, open) in wanted {
            let same = old.remove(&section.id);
            let mut same = same.filter(|old| old.number == section.number);
            section.open = open.clone();
            section.first = first;
            section.rows = match &mut same {
                Some(old) if old.open == *open => std::mem::take(&mut old.rows),
                _ => section.text().map(|t| t.layout(open)).unwrap_or_default(),
            };
            if section.is_whole {
                section.whole = match &mut same {
                    Some(old) if !old.whole.is_empty() => std::mem::take(&mut old.whole),
                    _ => section.text().map(TextDiff::whole).unwrap_or_default(),
                };
            }
            let comments = review
                .filter(|_| section.is_whole && section.commentable)
                .and_then(|r| r.comments(&section.id));
            if let Some((comments, text)) = comments.zip(section.text()) {
                section.notes = whole_file::notes(text, &section.whole, comments);
            }
            if let Some(old) = same {
                section.colours = old.colours;
            } else if let (Some(_), Some(diff)) = (section.text(), &section.diff) {
                plain.push(Plain {
                    id: section.id.clone(),
                    number: section.number,
                    path: section.path.clone(),
                    diff: Arc::clone(diff),
                });
            }
            first += section.len();
            self.sections.push(section);
        }
        self.keep_scrolled(key, review_all, selected);
        plain
    }

    /// Puts the same content at the top as before the new layout, or the file just selected.
    fn keep_scrolled(&mut self, key: Key, review_all: bool, selected: Option<&str>) {
        let same = self.key == key;
        self.key = key;
        if !same {
            self.x = 0.;
            self.places.retain(|key, _| match key {
                Key::File(_) => true,
                Key::All => review_all,
                Key::Compare(_) => false,
            });
        }
        let mut place = self.places.get(&self.key).cloned();
        if !same && matches!(self.key, Key::File(_)) {
            let now = self.sections.first().map(Section::updated_ms);
            place = place.filter(|p| Some(p.updated_ms) == now);
        }
        if !review_all {
            self.followed = None;
        } else if self.key == Key::All && self.followed.as_deref() != selected {
            self.followed = selected.map(Into::into);
            place = self.followed.clone().map(|id| Place {
                id,
                ..Place::default()
            });
        }
        let y = place.as_ref().and_then(|p| self.y_of(p));
        let y = y.unwrap_or(if same { self.y() } else { 0. });
        let handle = self.scroll.0.borrow().base_handle.clone();
        handle.set_offset(point(px(0.), px(-y)));
        // While a diff loads there is only a note, which must not become the position.
        let loading = |p: &Place| {
            let mut sections = self.sections.iter();
            sections.any(|s| s.id == p.id && s.number == 0)
        };
        if let Some(place) = place.filter(loading).or_else(|| self.place(y)) {
            self.places.insert(self.key.clone(), place);
        }
    }

    /// Call before a click or key changes the state.
    pub fn before(&mut self, action: &Action) {
        match action {
            // Goes to the top of the file even if it is selected already.
            Action::Select(_) => self.followed = None,
            Action::ToggleFold(..) | Action::ToggleWhole(_) | Action::OpenWhole(_) => {
                if let Some(place) = self.place(self.y()) {
                    self.places.insert(self.key.clone(), place);
                }
            }
            _ => {}
        }
    }

    /// Takes a background result, unless its diff is gone by now.
    pub fn coloured(&mut self, id: &str, number: u64, colours: Colours) {
        let mut sections = self.sections.iter_mut();
        if let Some(section) = sections.find(|s| s.id == id && s.number == number) {
            section.colours = Some(colours);
        }
    }

    /// Rows of the list. In review-all, blank ones let the last file reach the top.
    fn rows(&self) -> usize {
        let Some(last) = self.sections.last() else {
            return 0;
        };
        let blank = match self.key {
            Key::All => ((self.height / ROW).ceil() as usize).saturating_sub(last.len()),
            Key::File(_) | Key::Compare(_) => 0,
        };
        last.first + last.len() + blank
    }

    /// Takes the height the list is drawn with. True if it is new: the list was laid out and its
    /// position cut for the old one, so it has to be drawn again.
    fn fit(&mut self, height: f32) -> bool {
        if (height - self.height).abs() < 0.01 {
            return false;
        }
        self.height = height;
        let place = self.places.get(&self.key);
        if let Some(y) = place.and_then(|p| self.y_of(p)) {
            let handle = self.scroll.0.borrow().base_handle.clone();
            handle.set_offset(point(px(0.), px(-y)));
        }
        self.show_input();
        true
    }

    fn y(&self) -> f32 {
        -f32::from(self.scroll.0.borrow().base_handle.offset().y)
    }

    /// The section a row belongs to, and the row within it.
    fn at(&self, row: usize) -> Option<(&Section, usize)> {
        let after = self.sections.partition_point(|s| s.first <= row);
        let section = self.sections.get(after.checked_sub(1)?)?;
        Some((section, row - section.first))
    }

    fn place(&self, y: f32) -> Option<Place> {
        let top = (y / ROW).max(0.).floor();
        let (section, row) = self.at(top as usize)?;
        let content = row.checked_sub(usize::from(section.head));
        let line = content.map(|i| section.line_at(i));
        let whole = line.and_then(|i| section.whole.get(i));
        let lead = match (content.zip(line), whole) {
            (Some((row, line)), Some(_)) => {
                row as isize - whole_file::row_of(&section.notes, line) as isize
            }
            _ => 0,
        };
        let folded = || content.and_then(|i| section.rows.get(i)).map(pair_of);
        Some(Place {
            id: section.id.clone(),
            updated_ms: section.updated_ms(),
            number: section.number,
            row,
            pair: whole.map(|at| at.pair).or_else(folded),
            side: whole.map(|at| at.side),
            lead,
            part: y - top * ROW,
        })
    }

    fn y_of(&self, place: &Place) -> Option<f32> {
        let section = self.sections.iter().find(|s| s.id == place.id)?;
        let row = match place.pair {
            Some(pair) if place.number == section.number => {
                let line = section.row_of(pair, place.side);
                usize::from(section.head) + section.beside(line, place.lead)
            }
            _ => place.row.min(section.len() - 1),
        };
        Some((section.first + row) as f32 * ROW + place.part)
    }

    /// Notes where the user scrolled to. In review-all, returns the file at the top if it is not
    /// the selected one.
    fn scrolled(&mut self) -> Option<String> {
        let max = f32::from(self.scroll.0.borrow().base_handle.max_offset().y);
        let y = self.y();
        let before = self.places.get(&self.key).and_then(|p| self.y_of(p));
        // The note of a loading file can be too short to reach the kept position.
        if (before.unwrap_or(0.).min(max) - y).abs() < 0.01 {
            return None;
        }
        let place = self.place(y)?;
        let id = place.id.clone();
        self.places.insert(self.key.clone(), place);
        let other = self.key == Key::All && self.followed.as_ref() != Some(&id);
        other.then(|| {
            self.followed = Some(id.clone());
            id
        })
    }

    /// How far the halves can move until the end of the longest line shows.
    fn max_x(&self, window: &Window) -> f32 {
        let text = window.text_system();
        let advance = text.ch_advance(text.resolve_font(&font(CODE_FONT)), px(CODE));
        let advance = advance.map_or(CODE * 0.6, f32::from);
        let width = self.scroll.0.borrow().base_handle.bounds().size.width;
        self.past_edge(advance, width.into())
    }

    /// How much of the longest line does not fit, in a list of the given width.
    fn past_edge(&self, advance: f32, width: f32) -> f32 {
        let past = self.sections.iter().filter_map(|s| {
            // A comment's characters, and one for the caret.
            let notes = s.notes.iter().map(|n| n.text.chars().count() + 1);
            let widest = notes.fold(s.colours.as_ref()?.widest, usize::max);
            let longest = widest as f32 * advance + AFTER;
            let room = if s.whole.is_empty() {
                width / 2. - NUMBER
            } else {
                width - GUTTER
            };
            Some(longest - room)
        });
        past.fold(0., f32::max)
    }

    fn row(&self, row: usize, t: Theme, cx: &mut Context<ArvineView>) -> Div {
        let out = div().w_full().h(px(ROW)).flex().items_center();
        let muted = |text: String| div().text_color(t.text_muted()).child(text);
        // Blank rows count as the last file's, past its end.
        let Some((section, row)) = self.at(row).filter(|(s, row)| *row < s.len()) else {
            return out;
        };
        let content = match (row.checked_sub(usize::from(section.head)), &section.file) {
            (Some(content), _) => content,
            (None, Some(file)) => return head(out, file, section, t, cx),
            (None, None) => return out,
        };
        let line = match whole_file::at(&section.notes, content) {
            At::Line(line) => line,
            At::Note(note) => {
                let note = whole_file::note_row(t, &section.id, note, self.x, cx);
                return div().w_full().h(px(ROW)).child(note);
            }
        };
        if let (Some(at), Some(text)) = (section.whole.get(line), section.text()) {
            let colours = section.colours.as_ref();
            let spans = colours
                .zip(text.pair(at.pair))
                .and_then(|(c, (old, new, _))| {
                    let is_new = at.side == Side::New;
                    let line = if is_new { new } else { old };
                    Some(c.line(line?, is_new))
                });
            let button = section
                .commentable
                .then(|| whole_file::comment_button(t, &section.id, text, *at, cx));
            let spans = spans.unwrap_or_default();
            return whole_file::row(t, text, *at, spans, self.x, button.flatten());
        }
        match section.rows.get(content) {
            None => out
                .px(Space::md())
                .overflow_hidden()
                .whitespace_nowrap()
                .child(muted(section.note())),
            Some(RowAt::Fold {
                id: fold, lines, ..
            }) => {
                let id = format!("edit-fold-{}-{fold}", section.id);
                let show = Action::ToggleFold(section.id.clone(), *fold);
                out.px(Space::md())
                    .gap(Space::sm())
                    .bg(t.bg_card_active())
                    .child(muted(format!("{lines} unchanged lines")))
                    .child(pill(t, id, "Show", None, false, show, cx).h(px(ROW - 2.)))
            }
            Some(RowAt::Pair(pair)) => {
                let pair = section.text().and_then(|text| text.pair(*pair));
                let Some((old, new, changed)) = pair else {
                    return out;
                };
                let ends = end_labels(old, new);
                let half = |line: Option<&Line>, is_new: bool, end| {
                    let colours = section.colours.as_ref();
                    let line = line.map(|line| {
                        let spans = colours.map(|c| c.line(line, is_new));
                        (line, spans.unwrap_or_default())
                    });
                    self.half(t, line, changed, is_new, end)
                };
                out.font_family(CODE_FONT)
                    .text_size(px(CODE))
                    .child(half(old, false, ends.map(|e| e.0)))
                    .child(half(new, true, ends.map(|e| e.1)))
            }
        }
    }

    fn half(
        &self,
        t: Theme,
        line: Option<(&Line, &Spans)>,
        changed: bool,
        is_new: bool,
        end: Option<&'static str>,
    ) -> Div {
        let out = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .when(is_new, |el| el.border_l_1().border_color(t.border()));
        let Some((line, spans)) = line else {
            // 1 + 4 pixels fit a row's height, so the lines go on from row to row.
            return out.bg(pattern_slash(t.text_muted().alpha(0.13), 1., 4.));
        };
        let (tint, _) = tints(t, is_new);
        let (text, looks) = marked_text(t, line, spans, changed, is_new);
        let text = StyledText::new(text).with_highlights(looks);
        let moved = div()
            .relative()
            .left(px(-self.x))
            .flex()
            .whitespace_nowrap()
            .child(div().flex_shrink_0().child(text))
            .children(end.map(|end| {
                div()
                    .flex_shrink_0()
                    .ml(Space::md())
                    .text_color(t.text_muted())
                    .child(end)
            }));
        out.when(changed, |el| el.bg(tint))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(NUMBER))
                    .pr(Space::md())
                    .text_right()
                    .text_color(t.text_muted())
                    .child(line.number.to_string()),
            )
            .child(div().flex_1().min_w(px(0.)).overflow_hidden().child(moved))
    }
}

/// The background of a changed line of one side, and of the words marked in it.
pub(super) fn tints(t: Theme, is_new: bool) -> (Rgba, Rgba) {
    if is_new {
        (t.diff_add_bg(), t.diff_add().alpha(0.34))
    } else {
        (t.diff_del_bg(), t.diff_del().alpha(0.38))
    }
}

/// A line as drawn, with the looks of its syntax colours and marked words.
pub(super) fn marked_text(
    t: Theme,
    line: &Line,
    spans: &Spans,
    changed: bool,
    is_new: bool,
) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    let (text, runs) = paint(line, spans);
    let (tint, strong) = tints(t, is_new);
    let behind = if changed {
        t.bg_pane().blend(tint)
    } else {
        t.bg_pane()
    };
    let looks = runs.into_iter().map(|run| {
        let behind = if run.marked {
            behind.blend(strong)
        } else {
            behind
        };
        let colour = run.token.map_or(t.text_secondary(), |k| token_colour(t, k));
        let colour = if run.hidden { t.diff_del() } else { colour };
        let look = HighlightStyle {
            color: Some(t.readable(colour, behind).into()),
            background_color: run.marked.then(|| strong.into()),
            ..HighlightStyle::default()
        };
        (run.range, look)
    });
    (text, looks.collect())
}

/// The line above the rows of a pull request's file.
fn read_only_line<T>(
    view: &DiffView,
    file: &TreeFile<T>,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> Div {
    let lines = view.sections.iter().all(Section::has_lines);
    let section = view.sections.first();
    let whole = section.and_then(|s| Some(view_toggle(t, &s.id, s.toggle()?, cx)));
    bar(t)
        .child(title(file, lines, t).flex_1().min_w(px(0.)))
        .children(whole)
        .child(badge(t, "read only"))
}

/// Names of two line ends that differ; the text alone would look unchanged.
pub(super) fn end_labels(
    old: Option<&Line>,
    new: Option<&Line>,
) -> Option<(&'static str, &'static str)> {
    let (old, new) = (old?.end, new?.end);
    let name = |end| match end {
        LineEnd::Lf => "LF",
        LineEnd::CrLf => "CRLF",
        LineEnd::None => "no newline",
    };
    (old != new).then(|| (name(old), name(new)))
}

/// The tool line and the rows. It draws itself after the view that holds it, because
/// `render_diff` changes the view and needs the window; the caller of [`render`] has neither.
#[derive(IntoElement)]
pub(super) struct Pane(pub Entity<ArvineView>);

impl RenderOnce for Pane {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0.update(cx, |view, cx| view.render_diff(window, cx))
    }
}

/// Messages that reached no pane, or the one just placed. An element of its own, because
/// [`render`] is given only the review.
#[derive(IntoElement)]
struct Unsent(Entity<ArvineView>);

impl RenderOnce for Unsent {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0.update(cx, |view, cx| {
            let t = view.theme;
            let messages = comment_messages::render(&view.wiring.edits.messages, t, cx);
            div().flex_shrink_0().children(messages)
        })
    }
}

impl ArvineView {
    fn render_diff(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Wiring { edits, pr_list, .. } = &mut self.wiring;
        let shown = edits.view;
        let view = match shown {
            PeekView::Edits => &mut edits.diff,
            PeekView::Pr => &mut pr_list.view,
        };
        // Widths come with the colours; until then the halves stay where they are.
        let mut texts = view.sections.iter().filter(|s| s.text().is_some());
        if texts.all(|s| s.colours.is_some()) {
            view.x = view.x.min(view.max_x(window));
        }
        let (view, review) = (&*view, &edits.review);
        let comparing = shown == PeekView::Edits && review.compare.is_some();
        let titled = shown == PeekView::Edits && review.review_all;
        let mut list = uniform_list(
            ("edit-diff", shown as usize),
            view.rows(),
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let (t, view) = (this.theme, this.wiring.diff_of(shown));
                let bounds = view.scroll.0.borrow().base_handle.bounds();
                if view.fit(bounds.size.height.into()) {
                    cx.on_next_frame(window, |_, _, cx| cx.notify());
                }
                let view = &*view;
                range.map(|row| view.row(row, t, cx)).collect()
            }),
        );
        // A sideways wheel moves the halves, not the list.
        list.style().restrict_scroll_to_axis = Some(true);
        let out = div().flex_1().min_h(px(0.)).flex().flex_col();
        let line = match shown {
            PeekView::Edits if comparing => None,
            PeekView::Edits => Some(tool_line(view.sections.first(), review, t, cx)),
            PeekView::Pr => {
                let file = pr_list.selected.as_ref();
                file.map(|file| read_only_line(view, file, t, cx))
            }
        };
        let unsent = (shown == PeekView::Edits).then(|| Unsent(cx.entity()));
        let out = out.children(line).children(unsent);
        let lines = view.sections.iter().all(Section::has_lines);
        let whole = view.sections.first().is_some_and(|s| s.is_whole);
        out.when(!titled && !comparing && !whole && lines, |el| {
            let side = |name| div().flex_1().px(Space::md()).py(px(3.)).child(name);
            el.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .text_size(px(CODE))
                    .text_color(t.text_muted())
                    .border_b_1()
                    .border_color(t.border())
                    .child(side("Original"))
                    .child(side("Proposed").border_l_1().border_color(t.border())),
            )
        })
        .child(
            div()
                .id("edit-diff-box")
                .flex_1()
                .min_h(px(0.))
                .flex()
                .flex_col()
                .line_height(px(ROW))
                .on_scroll(cx.listener(Self::on_diff_scroll))
                .child(list.flex_1().min_h(px(0.)).track_scroll(&view.scroll)),
        )
    }

    /// Runs after the list has moved itself up or down.
    fn on_diff_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.wiring.diff_of(self.wiring.edits.view);
        let delta = event.delta.pixel_delta(px(ROW));
        if delta.x.abs() > delta.y.abs() {
            let max = view.max_x(window);
            view.x = (view.x - f32::from(delta.x)).clamp(0., max);
            cx.notify();
        } else if let Some(id) = view.scrolled() {
            self.do_edit_action(Action::Select(id), cx);
        }
    }
}

/// Fills the right side while no file is shown.
pub(super) fn nothing(title: &'static str, text: &'static str, t: Theme) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(Space::md())
        .child(div().text_size(px(16.)).child(title))
        .child(div().text_color(t.text_muted()).child(text))
}

pub(super) fn render(state: &EditReview, t: Theme, cx: &mut Context<ArvineView>) -> AnyElement {
    let asking = |said: String| {
        bar(t)
            .bg(t.warm_yellow(0x1a))
            .child(div().flex_1().min_w(px(0.)).child(said))
    };
    let mut out = div()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .flex()
        .flex_col()
        // A tool line has the status in it.
        .when(state.compare.is_some() || state.shown().is_empty(), |el| {
            el.children(status_lines(state).into_iter().map(|s| {
                let line = div().flex_shrink_0().px(Space::md()).py(Space::xs());
                line.text_color(t.text_muted()).child(s)
            }))
        });
    if let Some(ask) = &state.ask {
        let q = question(ask, state);
        let compare = matches!(ask, Ask::Conflict(_));
        let (no, yes) = (Action::Cancel, Action::Confirm);
        out = out.child(
            asking(format!("{} {}", q.title, q.text))
                .child(pill(t, "ask-no", "Cancel", None, false, no, cx))
                .child(pill(t, "ask-yes", q.confirm, None, !compare, yes, cx))
                .when(compare, |el| {
                    let show = Action::Compare;
                    el.child(pill(t, "ask-show", "Show difference", None, true, show, cx))
                }),
        );
    }
    if let Some(compare) = &state.compare {
        let target = &compare.target;
        let confirm = format!("{} anyway", target.act.label());
        let (no, yes) = (Action::Cancel, Action::Confirm);
        let text = matches!(compare.diff.as_deref(), Some(Ok(FileDiff::Text(_))));
        let toggle = text.then(|| view_toggle(t, &target.id, state.is_whole(&target.id), cx));
        out = out.child(
            asking(comparison(target, compare.left()))
                .children(toggle)
                .child(pill(t, "cmp-no", "Close", None, false, no, cx))
                .child(pill(t, "cmp-yes", confirm, None, false, yes, cx)),
        );
    } else if state.shown().is_empty() {
        let empty = if state.tab != Tab::Pending {
            None
        } else if !state.pending.is_empty() {
            Some((
                "Pick a file to review",
                "Original on the left, the agent's version on the right.",
            ))
        } else if !state.incomplete() {
            Some((
                "All caught up",
                "Files an agent edits appear here. Changes made by shell commands are not \
                 captured.",
            ))
        } else {
            None
        };
        return out
            // No pane to draw them, and the last file may just have been accepted.
            .child(Unsent(cx.entity()))
            .children(empty.map(|(title, text)| nothing(title, text, t)))
            .into_any_element();
    }
    out.child(Pane(cx.entity())).into_any_element()
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::time::Duration;

    use arvine_mux::edits::{EditContext, EditStore};
    use arvine_mux::text_diff::diff;
    use tempfile::TempDir;

    use super::*;
    use crate::edit_review::{run, Job};

    #[test]
    fn questions_say_what_happens_to_the_log() {
        let clear = Ask::Clear { pending: 3 };
        let mut state = EditReview::new(true, true);
        let kept = question(&clear, &state).text;
        assert!(kept.starts_with("3 pending file(s)") && kept.contains("moves to History"));
        state.keep_history = false;
        let lost = question(&clear, &state).text;
        assert!(lost.contains("are deleted"), "{lost}");
    }

    pub(super) fn numbered(count: usize, changed: usize) -> String {
        let line = |i| format!("{} {i}\n", if i == changed { "new" } else { "line" });
        (1..=count).map(line).collect()
    }

    /// Sections with one changed line each, in files of the given lengths.
    fn view(key: Key, lengths: &[usize]) -> DiffView {
        let mut view = DiffView {
            key,
            ..DiffView::default()
        };
        let mut first = 0;
        for (i, &count) in lengths.iter().enumerate() {
            let (old, new) = (numbered(count, 0), numbered(count, 20));
            let mut section = Section {
                id: i.to_string(),
                head: view.key == Key::All,
                number: i as u64 + 1,
                diff: Some(Arc::new(Ok(diff(
                    Some(old.as_bytes()),
                    Some(new.as_bytes()),
                )))),
                first,
                ..Section::default()
            };
            lay_out(&mut section, &[]);
            first += section.len();
            view.sections.push(section);
        }
        view
    }

    fn lay_out(section: &mut Section, open: &[usize]) {
        section.open = open.iter().copied().collect();
        section.rows = section.text().unwrap().layout(&section.open);
    }

    #[test]
    fn every_row_finds_its_file() {
        // 40 lines: fold, 3 lines, the change, 3 lines, fold; and the head.
        let view = view(Key::All, &[40, 40]);
        let at = |row| view.at(row).map(|(s, row)| (s.id.as_str(), row));
        assert_eq!(at(0), Some(("0", 0)));
        assert_eq!(at(9), Some(("0", 9)));
        assert_eq!(at(10), Some(("1", 0)));
        assert_eq!(at(19), Some(("1", 9)));
        assert_eq!(at(25), Some(("1", 15)));
        assert!(DiffView::default().at(0).is_none());
    }

    #[test]
    fn scrolling_names_the_file_at_the_top_once() {
        let mut view = view(Key::All, &[40, 40]);
        view.followed = Some("0".into());
        let mut to = |row: f32| {
            let handle = view.scroll.0.borrow().base_handle.clone();
            handle.set_offset(point(px(0.), px(-row * ROW)));
            view.scrolled()
        };
        assert_eq!(to(9.5), None);
        assert_eq!(to(10.), Some("1".into()));
        assert_eq!(to(12.), None);
        assert_eq!(to(9.9), Some("0".into()));
    }

    #[test]
    fn a_place_survives_a_new_layout() {
        let mut view = view(Key::File("0".into()), &[40]);
        // Line 18, half scrolled away.
        let place = view.place(2.5 * ROW).unwrap();
        assert_eq!((place.pair, place.part), (Some(17), ROW / 2.));
        lay_out(&mut view.sections[0], &[0, 1]);
        assert_eq!(view.y_of(&place), Some(17.5 * ROW));

        // Closing again: a line inside a fold gives way to the fold.
        let hidden = view.place(5. * ROW).unwrap();
        lay_out(&mut view.sections[0], &[]);
        assert_eq!(view.y_of(&hidden), Some(0.));

        // Other content keeps the row, as far as there are rows.
        view.sections[0].number = 9;
        assert_eq!(view.y_of(&place), Some(2.5 * ROW));
        view.sections[0].rows.truncate(1);
        assert_eq!(view.y_of(&place), Some(0.5 * ROW));
        view.sections.clear();
        assert_eq!(view.y_of(&place), None);
    }

    #[test]
    fn colours_of_a_replaced_diff_are_dropped() {
        let mut view = view(Key::File("0".into()), &[40]);
        view.coloured("0", 7, Colours::default());
        view.coloured("1", 1, Colours::default());
        assert!(view.sections[0].colours.is_none());
        view.coloured("0", 1, Colours::default());
        assert!(view.sections[0].colours.is_some());
    }

    #[test]
    fn two_views_do_not_affect_each_other() {
        let whole = |count| {
            let (old, new) = (numbered(count, 0), numbered(count, 20));
            Arc::new(Ok(diff(Some(old.as_bytes()), Some(new.as_bytes()))))
        };
        let (mut edits, mut pr) = (view(Key::File("0".into()), &[40]), DiffView::default());
        let (one, closed) = (whole(40), HashSet::new());
        assert_eq!(pr.sync_file("0", 1, None, &closed, false).len(), 0);
        assert_eq!(pr.sync_file("0", 1, Some(&one), &closed, false).len(), 1);
        let to = |view: &mut DiffView, row: f32| {
            let handle = view.scroll.0.borrow().base_handle.clone();
            handle.set_offset(point(px(0.), px(-row * ROW)));
            view.scrolled();
        };
        to(&mut edits, 4.);
        to(&mut pr, 2.);
        pr.coloured("0", 1, Colours::default());
        // Fold 0 of the PR's file opens: the line at the top stays there, and nothing is redone.
        assert!(pr
            .sync_file("0", 1, Some(&one), &[0].into(), false)
            .is_empty());
        assert_eq!((pr.y(), pr.sections[0].rows.len()), (17. * ROW, 24));
        assert_eq!((edits.y(), edits.sections[0].rows.len()), (4. * ROW, 9));
        assert!(pr.sections[0].colours.is_some() && edits.sections[0].colours.is_none());
        // Another file starts at its top, also when the first one comes back.
        pr.sync_file("1", 2, Some(&whole(60)), &closed, false);
        assert_eq!(pr.y(), 0.);
        pr.sync_file("0", 3, Some(&one), &closed, false);
        assert_eq!(pr.y(), 0.);
        assert_eq!(edits.y(), 4. * ROW);
    }

    #[test]
    fn line_ends_are_named_only_where_they_differ() {
        let labels = |old: &str, new: &str| {
            let FileDiff::Text(text) = diff(Some(old.as_bytes()), Some(new.as_bytes())) else {
                panic!("expected text");
            };
            let (old, new, _) = text.pair(0).unwrap();
            end_labels(old, new)
        };
        assert_eq!(labels("a\r\n", "a\n"), Some(("CRLF", "LF")));
        assert_eq!(labels("a\n", "a"), Some(("LF", "no newline")));
        assert_eq!(labels("a\n", "b\n"), None);
        assert_eq!(labels("", "a\n"), None);
    }

    #[test]
    fn a_file_of_a_pull_request_has_the_toggle_and_opens_whole_at_its_change() {
        let file = |count, changed| {
            let (old, new) = (numbered(count, 0), numbered(count, changed));
            Arc::new(Ok(diff(Some(old.as_bytes()), Some(new.as_bytes()))))
        };
        let closed = HashSet::new();
        // Lines, the changed one, and the row the first change is at: the old line.
        for (count, changed, row) in [(5, 3, 2), (60, 1, 0), (60, 40, 39)] {
            let (mut view, diff) = (DiffView::default(), file(count, changed));
            view.sync_file("a", 1, Some(&diff), &closed, false);
            assert_eq!(view.sections[0].toggle(), Some(false), "{count}");
            view.sync_file("a", 1, Some(&diff), &closed, true);
            assert_eq!(view.sections[0].toggle(), Some(true));
            assert_eq!(view.sections[0].whole.len(), count + 1);
            view.scroll_to_change(|id| id == "a");
            assert_eq!(view.y(), row as f32 * ROW, "{count} {changed}");
            view.sync_file("a", 1, Some(&diff), &closed, false);
            assert!(view.sections[0].whole.is_empty());
        }
        // Nothing to switch between without a text diff, or while it loads.
        for diff in [Some(Arc::new(Ok(FileDiff::Binary))), None] {
            let mut view = DiffView::default();
            view.sync_file("a", 1, diff.as_ref(), &closed, true);
            assert_eq!(view.sections[0].toggle(), None);
            view.scroll_to_change(|_| diff.is_some());
            assert_eq!(view.y(), 0.);
        }
    }

    #[test]
    fn only_files_with_text_have_lines() {
        for (content, lines) in [(&b"a\0b"[..], false), (b"a\n", true), (b"", true)] {
            let section = Section {
                diff: Some(Arc::new(Ok(diff(None, Some(content))))),
                ..Section::default()
            };
            assert_eq!(section.has_lines(), lines, "{content:?}");
        }
        let large = Section {
            diff: Some(Arc::new(Ok(FileDiff::TooLarge))),
            ..Section::default()
        };
        assert!(!large.has_lines());
        assert!(Section::default().has_lines());
    }

    /// Ten rows and a half.
    pub(super) const HEIGHT: f32 = 10.5 * ROW;

    /// Review-all of new files "0", "1", ... with the given numbers of lines.
    pub(super) struct All {
        pub(super) dir: TempDir,
        store: EditStore,
        pub(super) review: EditReview,
        pub(super) view: DiffView,
        /// Diffs that are not loaded yet.
        waiting: Vec<Job>,
    }

    impl All {
        pub(super) fn new(lengths: &[usize]) -> Self {
            let new = lengths.iter().map(|&count| (None, numbered(count, 0)));
            Self::edited(&new.collect::<Vec<_>>())
        }

        /// Review-all of files "0", "1", ... as they were before and after the edit.
        pub(super) fn edited(files: &[(Option<String>, String)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(dir.path().join("repo/.git")).unwrap();
            let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(2));
            let context = EditContext {
                agent: "agent".into(),
                workspace: 1,
                pane: 2,
            };
            for (i, (old, new)) in files.iter().enumerate() {
                let path = dir.path().join("repo").join(i.to_string());
                if let Some(old) = old {
                    fs::write(&path, old).unwrap();
                }
                store.begin_edit(&context, &path).unwrap();
                fs::write(&path, new).unwrap();
                store.finish_edit(&context, &path).unwrap();
            }
            let mut all = Self {
                dir,
                store,
                review: EditReview::new(true, true),
                view: DiffView::default(),
                waiting: Vec::new(),
            };
            all.act(Action::Reload);
            all.act(Action::ToggleReviewAll);
            all
        }

        /// Runs the action and its jobs, but leaves the diffs waiting.
        pub(super) fn act(&mut self, action: Action) {
            self.view.before(&action);
            let mut jobs = VecDeque::from(self.review.handle(action));
            while let Some(job) = jobs.pop_front() {
                if matches!(job, Job::Diff { .. }) {
                    self.waiting.push(job);
                } else {
                    jobs.extend(self.review.finish(run(job, &self.store)));
                }
            }
            self.view.sync(&mut self.review);
        }

        pub(super) fn load(&mut self) {
            for job in std::mem::take(&mut self.waiting) {
                self.review.finish(run(job, &self.store));
                self.view.sync(&mut self.review);
            }
        }

        /// As the list does it: the position is cut to the rows, then the height is known.
        pub(super) fn draw(&mut self, height: f32) {
            for _ in 0..2 {
                let max = (self.view.rows() as f32 * ROW - height).max(0.);
                let y = self.view.y().clamp(0., max);
                let handle = self.view.scroll.0.borrow().base_handle.clone();
                handle.set_offset(point(px(0.), px(-y)));
                if !self.view.fit(height) {
                    return;
                }
            }
            panic!("the height did not settle");
        }

        /// Wheels to a row and draws.
        pub(super) fn wheel(&mut self, row: f32) {
            let handle = self.view.scroll.0.borrow().base_handle.clone();
            handle.set_offset(point(px(0.), px(-row * ROW)));
            if let Some(id) = self.view.scrolled() {
                self.review.handle(Action::Select(id));
                self.view.sync(&mut self.review);
            }
            self.draw(HEIGHT);
        }

        fn select(&mut self, path: &str) {
            let file = self.review.pending.iter().find(|f| f.path == path);
            self.act(Action::Select(file.unwrap().item.id.clone()));
            self.draw(HEIGHT);
        }

        pub(super) fn decide(&mut self, act: Act) {
            let id = self.review.selected.clone().unwrap();
            self.act(Action::Act(act, id));
            self.draw(HEIGHT);
        }

        /// The file at the top, which must be the selected one, and the row of it there.
        fn top(&self) -> (&str, f32) {
            let place = self.view.place(self.view.y()).unwrap();
            assert_eq!(self.review.selected.as_ref(), Some(&place.id));
            let section = self.view.sections.iter().find(|s| s.id == place.id);
            (&section.unwrap().path, place.row as f32 + place.part / ROW)
        }
    }

    #[test]
    fn the_file_after_a_decision_is_at_the_top() {
        for act in [Act::Accept, Act::Reject] {
            for (from, next) in [("1", "2"), ("3", "4"), ("4", "3")] {
                let mut all = All::new(&[20, 3, 3, 3, 3]);
                all.load();
                all.select(from);
                assert_eq!(all.top(), (from, 0.));
                all.decide(act);
                assert_eq!(all.top(), (next, 0.), "{act:?} {from}");
                all.load();
                all.draw(HEIGHT);
                assert_eq!(all.top(), (next, 0.), "{act:?} {from}, loaded");
            }
        }
    }

    #[test]
    fn every_file_can_be_decided_down_to_a_short_last_one() {
        let mut all = All::new(&[1, 1, 1]);
        all.load();
        all.draw(HEIGHT);
        for path in ["0", "1", "2"] {
            assert_eq!(all.top(), (path, 0.));
            all.decide(Act::Accept);
        }
        assert!(!all.review.review_all);
        assert_eq!(all.view.rows(), 0);
    }

    #[test]
    fn blank_rows_let_the_last_file_reach_the_top_and_no_further() {
        for (last, blank) in [(1, 9), (8, 2), (10, 0), (30, 0)] {
            let mut all = All::new(&[3, last]);
            all.load();
            let filled = 4 + 1 + last;
            assert_eq!(all.view.rows(), filled);
            all.draw(HEIGHT);
            assert_eq!(all.view.rows(), filled + blank, "{last}");
            all.wheel(1000.);
            let end = (filled + blank) as f32 - HEIGHT / ROW;
            assert!((all.view.y() / ROW - end).abs() < 0.01, "{last}");
            assert_eq!(all.top().0, "1");
        }
        let mut one = view(Key::File("0".into()), &[40]);
        one.fit(100. * ROW);
        assert_eq!(one.rows(), one.sections[0].len());
        one.key = Key::Compare("0".into());
        assert_eq!(one.rows(), one.sections[0].len());
    }

    #[test]
    fn the_selected_file_stays_at_the_top_when_the_height_changes() {
        let mut all = All::new(&[20, 3, 3]);
        all.load();
        // Selected before the first layout.
        all.select("2");
        assert_eq!(all.top(), ("2", 0.));
        for rows in [30.25, 4., 60., 10.5] {
            all.draw(rows * ROW);
            assert_eq!(all.top(), ("2", 0.), "{rows} rows");
        }
        all.wheel(22.5);
        assert_eq!(all.top(), ("1", 1.5));
        all.draw(60. * ROW);
        assert_eq!(all.top(), ("1", 1.5));
    }

    #[test]
    fn diffs_that_load_later_do_not_move_the_selected_file() {
        let mut all = All::new(&[20, 3, 3, 3]);
        all.draw(HEIGHT);
        all.select("2");
        assert_eq!(all.top(), ("2", 0.));
        all.load();
        all.draw(HEIGHT);
        assert_eq!(all.top(), ("2", 0.));
        all.act(Action::Reload);
        all.load();
        all.draw(HEIGHT);
        assert_eq!(all.top(), ("2", 0.));
    }

    #[test]
    fn a_question_title_ends_before_the_text_begins() {
        let mut all = All::new(&[3]);
        all.load();
        fs::write(all.dir.path().join("repo/0"), "newer\n").unwrap();
        all.decide(Act::Accept);
        let conflict = all.review.ask.clone().unwrap();
        assert!(matches!(conflict, Ask::Conflict(_)));
        for ask in [conflict, Ask::Clear { pending: 1 }, Ask::DeleteArchives] {
            let title = question(&ask, &all.review).title;
            assert!(title.ends_with(['.', '?']), "{title}");
        }
    }

    #[test]
    fn each_conflict_question_names_its_reason() {
        let mut all = All::new(&[3]);
        all.load();
        fs::write(all.dir.path().join("repo/0"), "newer\n").unwrap();
        all.decide(Act::Accept);
        let Some(Ask::Conflict(mut target)) = all.review.ask.clone() else {
            panic!("no conflict");
        };
        let changed = "This file has changed.";
        let gone = "no longer matches what this entry recorded. Nothing has been written.";
        let replace = "would replace the current content; a copy of it is kept.";
        for (act, title, rest) in [
            (
                Act::Accept,
                changed,
                "is no longer what was shown. Nothing has been written. Accept would accept the current content, seen or not.".to_string(),
            ),
            (
                Act::Revert,
                changed,
                format!("{gone} {} would leave the current content and make it pending.", Act::Revert.label()),
            ),
            (Act::Reapply, changed, format!("{gone} {} {replace}", Act::Reapply.label())),
            (
                Act::Reject,
                "This file has other changes.",
                "was also changed outside the agent's recorded edits. Nothing has been written. Reject would undo those changes too; a copy of the current content is kept.".to_string(),
            ),
        ] {
            target.act = act;
            let q = question(&Ask::Conflict(target.clone()), &all.review);
            assert_eq!(q.title, title);
            assert_eq!(q.text, format!("{} {rest}", target.name));
        }
    }

    /// Names with a character that reorders or hides text, and an ordinary one, as drawn.
    pub(super) const NAMES: [(&str, &str); 3] = [
        ("bill_\u{202e}fdp.exe", "bill_⟨U+202E⟩fdp.exe"),
        ("src/a\u{200b}b.rs", "src/a⟨U+200B⟩b.rs"),
        ("src/main plan.rs", "src/main plan.rs"),
    ];

    #[test]
    fn questions_and_messages_mark_names_that_hide_or_reorder_text() {
        let mut all = All::new(&[3]);
        all.load();
        fs::write(all.dir.path().join("repo/0"), "newer\n").unwrap();
        all.decide(Act::Accept);
        let Some(Ask::Conflict(mut target)) = all.review.ask.clone() else {
            panic!("no conflict");
        };
        for (name, drawn) in NAMES {
            target.name = name.into();
            let asked = question(&Ask::Conflict(target.clone()), &all.review).text;
            assert!(asked.starts_with(&format!("{drawn} is no ")), "{asked}");
            let said = comparison(&target, "what was shown");
            assert!(said.starts_with(&format!("{drawn}: left")), "{said}");
            all.review.say(format!("Accepted {name}"));
            assert_eq!(status_lines(&all.review), [format!("Accepted {drawn}")]);
            let diff = Arc::new(Err(format!("{name}: refused")));
            let note = Section::single("", "", 1, Some(&diff)).note();
            assert_eq!(note, format!("{drawn}: refused"));
        }
    }
}

#[cfg(test)]
mod selfcheck_whole_on_screen;
