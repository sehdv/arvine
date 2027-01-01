//! Files in command search: the active tab's repository is listed when the search opens and
//! searched as the query is typed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arvine_mux::git::repo_toplevel;
use gpui::{AppContext, Context};

use super::code_peek_diff::visible;
use super::{cwd, ArvineView};
use crate::palette::{PaletteAction, PaletteEntry};
use crate::repo_files;

const MAX_SHOWN: usize = 8;
const MAX_FOLDER: usize = 50;

/// A repository's top folder and its files.
type Listed = (PathBuf, Vec<String>);
/// What one search needs: the opening it belongs to, the top folder and the files.
type Wanted = (u64, PathBuf, Arc<Vec<String>>);

/// The part of its list that command search shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Group {
    #[default]
    All,
    Commands,
    Places,
    Files,
}

impl Group {
    /// In the order of the declaration, which `step` counts on.
    pub(super) const EACH: [Group; 4] = [Group::All, Group::Commands, Group::Places, Group::Files];

    pub(super) fn label(self) -> &'static str {
        match self {
            Group::All => "All",
            Group::Commands => "Commands",
            Group::Places => "Tabs and panes",
            Group::Files => "Files",
        }
    }

    /// The group of an entry that runs `action`; never `All`.
    pub(super) fn of(action: &PaletteAction) -> Group {
        match action {
            PaletteAction::FocusWorkspace(_) | PaletteAction::FocusPane(..) => Group::Places,
            PaletteAction::OpenFile { .. } => Group::Files,
            _ => Group::Commands,
        }
    }
}

#[derive(Default)]
pub(super) struct FileSearch {
    /// Counts the opens and closes: a late answer for an earlier one is dropped.
    latest: u64,
    files: Option<(PathBuf, Arc<Vec<String>>)>,
    /// The last result, with the query it answers.
    found: Option<(String, Vec<PaletteEntry>)>,
    group: Group,
}

impl FileSearch {
    fn open(&mut self) -> u64 {
        self.close();
        self.latest
    }

    pub(super) fn close(&mut self) {
        self.latest += 1;
        self.files = None;
        self.found = None;
        self.group = Group::All;
    }

    pub(super) fn group(&self) -> Group {
        self.group
    }

    pub(super) fn choose(&mut self, group: Group) {
        self.group = group;
    }

    /// Chooses the next group, or the previous one when `back`; round at the ends.
    pub(super) fn step(&mut self, back: bool) {
        let count = Group::EACH.len();
        let by = if back { count - 1 } else { 1 };
        self.group = Group::EACH[(self.group as usize + by) % count];
    }

    /// Takes the list the opening `ticket` asked for; true when there is one to search.
    fn listed(&mut self, ticket: u64, listed: Option<Listed>) -> bool {
        if ticket != self.latest {
            return false;
        }
        self.files = listed.map(|(root, files)| (root, Arc::new(files)));
        self.files.is_some()
    }

    fn wanted(&self, query: &str) -> Option<Wanted> {
        name_and_line(query)?;
        let (root, files) = self.files.as_ref()?;
        Some((self.latest, root.clone(), Arc::clone(files)))
    }

    /// Takes the result for `query`; false when the search or the query has moved on.
    fn found(
        &mut self,
        ticket: u64,
        query: String,
        present: &str,
        entries: Vec<PaletteEntry>,
    ) -> bool {
        let current = ticket == self.latest && query == present;
        if current {
            self.found = Some((query, entries));
        }
        current
    }

    /// The list of command search: `commands`, then the files found for `query`, both
    /// limited to the chosen group.
    pub(super) fn with_files(
        &self,
        mut commands: Vec<PaletteEntry>,
        query: &str,
    ) -> Vec<PaletteEntry> {
        if let Some((asked, files)) = &self.found {
            if asked == query {
                commands.extend_from_slice(files);
            }
        }
        if self.group != Group::All {
            commands.retain(|entry| Group::of(&entry.action) == self.group);
        }
        commands
    }
}

/// The name to search for and the line to open at; none when the name is under two characters.
pub(super) fn name_and_line(query: &str) -> Option<(&str, Option<u32>)> {
    let (name, line) = repo_files::split_line(query.trim());
    (name.trim().chars().count() >= 2).then_some((name, line))
}

/// The repository around `cwd` and its files; none outside one or when git fails. Blocks.
fn load(cwd: &Path) -> Option<Listed> {
    let root = repo_toplevel(cwd)?;
    let listing = repo_files::list(&root).ok()?;
    Some((root, listing.files))
}

/// The rows for the files that match `query`, best first. Blocks on a large repository.
fn hits(root: &Path, files: &[String], query: &str) -> Vec<PaletteEntry> {
    let Some((name, line)) = name_and_line(query) else {
        return Vec::new();
    };
    repo_files::search(files, name, MAX_SHOWN)
        .into_iter()
        .map(|index| {
            let path = &files[index];
            let (folder, file) = path.rsplit_once('/').unwrap_or(("", path));
            PaletteEntry {
                title: visible(file),
                subtitle: cut_left(visible(folder)),
                shortcut: None,
                action: PaletteAction::OpenFile {
                    root: root.to_path_buf(),
                    path: path.clone(),
                    line,
                },
            }
        })
        .collect()
}

/// The end of a long folder, which tells more than its start.
fn cut_left(folder: String) -> String {
    match folder.char_indices().rev().nth(MAX_FOLDER - 1) {
        Some((start, _)) if start > 0 => format!("…{}", &folder[start..]),
        _ => folder,
    }
}

impl ArvineView {
    /// Lists the files of the active tab's repository in the background.
    pub(super) fn open_file_search(&mut self, cx: &mut Context<Self>) {
        let ticket = self.file_search.open();
        let cwd = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            cwd::active_pane_cwd(&mgr)
        };
        let Some(cwd) = cwd else { return };
        let listing = cx.background_spawn(async move { load(&cwd) });
        cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| {
                if this.file_search.listed(ticket, listed) {
                    this.search_files(cx);
                }
            });
        })
        .detach();
    }

    /// Searches the listed files for the present query in the background.
    /// shortcut: a search overtaken by typing still runs to its end; cancel it if typing lags.
    pub(super) fn search_files(&mut self, cx: &mut Context<Self>) {
        let query = self.palette_query.clone();
        let Some((ticket, root, files)) = self.file_search.wanted(&query) else {
            return;
        };
        let search = cx.background_spawn(async move {
            let found = hits(&root, &files, &query);
            (query, found)
        });
        cx.spawn(async move |this, cx| {
            let (query, found) = search.await;
            let _ = this.update(cx, |this, cx| {
                // A list that shrank may have left the stored row past its end; new files must
                // not take the mark from the row that shows it.
                this.palette_selected = this.palette_row();
                let present = &this.palette_query;
                if this.file_search.found(ticket, query, present, found) {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_file_search.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_search_group.rs"]
mod group_tests;
