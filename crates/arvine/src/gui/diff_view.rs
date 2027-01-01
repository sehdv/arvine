//! Revamped Git Diff drawer: interactive changed-file filter, ratio bar, and line-numbered hunks.

use super::icons;
#[path = "reviewed.rs"]
pub mod reviewed;

use reviewed::Reviewed;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::wiring::{changed_lines, peek_tip};
use arvine_mux::git::{repo_toplevel, CheckState, GitSummary};
use arvine_mux::workspace::Workspace;
use gpui::{div, prelude::*, px, Context, Div, MouseButton, Stateful};

use super::tooltips::tip;
use super::ArvineView;
use crate::theme::{Radius, Space, Theme};

/// What an empty list says when its listing failed; the whole reason is in the tooltip.
pub(super) fn load_error(t: Theme, id: &'static str, why: &str) -> Stateful<Div> {
    let first = why.lines().next().unwrap_or_default().to_string();
    div()
        .id(id)
        .min_w(px(0.))
        .text_color(t.text_muted())
        .tooltip(tip(t, why.to_string()))
        .child("Pull requests could not be loaded")
        .child(div().truncate().child(first))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DiffTab {
    #[default]
    Changes,
    PullRequests,
}

/// Content width in px used for calculating the diff summary bar.
const DIFF_DRAWER_W_PX: f32 = 460.0;
const MAX_RENDERED_LINES: usize = 500;

/// The line limit last raised by a click, for one folder and selected file.
struct RaisedLimit {
    cwd: Option<PathBuf>,
    file: Option<String>,
    limit: usize,
}

impl gpui::Global for RaisedLimit {}

/// How many diff lines to draw for this folder and selected file.
fn limit_for(kept: Option<&RaisedLimit>, cwd: Option<&Path>, file: Option<&str>) -> usize {
    kept.filter(|k| k.cwd.as_deref() == cwd && k.file.as_deref() == file)
        .map_or(MAX_RENDERED_LINES, |k| k.limit)
}

/// The first `limit` lines of the sections, and how many lines are left out.
fn take_lines(sections: Vec<FileDiffSection>, limit: usize) -> (Vec<FileDiffSection>, usize) {
    let mut budget = limit;
    let mut left_out = 0;
    let mut shown = Vec::new();
    for mut section in sections {
        if budget == 0 {
            left_out += section.lines.len();
            continue;
        }
        let take = section.lines.len().min(budget);
        left_out += section.lines.len() - take;
        budget -= take;
        section.lines.truncate(take);
        shown.push(section);
    }
    (shown, left_out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Added,
    Removed,
    HunkHeader,
    Meta,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiffSection {
    pub path: String,
    pub lines: Vec<ParsedDiffLine>,
}

fn parse_hunk_starts(header: &str) -> Option<(u32, u32)> {
    let rest = header.strip_prefix("@@ -")?;
    let (old_part, after_old) = rest.split_once(" +")?;
    let (new_part, _) = after_old.split_once(" @@")?;
    let old_start = old_part.split(',').next()?.parse::<u32>().ok()?;
    let new_start = new_part.split(',').next()?.parse::<u32>().ok()?;
    Some((old_start, new_start))
}

/// Undo git's C-style quoting of a path holding quotes, backslashes or control characters.
pub(super) fn unquote(path: &str) -> String {
    let Some(inner) = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')) else {
        return path.to_string();
    };
    let mut out = Vec::new();
    let mut bytes = inner.bytes();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        match bytes.next() {
            Some(b'a') => out.push(7),
            Some(b'b') => out.push(8),
            Some(b't') => out.push(b'\t'),
            Some(b'n') => out.push(b'\n'),
            Some(b'v') => out.push(11),
            Some(b'f') => out.push(12),
            Some(b'r') => out.push(b'\r'),
            Some(high @ b'0'..=b'3') => {
                let low = bytes.by_ref().take(2);
                out.push(low.fold(high - b'0', |n, d| n * 8 + d.wrapping_sub(b'0')));
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_git_header_path(line: &str) -> Option<String> {
    let rest = line.strip_prefix("diff --git ")?;
    if let Some(at) = rest.rfind(" \"b/") {
        let b = unquote(&rest[at + 1..]);
        return b.strip_prefix("b/").map(str::to_string);
    }
    // Both sides name the same file (`a/P b/P`), so split by length: P may itself hold " b/".
    let n = rest.len().saturating_sub(5) / 2;
    if let Some(path) = rest.get(2..2 + n) {
        if rest.get(2 + n..).and_then(|s| s.strip_prefix(" b/")) == Some(path) {
            return Some(path.to_string());
        }
    }
    // Renames and copies are corrected by their `rename to` / `copy to` line.
    rest.split_once(" b/").map(|(_, b)| b.to_string())
}

/// Parse unified `git diff` output into per-file sections with tracked old/new line numbers.
pub fn parse_unified_diff(raw: &str) -> Vec<FileDiffSection> {
    let mut sections: Vec<FileDiffSection> = Vec::new();
    let mut cur_path = String::new();
    let mut cur_lines: Vec<ParsedDiffLine> = Vec::new();
    let mut old_ln: u32 = 0;
    let mut new_ln: u32 = 0;
    let mut in_hunk = false;

    for raw_line in raw.lines() {
        if raw_line.starts_with("diff --git ") {
            if !cur_lines.is_empty() || !cur_path.is_empty() {
                sections.push(FileDiffSection {
                    path: cur_path,
                    lines: std::mem::take(&mut cur_lines),
                });
            }
            cur_path = parse_git_header_path(raw_line).unwrap_or_else(|| raw_line.to_string());
            in_hunk = false;
            continue;
        }

        if raw_line.starts_with("@@") {
            if let Some((o, n)) = parse_hunk_starts(raw_line) {
                old_ln = o;
                new_ln = n;
                in_hunk = true;
            }
            cur_lines.push(ParsedDiffLine {
                kind: DiffLineKind::HunkHeader,
                old_line: None,
                new_line: None,
                text: raw_line.to_string(),
            });
            continue;
        }

        if !in_hunk {
            let moved_to = raw_line
                .strip_prefix("rename to ")
                .or_else(|| raw_line.strip_prefix("copy to "));
            if let Some(path) = moved_to {
                cur_path = unquote(path);
            }
            cur_lines.push(ParsedDiffLine {
                kind: DiffLineKind::Meta,
                old_line: None,
                new_line: None,
                text: raw_line.to_string(),
            });
            continue;
        }

        if raw_line.starts_with('+') {
            cur_lines.push(ParsedDiffLine {
                kind: DiffLineKind::Added,
                old_line: None,
                new_line: Some(new_ln),
                text: raw_line.to_string(),
            });
            new_ln = new_ln.saturating_add(1);
        } else if raw_line.starts_with('-') {
            cur_lines.push(ParsedDiffLine {
                kind: DiffLineKind::Removed,
                old_line: Some(old_ln),
                new_line: None,
                text: raw_line.to_string(),
            });
            old_ln = old_ln.saturating_add(1);
        } else if raw_line.starts_with('\\') {
            cur_lines.push(ParsedDiffLine {
                kind: DiffLineKind::Meta,
                old_line: None,
                new_line: None,
                text: raw_line.to_string(),
            });
        } else {
            cur_lines.push(ParsedDiffLine {
                kind: DiffLineKind::Context,
                old_line: Some(old_ln),
                new_line: Some(new_ln),
                text: raw_line.to_string(),
            });
            old_ln = old_ln.saturating_add(1);
            new_ln = new_ln.saturating_add(1);
        }
    }

    if !cur_lines.is_empty() || !cur_path.is_empty() {
        sections.push(FileDiffSection {
            path: cur_path,
            lines: cur_lines,
        });
    }
    sections
}

/// Split `total_px` proportionally between insertions and deletions (ensuring non-zero sides remain visible).
pub fn diff_ratio_widths(insertions: usize, deletions: usize, total_px: f32) -> (f32, f32) {
    let sum = insertions + deletions;
    if sum == 0 || total_px <= 0.0 {
        return (0.0, 0.0);
    }
    let mut add_w = (insertions as f32 / sum as f32) * total_px;
    let mut del_w = total_px - add_w;
    if insertions > 0 && add_w < 3.0 && total_px >= 6.0 {
        add_w = 3.0;
        del_w = total_px - add_w;
    } else if deletions > 0 && del_w < 3.0 && total_px >= 6.0 {
        del_w = 3.0;
        add_w = total_px - del_w;
    }
    (add_w, del_w)
}

/// Tint for a pull request by its check state.
pub(super) fn pr_color(t: Theme, state: CheckState) -> gpui::Rgba {
    match state {
        CheckState::Passing => t.diff_add(),
        CheckState::Failing => t.diff_del(),
        CheckState::Pending => t.warm_yellow(0xff),
        CheckState::None => t.text_muted(),
    }
}

/// The box of a card in the scrolling column. It keeps the height of its lines,
/// so the column scrolls when the cards do not fit.
fn card_box() -> Div {
    div().flex_shrink_0()
}

/// `wrap` shows a long line on several rows; otherwise it is clipped to one.
pub(super) fn render_diff_line(t: Theme, line: ParsedDiffLine, wrap: bool) -> gpui::AnyElement {
    let (bg, fg) = match line.kind {
        DiffLineKind::Added => (Some(t.diff_add_bg()), t.diff_add()),
        DiffLineKind::Removed => (Some(t.diff_del_bg()), t.diff_del()),
        DiffLineKind::HunkHeader => (Some(t.bg_header()), t.diff_hunk()),
        DiffLineKind::Meta => (None, t.text_muted()),
        DiffLineKind::Context => (None, t.text_secondary()),
    };

    let gutter = match (line.old_line, line.new_line) {
        (Some(o), Some(n)) => format!("{o:>4} {n:>4}"),
        (Some(o), None) => format!("{o:>4}     "),
        (None, Some(n)) => format!("     {n:>4}"),
        (None, None) => "         ".to_string(),
    };

    let mut row = div()
        .w_full()
        .px(Space::xs())
        .py(px(1.))
        .flex()
        .flex_row()
        .items_start()
        .gap(Space::sm())
        .font_family("Consolas");
    if let Some(bg) = bg {
        row = row.bg(bg);
    }
    row.child(
        div()
            .flex_shrink_0()
            .text_size(px(10.))
            .text_color(t.text_muted())
            .child(gutter),
    )
    .child(
        div()
            .flex_1()
            .min_w(px(0.))
            .when(!wrap, |d| d.whitespace_nowrap().overflow_hidden())
            .text_color(fg)
            .child(line.text),
    )
    .into_any_element()
}

/// The branch chip, then the title and text of the card shown when no change is listed.
/// Without git state there is no branch, and nothing is claimed to be clean.
pub fn drawer_note(git: Option<&GitSummary>) -> (Option<String>, &'static str, String) {
    let Some(git) = git else {
        let text = "Git could not read a repository in this folder.".to_string();
        return (None, "No readable git repository", text);
    };
    let branch = git.branch.clone();
    let branch = branch.unwrap_or_else(|| "detached HEAD".to_string());
    let text = format!("No modified or staged changes on {branch}.");
    (Some(branch), "Working tree clean", text)
}

/// What `drawer_note` would claim is not known until git has answered for the workspace's folder:
/// then this is shown in its place.
pub fn waiting_note(ws: Option<&Workspace>) -> Option<(Option<String>, &'static str, String)> {
    let ws = ws.filter(|w| w.git.is_none() && !w.git_unreadable)?;
    let text = "Waiting for git's answer for this folder.".to_string();
    Some((ws.worktree_branch.clone(), "Reading git", text))
}

impl ArvineView {
    pub(super) fn render_diff_drawer(
        &self,
        active_ws: Option<&Workspace>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        let git = active_ws.and_then(|w| w.git.as_ref());
        let prs = active_ws.map(|w| w.prs.clone()).unwrap_or_default();
        let prs_error = active_ws.and_then(|w| w.prs_error.as_deref());
        let ws_cwd = active_ws.map(|w| w.cwd.clone());
        let (branch, clean_title, clean_text) =
            waiting_note(active_ws).unwrap_or_else(|| drawer_note(git));
        // Without a repository there is nothing to switch to: only the card is shown.
        let repo = git.is_some();
        let tab = if repo {
            self.diff_tab
        } else {
            DiffTab::Changes
        };
        let files = git.map(|g| g.files.clone()).unwrap_or_default();
        let total_ins = git.map_or(0, |g| g.insertions);
        let total_del = git.map_or(0, |g| g.deletions);
        let (add_w, del_w) = diff_ratio_widths(total_ins, total_del, DIFF_DRAWER_W_PX - 32.0);
        let selected_file = self.selected_diff_file.as_deref();
        let parsed = Rc::new(
            git.map(|g| parse_unified_diff(&g.unified_diff))
                .unwrap_or_default(),
        );
        let ws_tab = active_ws.map(|w| (w.id, w.cwd.clone()));
        if let Some((id, cwd)) = &ws_tab {
            let drawn = git.map(|_| parsed.as_slice());
            cx.default_global::<Reviewed>().sync(*id, cwd, drawn);
        }
        let ticked: Vec<bool> = files
            .iter()
            .map(|f| {
                let state = cx.default_global::<Reviewed>();
                ws_tab
                    .as_ref()
                    .is_some_and(|(id, _)| state.ticked(*id, &f.path))
            })
            .collect();
        let peeks: HashMap<String, Rc<Vec<ParsedDiffLine>>> = parsed
            .iter()
            .map(|s| (s.path.clone(), changed_lines(&s.lines)))
            .collect();
        let sections: Vec<&FileDiffSection> = parsed
            .iter()
            .filter(|s| selected_file.is_none_or(|sel| sel == s.path))
            .collect();

        let kept = cx.try_global::<RaisedLimit>();
        let limit = limit_for(kept, ws_cwd.as_deref(), selected_file);
        let (rendered_sections, truncated_lines) =
            take_lines(sections.into_iter().cloned().collect(), limit);
        let shown_lines: usize = rendered_sections.iter().map(|s| s.lines.len()).sum();
        let more_cwd = ws_cwd.clone();
        let more_file = self.selected_diff_file.clone();

        div()
            .id("diff-scroll")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .p(Space::md())
            .flex()
            .flex_col()
            .gap(Space::sm())
            .text_xs()
            .child(
                div()
                    .pb(Space::xs())
                    .border_b_1()
                    .border_color(t.border())
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .child(icons::icon(icons::DIFF, 14., t.icon()))
                            .child(div().text_sm().text_color(t.text_primary()).child("Git Diff"))
                            .when_some(branch, |el, branch| el.child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded(Radius::sm())
                                    .bg(t.bg_card())
                                    .border_1()
                                    .border_color(t.border())
                                    .text_size(px(10.))
                                    .text_color(t.text_secondary())
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(icons::icon(icons::BRANCH, 12., t.icon()))
                                    .child(branch),
                            ))
                            .when(total_ins > 0 || total_del > 0, |el| {
                                el.child(
                                    div()
                                        .text_color(t.diff_add())
                                        .child(format!("+{total_ins}")),
                                )
                                .child(
                                    div()
                                        .text_color(t.diff_del())
                                        .child(format!("-{total_del}")),
                                )
                            }),
                    )
                    .when(repo, |row| row.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("diff-tab-changes")
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(Radius::sm())
                                    .bg(if self.diff_tab == DiffTab::Changes {
                                        t.bg_card_active()
                                    } else {
                                        t.bg_base()
                                    })
                                    .text_size(px(10.))
                                    .text_color(if self.diff_tab == DiffTab::Changes {
                                        t.text_primary()
                                    } else {
                                        t.text_muted()
                                    })
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.diff_tab = DiffTab::Changes;
                                            cx.notify();
                                        }),
                                    )
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(icons::icon(icons::DIFF, 12., t.icon()))
                                    .child(format!("Changes ({})", files.len())),
                            )
                            .child(
                                div()
                                    .id("diff-tab-prs")
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(Radius::sm())
                                    .bg(if self.diff_tab == DiffTab::PullRequests {
                                        t.bg_card_active()
                                    } else {
                                        t.bg_base()
                                    })
                                    .text_size(px(10.))
                                    .text_color(if self.diff_tab == DiffTab::PullRequests {
                                        t.text_primary()
                                    } else {
                                        t.text_muted()
                                    })
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.diff_tab = DiffTab::PullRequests;
                                            cx.notify();
                                        }),
                                    )
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(icons::icon(icons::PULL_REQUEST, 12., t.icon()))
                                    .child(format!("PRs ({})", prs.len())),
                            ),
                    ))
            )
            .when(tab == DiffTab::PullRequests, |el| {
                el.when(prs.is_empty(), |box_el| {
                    box_el.child(
                        div()
                            .p(Space::md())
                            .rounded(Radius::md())
                            .bg(t.bg_card())
                            .border_1()
                            .border_color(t.border())
                            .text_color(t.text_muted())
                            .child(match prs_error {
                                Some(why) => load_error(t, "diff-pr-error", why).into_any_element(),
                                None => "No open pull requests (requires gh CLI).".into_any_element(),
                            }),
                    )
                })
                .children(prs.iter().enumerate().map(|(idx, pr)| {
                    let url = pr.url.clone();
                    let check_color = pr_color(t, pr.checks_state);
                    div()
                        .id(("diff-pr-card", idx))
                        .p(Space::sm())
                        .rounded(Radius::md())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.border())
                        .cursor_pointer()
                        .hover(|s| s.bg(t.bg_card_active()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |_, _, _, cx| {
                                if let Some(valid) = crate::opener::validate_http_url(&url) {
                                    cx.open_url(valid);
                                }
                            }),
                        )
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(Space::xs())
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(Space::xs())
                                        .child(
                                            icons::icon(icons::PULL_REQUEST, 12., check_color),
                                        )
                                        .child(
                                            div()
                                                .font_family("Consolas")
                                                .text_color(t.warm_orange(0xff))
                                                .child(format!("#{}", pr.number)),
                                        )
                                        .when(pr.is_draft, |d| {
                                            d.child(
                                                div()
                                                    .px(px(4.))
                                                    .rounded(Radius::sm())
                                                    .bg(t.bg_base())
                                                    .text_size(px(10.))
                                                    .text_color(t.text_muted())
                                                    .child("draft"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(10.))
                                    .text_color(t.text_muted())
                                    .child(icons::icon(icons::EXTERNAL, 10., t.icon()))
                                    .child("Open"),
                                ),
                        )
                        .child(div().text_color(t.text_primary()).child(pr.title.clone()))
                        .child(
                            div()
                                .font_family("Consolas")
                                .text_size(px(10.))
                                .text_color(t.text_muted())
                                .child(pr.head_ref.clone()),
                        )
                }))
            })
            .when(tab == DiffTab::Changes, |el| el
            .when(total_ins > 0 || total_del > 0, |el| {
                el.child(
                    div()
                        .w_full()
                        .h(px(4.))
                        // Cards do not shrink, so this bar would give up all its height.
                        .flex_shrink_0()
                        .rounded(Radius::pill())
                        .overflow_hidden()
                        .bg(t.bg_card())
                        .flex()
                        .flex_row()
                        .when(add_w > 0.0, |bar| {
                            bar.child(div().h_full().w(px(add_w)).bg(t.diff_add()))
                        })
                        .when(del_w > 0.0, |bar| {
                            bar.child(div().h_full().w(px(del_w)).bg(t.diff_del()))
                        }),
                )
            })
            .when(files.is_empty() && rendered_sections.is_empty(), |el| {
                el.child(
                    div()
                        .p(Space::md())
                        .rounded(Radius::md())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.border())
                        .flex()
                        .flex_col()
                        .gap(Space::xs())
                        .child(div().text_color(t.text_primary()).child(clean_title))
                        .child(
                            div()
                                .text_color(t.text_muted())
                                .child(clean_text),
                        ),
                )
            })
            .when(!files.is_empty(), |el| {
                let file_count = files.len();
                el.child(
                    div()
                        .p(Space::sm())
                        .rounded(Radius::md())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.border())
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .pb(px(2.))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(t.text_muted())
                                        .child(reviewed::heading(
                                            ticked.iter().filter(|on| **on).count(),
                                            file_count,
                                        )),
                                )
                                .when(self.selected_diff_file.is_some(), |row| {
                                    row.child(
                                        div()
                                            .id("diff-all-files")
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(Radius::sm())
                                            .bg(t.bg_header())
                                            .border_1()
                                            .border_color(t.border())
                                            .text_size(px(10.))
                                            .text_color(t.text_secondary())
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.selected_diff_file = None;
                                                    cx.notify();
                                                }),
                                            )
                                            .child("All files"),
                                    )
                                }),
                        )
                        .children(files.into_iter().enumerate().map(|(idx, f)| {
                            let is_sel = self.selected_diff_file.as_deref() == Some(f.path.as_str());
                            let click_path = f.path.clone();
                            let open_path = f.path.clone();
                            let open_cwd = ws_cwd.clone();
                            let peek = peeks.get(&f.path).map(|l| peek_tip(t, f.path.clone(), l.clone()));
                            let done = ticked[idx];
                            // A file with no diff section has nothing a tick could be held against.
                            let tick = ws_tab
                                .clone()
                                .filter(|_| parsed.iter().any(|s| s.path == f.path))
                                .map(|(id, cwd)| {
                                    let (drawn, path) = (parsed.clone(), f.path.clone());
                                    let click = cx.listener(move |_, _, _, cx| {
                                        let state = cx.default_global::<Reviewed>();
                                        state.toggle(id, &cwd, &path, &drawn);
                                        cx.notify();
                                    });
                                    reviewed::tick_box(t, idx, done, click)
                                });
                            div()
                                .id(("diff-file-row", idx))
                                .when_some(peek, |row, peek| row.tooltip(peek))
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(Radius::sm())
                                .bg(if is_sel {
                                    t.bg_card_active()
                                } else {
                                    t.bg_base()
                                })
                                .border_1()
                                .border_color(if is_sel {
                                    t.border_focus()
                                } else {
                                    t.border()
                                })
                                .cursor_pointer()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(Space::sm())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if this.selected_diff_file.as_deref()
                                            == Some(click_path.as_str())
                                        {
                                            this.selected_diff_file = None;
                                        } else {
                                            this.selected_diff_file = Some(click_path.clone());
                                        }
                                        cx.notify();
                                    }),
                                )
                                .children(tick)
                                .child(icons::file_icon(t, &f.path))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .overflow_hidden()
                                        .font_family("Consolas")
                                        .text_color(if done {
                                            t.text_muted()
                                        } else {
                                            t.text_primary()
                                        })
                                        .child(f.path),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .flex_row()
                                        .gap(Space::xs())
                                        .font_family("Consolas")
                                        .child(
                                            div()
                                                .text_color(t.diff_add())
                                                .child(format!("+{}", f.insertions)),
                                        )
                                        .child(
                                            div()
                                                .text_color(t.diff_del())
                                                .child(format!("-{}", f.deletions)),
                                        )
                                        .child(
                                            div()
                                                .id(("diff-file-open", idx))
                                                .px(px(4.))
                                                .rounded(Radius::sm())
                                                .group("diff-file-open")
                                                .cursor_pointer()
                                                .hover(|s| s.bg(t.bg_base()))
                                                .tooltip(tip(t, "Open in file explorer".to_string()))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |_, _, _, cx| {
                                                        cx.stop_propagation();
                                                        if let Some(cwd) = &open_cwd {
                                                            let root = repo_toplevel(cwd)
                                                                .unwrap_or_else(|| cwd.clone());
                                                            if let Some(abs) =
                                                                crate::opener::resolve_repo_file(
                                                                    &root,
                                                                    &open_path,
                                                                )
                                                            {
                                                                // Reveal only: never execute repo content.
                                                                cx.reveal_path(
                                                                    &crate::opener::shell_path(&abs),
                                                                );
                                                            }
                                                        }
                                                    }),
                                                )
                                                .child(
                                                    icons::icon(
                                                        icons::FOLDER_OPEN,
                                                        12.,
                                                        t.text_muted(),
                                                    )
                                                    .group_hover("diff-file-open", |s| {
                                                        s.text_color(t.icon())
                                                    }),
                                                ),
                                        ),
                                )
                        })),
                )
            })
            .children(rendered_sections.into_iter().enumerate().map(|(idx, section)| {
                let FileDiffSection { path, lines } = section;
                card_box()
                    .id(("diff-file-card", idx))
                    .rounded(Radius::md())
                    .overflow_hidden()
                    .bg(t.bg_base())
                    .border_1()
                    .border_color(t.border())
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(Space::sm())
                            .py(px(4.))
                            .bg(t.bg_card())
                            .border_b_1()
                            .border_color(t.border())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(Space::xs())
                            .font_family("Consolas")
                            .text_color(t.text_primary())
                            .child(icons::file_icon(t, &path))
                            .child(path),
                    )
                    .children(lines.into_iter().map(|line| render_diff_line(t, line, false)))
            }))
            .when(truncated_lines > 0, |el| {
                el.child(
                    card_box()
                        .px(Space::sm())
                        .py(px(4.))
                        .rounded(Radius::sm())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.border())
                        .text_color(t.text_muted())
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(Space::sm())
                        .child(format!(
                            "Showing {shown_lines} of {} lines",
                            shown_lines + truncated_lines
                        ))
                        .child(
                            div()
                                .id("diff-show-more")
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(Radius::sm())
                                .bg(t.bg_header())
                                .border_1()
                                .border_color(t.border())
                                .text_size(px(10.))
                                .text_color(t.text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(t.bg_card_active()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |_, _, _, cx| {
                                        cx.set_global(RaisedLimit {
                                            cwd: more_cwd.clone(),
                                            file: more_file.clone(),
                                            limit: limit + MAX_RENDERED_LINES,
                                        });
                                        cx.notify();
                                    }),
                                )
                                .child(format!(
                                    "Show {} more",
                                    truncated_lines.min(MAX_RENDERED_LINES)
                                )),
                        ),
                )
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_in_the_scrolling_column_never_shrink() {
        // A card that may shrink is pressed flat instead of the column scrolling.
        let mut card = card_box();
        let style = card.style();
        assert_eq!(style.flex_shrink, Some(0.0));
        // The lines alone decide the height: nothing caps it or hides the card.
        assert_eq!(style.size.height, None);
        assert_eq!(style.max_size.height, None);
        assert_eq!(style.display, None);
    }

    #[test]
    fn parse_unified_diff_splits_files_and_tracks_hunk_line_numbers() {
        let sample = "\
diff --git a/src/a.rs b/src/a.rs
index 111..222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -10,3 +10,4 @@ fn alpha() {
 let unchanged = 1;
-let old = 2;
+let new = 3;
+let extra = 4;
diff --git a/src/b.rs b/src/b.rs
@@ -1,1 +1,1 @@
-a
+b
";
        let sections = parse_unified_diff(sample);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].path, "src/a.rs");
        assert_eq!(sections[1].path, "src/b.rs");

        let lines = &sections[0].lines;
        assert_eq!(lines[0].kind, DiffLineKind::Meta);
        assert_eq!(lines[3].kind, DiffLineKind::HunkHeader);
        assert_eq!(lines[4].kind, DiffLineKind::Context);
        assert_eq!((lines[4].old_line, lines[4].new_line), (Some(10), Some(10)));
        assert_eq!(lines[5].kind, DiffLineKind::Removed);
        assert_eq!((lines[5].old_line, lines[5].new_line), (Some(11), None));
        assert_eq!(lines[6].kind, DiffLineKind::Added);
        assert_eq!((lines[6].old_line, lines[6].new_line), (None, Some(11)));
        assert_eq!(lines[7].kind, DiffLineKind::Added);
        assert_eq!((lines[7].old_line, lines[7].new_line), (None, Some(12)));
    }

    #[test]
    fn section_paths_survive_quoting_renames_and_missing_hunks() {
        let sample = r#"diff --git "a/q\"uote\t.rs" "b/q\"uote\t.rs"
old mode 100644
diff --git a/a b/c.bin b/a b/c.bin
Binary files a/a b/c.bin and b/a b/c.bin differ
diff --git a/x b/y "b/new\\name"
rename from x b/y
rename to "new\\name"
diff --git a/old b/new
copy from old
copy to new
"#;
        let paths: Vec<String> = parse_unified_diff(sample)
            .into_iter()
            .map(|s| s.path)
            .collect();
        assert_eq!(paths, ["q\"uote\t.rs", "a b/c.bin", "new\\name", "new"]);
    }

    #[test]
    fn diff_ratio_widths_preserves_nonzero_sliver_and_totals() {
        assert_eq!(diff_ratio_widths(0, 0, 200.0), (0.0, 0.0));
        let (a, d) = diff_ratio_widths(1, 999, 200.0);
        assert!(a >= 3.0);
        assert!((a + d - 200.0).abs() < 0.01);
        let (a2, d2) = diff_ratio_widths(999, 1, 200.0);
        assert!(d2 >= 3.0);
        assert!((a2 + d2 - 200.0).abs() < 0.01);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_more_diff_lines.rs"]
mod more_lines;
