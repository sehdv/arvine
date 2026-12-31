//! Changed files under each pull request of the Overview panel, and the diff peek beside it,
//! which also shows the files of a recent commit.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arvine_mux::git::{pull_request_diff, PullRequestInfo};
use arvine_mux::workspace::Workspace;
use gpui::{
    div, prelude::*, px, turns, Context, MouseButton, MouseMoveEvent, Pixels, Radians,
    SharedString, Transformation, Window,
};

use super::commits::clean_path;
use super::diff_view::{
    parse_unified_diff, pr_color, render_diff_line, DiffLineKind, ParsedDiffLine,
};
use super::icons;
use super::overview::{
    overview_panel_width, overview_visible, rows_shown, OverviewPage, Section, PANEL_BOTTOM_PX,
    PANEL_RIGHT_PX, PANEL_TOP_PX, PR_PREVIEW,
};
use super::ArvineView;
use crate::theme::{Radius, Space};

/// Space between the overview card and the peek.
const PEEK_GAP_PX: f32 = 10.0;
/// Left strip of the card the pointer crosses on its way to the peek.
const CORRIDOR_PX: f32 = 16.0;
const MAX_FILES: usize = 100;
const CHEVRON_PX: f32 = 10.0;
const PR_ICON_PX: f32 = 12.0;

/// Where a pull request's title starts in its header row; its file rows and
/// notes are padded to it.
fn title_start() -> Pixels {
    Space::xs() + px(CHEVRON_PX) + Space::xs() + px(PR_ICON_PX) + Space::xs()
}
const MAX_PEEK_LINES: usize = 500;
const MAX_LINE_BYTES: usize = 4000;
/// `gh pr diff` processes at once; the rest wait for a later render.
const MAX_FETCHES: usize = 3;
/// How long the pointer must stay elsewhere before an open peek switches or closes.
const HOVER_INTENT: Duration = Duration::from_millis(200);

pub(super) struct FileDiff {
    path: String,
    added: usize,
    removed: usize,
    lines: Vec<ParsedDiffLine>,
}

pub(super) fn split_files(raw: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    for s in parse_unified_diff(raw) {
        let count = |kind| s.lines.iter().filter(|l| l.kind == kind).count();
        let (added, removed) = (count(DiffLineKind::Added), count(DiffLineKind::Removed));
        // A type change is two adjacent sections of one path: one row shows both.
        match files.last_mut().filter(|f| f.path == s.path) {
            Some(file) => {
                file.added += added;
                file.removed += removed;
                file.lines.extend(s.lines);
            }
            None => files.push(FileDiff {
                path: s.path,
                added,
                removed,
                lines: s.lines,
            }),
        }
    }
    files
}

/// Repository directory, PR number, head commit.
type Key = (PathBuf, u64, String);
/// PR number and file path.
type FileId = (u64, String);

// A commit's file shares the type, so one peek serves both lists: number 0 is no pull
// request, and no path holds NUL.
const COMMIT: u64 = 0;

fn commit_file(id: &str, path: &str) -> FileId {
    (COMMIT, format!("{id}\0{path}"))
}

/// The commit id and path, if this names a commit's file.
fn as_commit((number, name): &FileId) -> Option<(&str, &str)> {
    name.split_once('\0').filter(|_| *number == COMMIT)
}

enum Entry {
    Loading,
    Ready(Arc<Vec<FileDiff>>),
    Failed(String),
}

/// In memory only.
#[derive(Default)]
pub(super) struct PrDiffs {
    cache: HashMap<Key, Entry>,
    /// Dropdowns are open unless closed here.
    collapsed: HashSet<(PathBuf, u64)>,
    peek: Option<FileId>,
    /// What the peek turns into once the hover-intent delay of timer `timer` ends.
    pending: Option<Option<FileId>>,
    timer: u64,
    /// Fetches still running, including those whose entry was dropped.
    running: usize,
    /// File row under the pointer, handed from the row's mouse move to the card's.
    over_row: Option<FileId>,
}

impl PrDiffs {
    /// Forgets closed PRs, old heads and other repositories, and any peek or pending switch
    /// whose file is not in a loaded diff of what is left.
    fn retain(&mut self, repo: &Path, prs: &[PullRequestInfo]) {
        self.cache.retain(|(r, number, head), _| {
            r == repo
                && prs
                    .iter()
                    .any(|p| p.number == *number && p.head_oid == *head)
        });
        self.drop_targets(|d, id| as_commit(id).is_none() && !d.loaded(id));
    }

