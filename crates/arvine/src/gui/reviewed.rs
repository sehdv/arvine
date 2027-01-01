//! Ticks on changed files of the Diff drawer. A tick holds only while the file's diff stays as it
//! was at the click. Kept in memory only, as a gpui global.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use arvine_mux::workspace::WorkspaceId;
use gpui::{div, prelude::*, px, App, Div, MouseButton, MouseDownEvent, Stateful, Window};

use super::super::icons;
use super::super::tooltips::tip;
use super::{FileDiffSection, ParsedDiffLine};
use crate::theme::{Radius, Theme};

/// The lines of each section of one path; a file turned into a symlink has two sections.
type Seen = Vec<Vec<ParsedDiffLine>>;

#[derive(Default)]
struct Tab {
    /// The folder last looked at, so the disk is read only when it changes.
    cwd: PathBuf,
    /// The checkout the ticks belong to.
    root: Option<PathBuf>,
    ticks: HashMap<String, Seen>,
}

impl Tab {
    /// Forgets the ticks when `cwd` is in another checkout. A folder in none says nothing.
    fn follow(&mut self, cwd: &Path) {
        if self.cwd == cwd {
            return;
        }
        self.cwd = cwd.to_path_buf();
        // As git finds it: through links and `..`, and in the case the disk has.
        let Ok(real) = cwd.canonicalize() else {
            return;
        };
        let Some(root) = real.ancestors().find(|d| d.join(".git").exists()) else {
            return;
        };
        if self.root.as_deref() != Some(root) {
            self.root = Some(root.to_path_buf());
            self.ticks.clear();
        }
    }
}

#[derive(Default)]
pub struct Reviewed {
    tabs: HashMap<WorkspaceId, Tab>,
}

impl gpui::Global for Reviewed {}

fn sections_of<'a>(
    drawn: &'a [FileDiffSection],
    path: &'a str,
) -> impl Iterator<Item = &'a Vec<ParsedDiffLine>> {
    drawn
        .iter()
        .filter(move |s| s.path == path)
        .map(|s| &s.lines)
}

/// A section without what `run_git` trims off the file printed last: blank last lines and the
/// spaces ending the line before them. The `index` line still tells every change of content.
fn ending(lines: &[ParsedDiffLine]) -> (&[ParsedDiffLine], &str) {
    let last = lines.iter().rposition(|l| !l.text.trim_end().is_empty());
    let (head, tail) = lines.split_at(last.unwrap_or(0));
    (head, tail.first().map_or("", |l| l.text.trim_end()))
}

impl Reviewed {
    pub fn ticked(&self, tab: WorkspaceId, path: &str) -> bool {
        let tab = self.tabs.get(&tab);
        tab.is_some_and(|t| t.ticks.contains_key(path))
    }

    /// A click: unticks `path`, or ticks it as it stands in `drawn`, the diff on screen.
    pub fn toggle(&mut self, tab: WorkspaceId, cwd: &Path, path: &str, drawn: &[FileDiffSection]) {
        let tab = self.tabs.entry(tab).or_default();
        tab.follow(cwd);
        if tab.ticks.remove(path).is_some() {
            return;
        }
        let seen: Seen = sections_of(drawn, path).cloned().collect();
        if !seen.is_empty() {
            tab.ticks.insert(path.to_string(), seen);
        }
    }

    /// Before a render: drops the ticks whose diff differs in `drawn`. `None` is a diff git has
    /// not given, which drops nothing.
    pub fn sync(&mut self, tab: WorkspaceId, cwd: &Path, drawn: Option<&[FileDiffSection]>) {
        let Some(tab) = self.tabs.get_mut(&tab).filter(|t| !t.ticks.is_empty()) else {
            return;
        };
        tab.follow(cwd);
        if let Some(drawn) = drawn {
            tab.ticks.retain(|path, seen| {
                let now = sections_of(drawn, path).map(|l| ending(l));
                now.eq(seen.iter().map(|l| ending(l)))
            });
        }
    }

    /// Forgets the ticks of closed tabs.
    pub fn keep_tabs(&mut self, open: &[WorkspaceId]) {
        self.tabs.retain(|id, _| open.contains(id));
    }
}

pub fn heading(done: usize, total: usize) -> String {
    if done == 0 {
        format!("CHANGED FILES ({total})")
    } else {
        format!("CHANGED FILES ({done} of {total} reviewed)")
    }
}

/// The box before a file's row. Its click must not reach the row.
pub(super) fn tick_box(
    t: Theme,
    idx: usize,
    ticked: bool,
    click: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hint = if ticked {
        "Reviewed"
    } else {
        "Mark as reviewed"
    };
    div()
        .id(("diff-file-tick", idx))
        .flex_shrink_0()
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(Radius::sm())
        .border_1()
        .border_color(t.border())
        .cursor_pointer()
        .hover(|s| s.border_color(t.border_focus()))
        .tooltip(tip(t, hint.to_string()))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            cx.stop_propagation();
            click(event, window, cx);
        })
        .when(ticked, |b| {
            b.child(icons::icon(icons::CHECK, 10., t.ring_finished()))
        })
}