    /// The same for commit files; `shows` says whether the row of one is still there.
    fn retain_commits(&mut self, shows: impl Fn(&str, &str) -> bool) {
        self.drop_targets(|_, id| as_commit(id).is_some_and(|(id, path)| !shows(id, path)));
    }

    fn drop_targets(&mut self, gone: impl Fn(&Self, &FileId) -> bool) {
        if self.peek.as_ref().is_some_and(|id| gone(self, id)) {
            self.close_peek();
        }
        let stale = matches!(&self.pending, Some(Some(id)) if gone(self, id));
        if stale {
            self.pending = None;
        }
    }

    pub(super) fn over_commit_file(&mut self, id: &str, path: &str) {
        self.over_row = Some(commit_file(id, path));
    }

    pub(super) fn peeks_commit_file(&self, id: &str, path: &str) -> bool {
        self.peek.as_ref().and_then(as_commit) == Some((id, path))
    }

    /// Only meaningful right after `retain`, when the cache holds one repository's current heads.
    fn loaded(&self, (number, path): &FileId) -> bool {
        self.cache.iter().any(|((_, n, _), entry)| {
            n == number
                && matches!(entry, Entry::Ready(files) if files.iter().any(|f| f.path == *path))
        })
    }

    /// Marks the open, not yet cached ones as loading and returns them for fetching.
    fn claim(&mut self, repo: &Path, shown: &[PullRequestInfo]) -> Vec<Key> {
        let mut wanted = Vec::new();
        for pr in shown {
            if self.running >= MAX_FETCHES {
                break;
            }
            let key = (repo.to_path_buf(), pr.number, pr.head_oid.clone());
            if !self.collapsed.contains(&(key.0.clone(), pr.number))
                && !self.cache.contains_key(&key)
            {
                self.cache.insert(key.clone(), Entry::Loading);
                wanted.push(key);
                self.running += 1;
            }
        }
        wanted
    }

    /// A result for an entry dropped meanwhile is ignored.
    fn finish(&mut self, key: &Key, result: Result<Vec<FileDiff>, String>) {
        self.running = self.running.saturating_sub(1);
        if let Some(entry) = self.cache.get_mut(key) {
            *entry = match result {
                Ok(files) => Entry::Ready(Arc::new(files)),
                Err(err) => Entry::Failed(err),
            };
        }
    }

    /// Failures stay until the next git refresh, so an error never loops.
    pub(super) fn retry_failed(&mut self) -> bool {
        let before = self.cache.len();
        self.cache.retain(|_, e| !matches!(e, Entry::Failed(_)));
        self.cache.len() != before
    }

    pub(super) fn close_peek(&mut self) -> bool {
        self.pending = None;
        self.peek.take().is_some()
    }

    pub(super) fn peek_open(&self) -> bool {
        self.peek.is_some()
    }

    /// Outside the card and the peek, only the gap between them keeps the peek.
    fn outside_target(&self, from_right: Option<f32>) -> Option<FileId> {
        let edge = PANEL_RIGHT_PX + overview_panel_width(OverviewPage::Home);
        let in_gap =
            from_right.is_some_and(|d| (edge - 1.0..=edge + PEEK_GAP_PX + 1.0).contains(&d));
        peek_after_move(self.peek.clone(), None, in_gap)
    }

    /// Opens at once; switching or closing waits. Returns the timer to start, if any.
    fn aim(&mut self, target: Option<FileId>) -> Option<u64> {
        if self.peek.is_none() || self.peek == target {
            self.peek = target;
            self.pending = None;
        } else if self.pending.as_ref() != Some(&target) {
            self.pending = Some(target);
            self.timer += 1;
            return Some(self.timer);
        }
        None
    }

    /// The delay of `timer` ended; true when the peek changed.
    fn settle(&mut self, timer: u64) -> bool {
        if timer != self.timer {
            return false;
        }
        let Some(next) = self.pending.take() else {
            return false;
        };
        self.peek = next;
        true
    }
}

/// A hovered file wins; otherwise the peek stays only on the way to it.
fn peek_after_move(open: Option<FileId>, row: Option<FileId>, on_way: bool) -> Option<FileId> {
    row.or(open.filter(|_| on_way))
}

/// Twice the card's width, or what is left of a narrow window.
pub(super) fn peek_width(viewport_w: f32) -> f32 {
    let card = overview_panel_width(OverviewPage::Home);
    (viewport_w - PANEL_RIGHT_PX - card - 2.0 * PEEK_GAP_PX).clamp(0.0, 2.0 * card)
}

/// How much further left the pointer may go while the peek is open.
pub(super) fn peek_reach(viewport_w: f32) -> f32 {
    PEEK_GAP_PX + peek_width(viewport_w)
}

/// What the peek leaves out of these lines, if anything.
fn cut_note(lines: &[ParsedDiffLine]) -> Option<String> {
    let mut cuts = Vec::new();
    if lines.len() > MAX_PEEK_LINES {
        cuts.push(format!("first {MAX_PEEK_LINES} of {} lines", lines.len()));
    }
    let mut shown = lines.iter().take(MAX_PEEK_LINES);
    if shown.any(|l| l.text.len() > MAX_LINE_BYTES) {
        cuts.push(format!("long lines at {MAX_LINE_BYTES} bytes"));
    }
    (!cuts.is_empty()).then(|| format!("Cut: {}", cuts.join(", ")))
}

/// The start of a line, at most `MAX_LINE_BYTES` and never inside a character.
fn cap_line(text: &str) -> &str {
    let mut end = text.len().min(MAX_LINE_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn more_files(total: usize) -> Option<String> {
    (total > MAX_FILES).then(|| format!("{} more files not shown", total - MAX_FILES))
}

/// The right-pointing chevron, turned a quarter to point down while open.
fn chevron_angle(open: bool) -> Radians {
    turns(if open { 0.25 } else { 0.0 })
}

/// The diff of one file of a commit, or one line saying why there is none.
fn commit_lines<'a>(
    patch: &'a Result<Vec<FileDiff>, String>,
    path: &str,
) -> Cow<'a, [ParsedDiffLine]> {
    let why = match patch {
        Err(why) => one_line(why),
        Ok(files) => {
            // Two names that are not UTF-8 can read the same, so neither is matched.
            let exact = !path.contains(char::REPLACEMENT_CHARACTER);
            match files.iter().find(|file| exact && file.path == path) {
                Some(file) => return Cow::Borrowed(&file.lines),
                None => "No diff could be matched to this file".to_string(),
            }
        }
    };
    Cow::Owned(vec![ParsedDiffLine {
        kind: DiffLineKind::Meta,
        old_line: None,
        new_line: None,
        text: why,
    }])
}

/// Diff paths and `gh` messages are untrusted: keep them on one line.
fn one_line(text: &str) -> String {
    text.replace(|c: char| c.is_control(), " ")
}

impl ArvineView {
    /// Called from render: fetches what is on screen and drops what is stale.
    pub(super) fn sync_pr_diffs(&mut self, ws: Option<&Workspace>, cx: &mut Context<Self>) {
        let visible = overview_visible(self.overview_mode, self.overview_hover)
            && self.overview_page == OverviewPage::Home;
        if !visible {
            self.pr_diffs.close_peek();
        }
        let Some(ws) = ws else {
            self.pr_diffs.close_peek();
            return;
        };
        self.pr_diffs.retain(&ws.cwd, &ws.prs);
        let commits = &self.commits;
        let expanded = self.overview_expanded.contains(&Section::Commits);
        self.pr_diffs.retain_commits(|id, path| {
            commits.shows_file((ws.id, ws.cwd.as_path()), expanded, id, path)
        });
        if !visible {
            return;
        }
        let limit = rows_shown(PR_PREVIEW, self.overview_expanded.contains(&Section::Prs));
        let shown = &ws.prs[..ws.prs.len().min(limit)];
        for key in self.pr_diffs.claim(&ws.cwd, shown) {
            let job = key.clone();
            let task = cx
                .background_executor()
                .spawn(async move { pull_request_diff(&job.0, job.1).map(|d| split_files(&d)) });
            cx.spawn(async move |view, cx| {
                let result = task.await;
                let _ = view.update(cx, |this, cx| {
                    this.pr_diffs.finish(&key, result);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn aim_peek(&mut self, target: Option<FileId>, cx: &mut Context<Self>) {
        let was_open = self.pr_diffs.peek_open();
        if let Some(timer) = self.pr_diffs.aim(target) {
            let delay = cx.background_executor().timer(HOVER_INTENT);
            cx.spawn(async move |view, cx| {
                delay.await;
                let _ = view.update(cx, |this, cx| {
                    if this.pr_diffs.settle(timer) {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if was_open != self.pr_diffs.peek_open() {
            cx.notify();
        }
    }

    pub(super) fn peek_outside_move(&mut self, from_right: Option<f32>, cx: &mut Context<Self>) {
        let target = self.pr_diffs.outside_target(from_right);
        self.aim_peek(target, cx);
    }

    pub(super) fn peek_card_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let left = f32::from(window.viewport_size().width)
            - PANEL_RIGHT_PX
            - overview_panel_width(OverviewPage::Home);
        let on_way = f32::from(ev.position.x) - left <= CORRIDOR_PX;
        let row = self.pr_diffs.over_row.take();
        let next = peek_after_move(self.pr_diffs.peek.clone(), row, on_way);
        self.aim_peek(next, cx);
    }

    pub(super) fn render_pr_rows(
        &self,
        ws: Option<&Workspace>,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let t = self.theme;
        let Some(ws) = ws else { return Vec::new() };
        let mut rows = Vec::new();
        for (i, pr) in ws
            .prs
            .iter()
            .take(rows_shown(PR_PREVIEW, expanded))
            .enumerate()
        {
            let url = pr.url.clone();
            let toggle = (ws.cwd.clone(), pr.number);
            let open = !self.pr_diffs.collapsed.contains(&toggle);
            let header = div()
                .id(("ov-pr-item", i))
                .px(Space::xs())
                .py(px(3.))
                .rounded(Radius::sm())
                .flex()
                .flex_row()
                .items_center()
                .gap(Space::xs())
                .cursor_pointer()
                .hover(|s| s.bg(t.bg_card_active()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        if !this.pr_diffs.collapsed.remove(&toggle) {
                            this.pr_diffs.collapsed.insert(toggle.clone());
                        }
                        cx.notify();
                    }),
                )
                .child(
                    icons::icon(icons::CHEVRON_RIGHT, CHEVRON_PX, t.icon())
                        .with_transformation(Transformation::rotate(chevron_angle(open))),
                )
                .child(icons::icon(
                    icons::PULL_REQUEST,
                    PR_ICON_PX,
                    pr_color(t, pr.checks_state),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_color(t.text_primary())
                        .child(format!("#{} {}", pr.number, pr.title)),
                )
                .child(
                    div()
                        .id(("ov-pr-open", i))
                        .p(px(2.))
                        .rounded(Radius::sm())
                        .hover(|s| s.bg(t.bg_base()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(valid) = crate::opener::validate_http_url(&url) {
                                    cx.open_url(valid);
                                }
                            }),
                        )
                        .child(icons::icon(icons::EXTERNAL, 12., t.icon())),
                );
            rows.push(header.into_any_element());
            if !open {
                continue;
            }
            let note = |text: String| {
                div()
                    .pl(title_start())
                    .py(px(3.))
                    .truncate()
                    .text_color(t.text_muted())
                    .child(text)
                    .into_any_element()
            };
            let key = (ws.cwd.clone(), pr.number, pr.head_oid.clone());
            match self.pr_diffs.cache.get(&key) {
                None | Some(Entry::Loading) => rows.push(note("Loading diff...".into())),
                Some(Entry::Failed(err)) => rows.push(note(one_line(err))),
                Some(Entry::Ready(files)) => {
                    for (n, file) in files.iter().take(MAX_FILES).enumerate() {
                        rows.push(self.render_pr_file(pr.number, n, file, cx));
                    }
                    rows.extend(more_files(files.len()).map(note));
                }
            }
        }
        rows
    }

    fn render_pr_file(
        &self,
        number: u64,
        n: usize,
        file: &FileDiff,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let id: FileId = (number, file.path.clone());
        let active = self.pr_diffs.peek.as_ref() == Some(&id);
        let path = one_line(&file.path);
        div()
            .id(SharedString::from(format!("ov-pr-file-{number}-{n}")))
            .pl(title_start())
            .pr(Space::xs())
            .py(px(2.))
            .rounded(Radius::sm())
            .flex()
            .flex_row()
            .items_center()
            .gap(Space::xs())
            .when(active, |el| el.bg(t.bg_card_active()))
            .hover(|s| s.bg(t.bg_card_active()))
            .on_mouse_move(cx.listener(move |this, _, _, _| {
                this.pr_diffs.over_row = Some(id.clone());
            }))
            .child(icons::file_icon(t, &file.path))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .font_family("Consolas")
                    .text_color(t.text_primary())
                    .child(path),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .gap(px(4.))
                    .font_family("Consolas")
                    .child(
                        div()
                            .text_color(t.diff_add())
                            .child(format!("+{}", file.added)),
                    )
                    .child(
                        div()
                            .text_color(t.diff_del())
                            .child(format!("-{}", file.removed)),
                    ),
            )
            .into_any_element()
    }

    /// Read-only diff of the hovered file, left of the card.
    pub(super) fn render_pr_peek(
        &self,
        ws: Option<&Workspace>,
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let ws = ws?;
        let peek = self.pr_diffs.peek.as_ref()?;
        if let Some((id, path)) = as_commit(peek) {
            let lines = commit_lines(self.commits.patch_of(id)?, path);
            let scroll = format!("pr-peek-{id}-{path}");
            return Some(self.peek_frame(scroll, clean_path(path), &lines, viewport_w, cx));
        }
        let (number, path) = peek;
        let pr = ws.prs.iter().find(|p| p.number == *number)?;
        let key = (ws.cwd.clone(), *number, pr.head_oid.clone());
        let Some(Entry::Ready(files)) = self.pr_diffs.cache.get(&key) else {
            return None;
        };
        let file = files.iter().find(|f| f.path == *path)?;
        let scroll = format!("pr-peek-{number}-{path}");
        Some(self.peek_frame(scroll, one_line(path), &file.lines, viewport_w, cx))
    }

    fn peek_frame(
        &self,
        scroll: String,
        title: String,
        all: &[ParsedDiffLine],
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let width = peek_width(viewport_w);
        let lines: Vec<ParsedDiffLine> = all
            .iter()
            .take(MAX_PEEK_LINES)
            .map(|l| ParsedDiffLine {
                text: cap_line(&l.text).to_string(),
                ..l.clone()
            })
            .collect();
        let card = overview_panel_width(OverviewPage::Home);
        div()
            .id("pr-peek")
            .occlude()
            .absolute()
            .top(px(PANEL_TOP_PX))
            .right(px(PANEL_RIGHT_PX + card + PEEK_GAP_PX))
            .bottom(px(PANEL_BOTTOM_PX))
            .w(px(width))
            .rounded(Radius::lg())
            .bg(t.bg_floating())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_xs()
            // The pointer arrived: nothing it crossed on the way counts.
            .on_mouse_move(cx.listener(|this, _, _, _| this.pr_diffs.pending = None))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(Space::md())
                    .py(Space::sm())
                    .border_b_1()
                    .border_color(t.border())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(t.text_primary())
                    .child(title),
            )
            .child(
                div()
                    .id(SharedString::from(scroll))
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .children(lines.into_iter().map(|l| render_diff_line(t, l, true))),
            )
            .children(cut_note(all).map(|note| {
                div()
                    .px(Space::md())
                    .py(Space::xs())
                    .border_t_1()
                    .border_color(t.border())
                    .text_color(t.text_muted())
                    .child(note)
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod selfcheck_commit_peek;

#[cfg(test)]
mod tests {
    use super::super::overview::hover_after_move;
    use super::*;

    #[test]
    fn title_start_follows_the_header_icons_and_gaps() {
        assert_eq!(title_start(), px(34.));
        let gaps = Space::xs() + Space::xs() + Space::xs();
        assert_eq!(title_start(), gaps + px(CHEVRON_PX + PR_ICON_PX));
    }

    #[test]
    fn files_start_where_the_pull_request_title_starts() {
        // Both the file rows and the note lines are padded by it.
        let source = include_str!("pr_diffs.rs").split("mod tests").next();
        assert_eq!(
            source.map(|s| s.matches(".pl(title_start())").count()),
            Some(2)
        );
    }

    const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n\
        @@ -1,2 +1,3 @@\n keep\n-old\n+new\n+more\n\
        diff --git a/b.md b/b.md\n--- a/b.md\n+++ b/b.md\n@@ -1 +0,0 @@\n-gone\n";

    fn pr(number: u64, head: &str) -> PullRequestInfo {
        PullRequestInfo {
            number,
            title: String::new(),
            state: "OPEN".into(),
            url: String::new(),
            head_ref: String::new(),
            head_oid: head.into(),
            is_draft: false,
            changed_files: None,
            review_decision: None,
            checks_state: Default::default(),
        }
    }

    #[test]
    fn splits_a_pr_diff_into_files_with_counts() {
        let got: Vec<_> = split_files(DIFF)
            .into_iter()
            .map(|f| (f.path, f.added, f.removed))
            .collect();
        assert_eq!(got, [("src/a.rs".into(), 2, 1), ("b.md".to_string(), 0, 1)]);
    }

    #[test]
    fn a_type_change_is_one_row_with_both_diffs() {
        let files = split_files(
            "diff --git a/x b/x\ndeleted file mode 100644\n@@ -1 +0,0 @@\n-old\n\
             diff --git a/x b/x\nnew file mode 120000\n@@ -0,0 +1 @@\n+target\n",
        );
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].added, files[0].removed), (1, 1));
        let text: Vec<_> = files[0].lines.iter().map(|l| l.text.as_str()).collect();
        assert!(
            text.contains(&"-old") && text.contains(&"+target"),
            "{text:?}"
        );
    }

    #[test]
    fn cache_is_keyed_by_repo_number_and_head() {
        let (repo, other) = (Path::new("one"), Path::new("two"));
        let mut d = PrDiffs::default();
        d.collapsed.insert((repo.into(), 2));
        let open = [pr(1, "a"), pr(2, "b")];
        let first = d.claim(repo, &open);
        assert_eq!(first, [(repo.into(), 1, "a".to_string())]);
        assert!(d.claim(repo, &open).is_empty(), "fetched twice");

        d.finish(&first[0], Err("boom".into()));
        assert!(d.claim(repo, &open).is_empty(), "refetched after an error");
        d.retry_failed();
        assert_eq!(d.claim(repo, &open), first);

        d.retain(repo, &[pr(1, "new head")]);
        assert!(d.cache.is_empty());
        d.finish(&first[0], Ok(Vec::new()));
        assert!(d.cache.is_empty(), "a late result came back");

        d.claim(repo, &open);
        d.retain(other, &open);
        assert!(d.cache.is_empty());
    }

    #[test]
    fn peek_follows_the_pointer() {
        let a: Option<FileId> = Some((1, "a".into()));
        let b: Option<FileId> = Some((1, "b".into()));
        assert_eq!(peek_after_move(None, a.clone(), false), a);
        assert_eq!(peek_after_move(a.clone(), b.clone(), false), b);
        assert_eq!(peek_after_move(a.clone(), None, true), a);
        assert_eq!(peek_after_move(a.clone(), None, false), None);
        assert_eq!(peek_after_move(None, None, true), None);

        let edge = PANEL_RIGHT_PX + overview_panel_width(OverviewPage::Home);
        let d = PrDiffs {
            peek: a.clone(),
            ..Default::default()
        };
        assert_eq!(d.outside_target(Some(edge + PEEK_GAP_PX / 2.0)), a);
        assert_eq!(d.outside_target(Some(edge + 200.0)), None);
    }

    #[test]
    fn peek_ignores_what_the_pointer_only_crosses() {
        let a: Option<FileId> = Some((1, "a".into()));
        let b: Option<FileId> = Some((1, "b".into()));
        let mut d = PrDiffs::default();
        assert_eq!(d.aim(a.clone()), None);
        assert_eq!(d.peek, a, "opening waits for nothing");

        let crossed = d.aim(b.clone()).expect("delayed switch");
        assert_eq!(d.aim(b.clone()), None, "same target restarted the delay");
        assert_eq!(d.peek, a);
        d.aim(a.clone());
        assert!(
            !d.settle(crossed) && d.peek == a,
            "switched after coming back"
        );

        let stale = d.aim(b.clone()).expect("delayed switch");
        let close = d.aim(None).expect("delayed close");
        assert!(!d.settle(stale) && d.peek == a);
        assert!(d.settle(close) && !d.peek_open());

        d.aim(a.clone());
        let esc = d.aim(b).expect("delayed switch");
        d.close_peek();
        assert!(!d.settle(esc) && !d.peek_open(), "reopened after Esc");
    }

    #[test]
    fn fetches_three_at_a_time() {
        let repo = Path::new("one");
        let mut d = PrDiffs::default();
        let prs: Vec<_> = (1..=5).map(|n| pr(n, "a")).collect();
        let first = d.claim(repo, &prs);
        assert_eq!(first.len(), MAX_FETCHES);
        assert!(d.claim(repo, &prs).is_empty());

        d.retain(repo, &[]);
        assert!(d.claim(repo, &prs).is_empty(), "dropped entries still run");
        d.finish(&first[0], Ok(Vec::new()));
        assert_eq!(d.claim(repo, &prs).len(), 1);
    }

    #[test]
    fn hover_reach_covers_the_whole_peek() {
        let card = overview_panel_width(OverviewPage::Home);
        for vp in [700.0, 900.0, 1400.0] {
            let left_edge = PANEL_RIGHT_PX + card + PEEK_GAP_PX + peek_width(vp);
            let reach = card + 20.0 + peek_reach(vp);
            let mut pinned = false;
            assert!(hover_after_move(true, &mut pinned, Some(left_edge), reach));
            assert!(!hover_after_move(
                true,
                &mut pinned,
                Some(left_edge + 20.0),
                reach
            ));
        }
    }

    #[test]
    fn open_dropdown_chevron_points_down() {
        assert_eq!(chevron_angle(false).0, 0.0);
        assert!((chevron_angle(true).0 - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }

    #[test]
    fn cuts_are_announced() {
        let line = |text: String| ParsedDiffLine {
            kind: DiffLineKind::Context,
            old_line: None,
            new_line: None,
            text,
        };
        let fits = vec![line("x".repeat(MAX_LINE_BYTES)); MAX_PEEK_LINES];
        assert_eq!(cut_note(&fits), None);
        let mut long = fits.clone();
        long.push(line(String::new()));
        assert_eq!(
            cut_note(&long).as_deref(),
            Some("Cut: first 500 of 501 lines")
        );
        long = vec![line("x".repeat(MAX_LINE_BYTES + 1))];
        assert_eq!(
            cut_note(&long).as_deref(),
            Some("Cut: long lines at 4000 bytes")
        );
        assert_eq!(cap_line("short"), "short");
        let wide = "é".repeat(MAX_LINE_BYTES);
        assert_eq!(cap_line(&wide).len(), MAX_LINE_BYTES);
        let odd = format!("x{wide}");
        assert_eq!(cap_line(&odd).len(), MAX_LINE_BYTES - 1);
        assert_eq!(more_files(MAX_FILES), None);
        assert_eq!(
            more_files(MAX_FILES + 2).as_deref(),
            Some("2 more files not shown")
        );
    }

    #[test]
    fn peek_stays_inside_the_window() {
        let card = overview_panel_width(OverviewPage::Home);
        assert_eq!(peek_width(1400.0), 2.0 * card);
        for vp in [200.0, 500.0, 660.0, 900.0] {
            let w = peek_width(vp);
            assert!(w <= 2.0 * card && (w == 0.0 || PANEL_RIGHT_PX + card + PEEK_GAP_PX + w <= vp));
        }
    }

    /// A peek nobody can see still swallows Esc and widens the hover area.
    #[test]
    fn peek_does_not_follow_into_another_repository() {
        let (repo, other) = (Path::new("one"), Path::new("two"));
        let mut d = PrDiffs::default();
        let keys = d.claim(repo, &[pr(1, "a")]);
        d.finish(&keys[0], Ok(split_files(DIFF)));
        d.aim(Some((1, "b.md".into())));
        d.retain(repo, &[pr(1, "a")]);
        assert!(d.peek_open());
        d.retain(other, &[pr(1, "z")]);
        assert!(!d.peek_open(), "peek of repo one is open in repo two");
    }

    #[test]
    fn peek_never_outlives_the_file_it_shows() {
        let (repo, other) = (Path::new("one"), Path::new("two"));
        let shown = || {
            let mut d = PrDiffs::default();
            let keys = d.claim(repo, &[pr(1, "a")]);
            d.finish(&keys[0], Ok(split_files(DIFF)));
            d.aim(Some((1, "b.md".into())));
            d.retain(repo, &[pr(1, "a")]);
            assert!(d.peek_open(), "same diff keeps the peek");
            d
        };
        let mut bad = Vec::new();

        let only_a = DIFF.split("diff --git a/b.md").next().expect("first file");
        let results = [
            ("file left the pull request", Ok(split_files(only_a))),
            ("new head failed to load", Err("boom".to_string())),
        ];
        for (name, result) in results {
            let mut d = shown();
            let new = [pr(1, "b")];
            d.retain(repo, &new);
            let keys = d.claim(repo, &new);
            d.finish(&keys[0], result);
            d.retain(repo, &new);
            if d.peek_open() {
                bad.push(name);
            }
        }

        // A switch still waiting for its delay must not bring a peek back either.
        for (name, dir, prs) in [
            ("pending, repository changed", other, vec![pr(1, "z")]),
            ("pending, pull request closed", repo, vec![]),
        ] {
            let mut d = shown();
            let timer = d.aim(Some((1, "src/a.rs".into()))).expect("delayed");
            d.retain(dir, &prs);
            d.settle(timer);
            if d.peek_open() {
                bad.push(name);
            }
        }
        assert!(bad.is_empty(), "peek open with nothing to show: {bad:?}");
    }

    /// Rows whose hover shows the diff of an earlier row. Git reports a type change (file to
    /// symlink or submodule) as two sections with one path: either they are merged, or the
    /// peek is not looked up by path alone.
    fn misled_rows(diff: &str) -> Vec<String> {
        let files = split_files(diff);
        assert!(!files.is_empty(), "no files in {diff:?}");
        let prod = include_str!("pr_diffs.rs")
            .split("#[cfg(test)]")
            .next()
            .expect("production part");
        let by_path_alone = prod.contains("find(|f| f.path == *path)")
            && prod.contains("type FileId = (u64, String);");
        files
            .iter()
            .enumerate()
            .filter(|(n, f)| {
                by_path_alone && files.iter().position(|g| g.path == f.path) != Some(*n)
            })
            .map(|(n, f)| format!("row {n} of {}", f.path))
            .collect()
    }

    #[test]
    fn file_replaced_by_a_symlink_peeks_at_its_own_diff() {
        let bad = misled_rows(
            "diff --git a/CLAUDE.md b/CLAUDE.md\ndeleted file mode 100644\n\
             index 814f4a4..0000000\n--- a/CLAUDE.md\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-one\n-two\n\
             diff --git a/CLAUDE.md b/CLAUDE.md\nnew file mode 120000\nindex 0000000..47dc3e3\n\
             --- /dev/null\n+++ b/CLAUDE.md\n@@ -0,0 +1 @@\n+AGENTS.md\n",
        );
        assert!(bad.is_empty(), "hover shows another row's diff: {bad:?}");
    }

    #[test]
    fn every_type_change_git_reports_peeks_at_its_own_diff() {
        let dir = tempfile::tempdir().expect("tempdir");
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .output()
                .expect("run git");
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "git {args:?}: {err}");
            String::from_utf8_lossy(&out.stdout).trim_end().to_string()
        };
        git(&["init", "-q"]);
        std::fs::write(dir.path().join("file"), "one\ntwo\n").expect("write");
        let blob = git(&["hash-object", "-w", "file"]);
        let commit = "1".repeat(40);
        let tree = |mode: &str| {
            let id = if mode == "160000" { &commit } else { &blob };
            let entry = format!("{mode},{id},dir/item");
            git(&["update-index", "--add", "--cacheinfo", &entry]);
            git(&["write-tree", "--missing-ok"])
        };
        let trees = ["100644", "120000", "160000"].map(|mode| (mode, tree(mode)));
        let mut bad = Vec::new();
        for (old, from) in &trees {
            for (new, to) in trees.iter().filter(|(new, _)| new != old) {
                let diff = git(&["diff", "--no-color", "--no-ext-diff", from, to]);
                let rows = misled_rows(&diff);
                bad.extend(rows.iter().map(|row| format!("{old} to {new}: {row}")));
            }
        }
        assert!(bad.is_empty(), "hover shows another row's diff: {bad:#?}");
    }
}
