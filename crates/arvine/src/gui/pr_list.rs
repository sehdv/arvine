//! Pull requests of the PR view: which one is open, its files, and the selected file's diff.
//!
//! State changes happen in [`PrList::handle`]; everything that blocks is a [`Job`] the caller runs
//! off the UI thread with [`run`] and hands back to [`PrList::finish`]. Titles, paths and contents are
//! untrusted and only ever drawn as text. In memory only.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arvine_mux::file_tree::{tree_rows, NodeKind, TreeFile, TreeRow};
use arvine_mux::git::PullRequestInfo;
use arvine_mux::pr_files::{pr_files, read_pr_file, PrFile};
use arvine_mux::text_diff::diff;
use gpui::{
    div, prelude::*, px, relative, uniform_list, AnyElement, Context, Div, MouseButton,
    SharedString, Stateful, UniformListScrollHandle,
};

use super::code_peek_view::button;
use super::diff_view::{load_error, pr_color};
use super::edits::PeekView;
use super::edits_diff::{DiffView, Plain};
use super::edits_rail::{
    arrow, file_cells, folder_row, icon_button, list_row, open_glyph, open_tooltip, small,
    status_letter, ROW_H, TREE_GROUP,
};
use super::tooltips::tip;
use super::{icons, ArvineView};
use crate::edit_review::{self, Diff};
use crate::theme::{Radius, Space, Theme};

/// Pull requests whose file lists are kept.
const MAX_LISTS: usize = 5;

/// Directory, number, head commit.
type Key = (PathBuf, u64, String);
type Files<F> = Result<Vec<TreeFile<F>>, String>;

fn key(cwd: &Path, pr: &PullRequestInfo) -> Key {
    (cwd.into(), pr.number, pr.head_oid.clone())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Action<F = PrFile> {
    /// Opens a pull request, or closes it if it is open.
    Toggle(u64),
    /// Loads the files again after a failure.
    Retry,
    ToggleFolder(String),
    Select(F),
    ToggleFold(usize),
    /// Shows the selected file as the whole file, or its changes again.
    ToggleWhole,
    /// Selects a file and shows it whole at its first change; back to the changes if it is shown
    /// whole already.
    OpenWhole(F),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Job<F = PrFile> {
    List(PathBuf, PullRequestInfo),
    File { number: u64, cwd: PathBuf, file: F },
}

pub(super) enum Done<F = PrFile> {
    List(Key, Files<F>),
    File { number: u64, diff: Diff },
}

/// A line of the rail's pull request section.
#[derive(Debug, PartialEq, Eq)]
enum Row {
    /// Index into the pull requests.
    Pr(usize),
    Loading,
    Failed(String),
    NoFiles,
    Tree(TreeRow),
}

/// `F` is what a file is read by; tests use a stand-in.
pub(super) struct PrList<F = PrFile> {
    cwd: PathBuf,
    prs: Vec<PullRequestInfo>,
    /// Why the last listing failed.
    error: Option<String>,
    open: Option<u64>,
    /// The last opened one at the end.
    lists: Vec<(Key, Files<F>)>,
    closed: HashSet<String>,
    rows: Vec<Row>,
    /// Belongs to the open pull request. While this is set, no held file counts as selected.
    pub selected: Option<TreeFile<F>>,
    /// Of the selected file; None while loading.
    diff: Option<Arc<Diff>>,
    /// Changes whenever `diff` is dropped.
    number: u64,
    open_folds: HashSet<usize>,
    /// Paths of the open pull request's files shown whole.
    whole: HashSet<String>,
    /// The file `OpenWhole` showed: scroll to its first change once its rows are there.
    scroll_to: Option<String>,
    /// A load runs, also one whose result is no longer wanted.
    listing: bool,
    reading: bool,
    /// What is on screen of `diff`.
    pub view: DiffView,
    scroll: UniformListScrollHandle,
}

impl<F> Default for PrList<F> {
    fn default() -> Self {
        Self {
            cwd: PathBuf::new(),
            prs: Vec::new(),
            error: None,
            open: None,
            lists: Vec::new(),
            closed: HashSet::new(),
            rows: Vec::new(),
            selected: None,
            diff: None,
            number: 0,
            open_folds: HashSet::new(),
            whole: HashSet::new(),
            scroll_to: None,
            listing: false,
            reading: false,
            view: DiffView::default(),
            scroll: UniformListScrollHandle::default(),
        }
    }
}

impl<F: Clone + PartialEq> PrList<F> {
    fn open_pr(&self) -> Option<&PullRequestInfo> {
        self.prs.iter().find(|pr| Some(pr.number) == self.open)
    }

    fn list(&self, pr: &PullRequestInfo) -> Option<&Files<F>> {
        let key = key(&self.cwd, pr);
        let mut lists = self.lists.iter();
        lists.find(|(of, _)| *of == key).map(|(_, files)| files)
    }

    /// Of the loaded list, else what the listing said.
    fn file_count(&self, pr: &PullRequestInfo) -> Option<u64> {
        let loaded = self.list(pr).and_then(|files| files.as_ref().ok());
        loaded.map(|files| files.len() as u64).or(pr.changed_files)
    }

    fn files(&self) -> &[TreeFile<F>] {
        let list = self.open_pr().and_then(|pr| self.list(pr));
        list.and_then(|files| files.as_deref().ok())
            .unwrap_or_default()
    }

    /// Drops the diff; one that is still being read will be ignored.
    fn unload(&mut self) {
        self.diff = None;
        self.open_folds.clear();
        self.scroll_to = None;
        self.number += 1;
    }

    pub fn deselect(&mut self) {
        self.selected = None;
        self.unload();
        self.view = DiffView::default();
    }

    /// The file is selected and shown as the whole file.
    fn shows_whole(&self, item: &F) -> bool {
        let selected = self.selected.as_ref().filter(|f| f.item == *item);
        selected.is_some_and(|f| self.whole.contains(&f.path))
    }

    /// Selects a listed file and returns its path. The selected one loads again only after a
    /// failure.
    fn select(&mut self, item: &F) -> Option<String> {
        let file = self.files().iter().find(|f| f.item == *item).cloned()?;
        let path = file.path.clone();
        let same = self.selected.as_ref().is_some_and(|f| f.item == *item);
        if !same || matches!(self.diff.as_deref(), Some(Err(_))) {
            self.selected = Some(file);
            self.unload();
        }
        Some(path)
    }

    /// Follows the active workspace. Drops what belongs to another directory, an old head or a
    /// pull request that is gone.
    fn sync(&mut self, cwd: &Path, prs: &[PullRequestInfo]) -> Option<Job<F>> {
        let before = self.open_pr().map(|pr| key(&self.cwd, pr));
        if self.cwd != cwd {
            self.open = None;
        }
        self.cwd = cwd.into();
        self.prs = prs.to_vec();
        self.lists
            .retain(|(of, _)| prs.iter().any(|pr| *of == key(cwd, pr)));
        let now = self.open_pr().map(|pr| key(cwd, pr));
        if now.is_none() {
            self.open = None;
            self.whole.clear();
            self.deselect();
        } else if now != before {
            self.unload();
        }
        self.next()
    }

    fn handle(&mut self, action: Action<F>) -> Option<Job<F>> {
        match action {
            Action::Toggle(number) => {
                self.open = (self.open != Some(number)).then_some(number);
                self.closed.clear();
                self.whole.clear();
                self.deselect();
                let at = self.lists.iter().position(|(of, _)| of.1 == number);
                if let Some(at) = at {
                    let list = self.lists.remove(at);
                    self.lists.push(list);
                }
            }
            Action::Retry => {
                self.lists.retain(|(_, files)| files.is_ok());
                self.unload();
            }
            Action::ToggleFolder(key) => {
                if !self.closed.remove(&key) {
                    self.closed.insert(key);
                }
            }
            Action::Select(item) => {
                self.select(&item);
            }
            Action::OpenWhole(item) => {
                let back = self.shows_whole(&item);
                if let Some(path) = self.select(&item) {
                    if back {
                        self.whole.remove(&path);
                        self.scroll_to = None;
                    } else {
                        self.whole.insert(path.clone());
                        self.scroll_to = Some(path);
                    }
                }
            }
            Action::ToggleFold(fold) => {
                if !self.open_folds.remove(&fold) {
                    self.open_folds.insert(fold);
                }
            }
            Action::ToggleWhole => {
                if let Some(file) = &self.selected {
                    self.scroll_to = None;
                    if !self.whole.remove(&file.path) {
                        self.whole.insert(file.path.clone());
                    }
                }
            }
        }
        self.next()
    }

    /// Takes a job's result, unless what it is for was dropped.
    fn finish(&mut self, done: Done<F>) -> Option<Job<F>> {
        match done {
            Done::List(of, files) => {
                self.listing = false;
                if self.prs.iter().any(|pr| of == key(&self.cwd, pr)) {
                    if self.open == Some(of.1) {
                        if let Ok(files) = &files {
                            self.whole
                                .retain(|path| files.iter().any(|f| f.path == *path));
                        }
                        self.select_again(&files);
                    }
                    self.lists.push((of, files));
                    if self.lists.len() > MAX_LISTS {
                        drop(self.lists.remove(0));
                    }
                }
            }
            Done::File { number, diff } => {
                self.reading = false;
                if self.number == number {
                    self.diff = Some(Arc::new(diff));
                }
            }
        }
        self.next()
    }

    /// Finds the selected path in a new list of the open pull request.
    fn select_again(&mut self, files: &Files<F>) {
        let Some(old) = &self.selected else { return };
        match files {
            Err(e) => self.diff = Some(Arc::new(Err(e.clone()))),
            Ok(files) => match files.iter().find(|f| f.path == old.path) {
                Some(file) => self.selected = Some(file.clone()),
                None => self.deselect(),
            },
        }
    }

    /// Call after every change: lays out the rail and returns the load to start, if any. One of
    /// each kind runs at a time, so of files picked meanwhile only the last one is read.
    fn next(&mut self) -> Option<Job<F>> {
        self.rows = self.lay_out();
        let pr = self.open_pr()?;
        let job = match (self.list(pr), &self.selected) {
            (None, _) if !self.listing => Job::List(self.cwd.clone(), pr.clone()),
            (Some(Ok(_)), Some(file)) if !self.reading && self.diff.is_none() => Job::File {
                number: self.number,
                cwd: self.cwd.clone(),
                file: file.item.clone(),
            },
            _ => return None,
        };
        match job {
            Job::List(..) => self.listing = true,
            Job::File { .. } => self.reading = true,
        }
        Some(job)
    }

    fn lay_out(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (i, pr) in self.prs.iter().enumerate() {
            rows.push(Row::Pr(i));
            if self.open != Some(pr.number) {
                continue;
            }
            match self.list(pr) {
                None => rows.push(Row::Loading),
                Some(Err(e)) => rows.push(Row::Failed(e.clone())),
                Some(Ok(files)) if files.is_empty() => rows.push(Row::NoFiles),
                Some(Ok(files)) => {
                    rows.extend(tree_rows(files, &self.closed).into_iter().map(Row::Tree));
                }
            }
        }
        rows
    }

    /// Brings the diff view up to date; returns new texts to colour.
    fn show(&mut self) -> Vec<Plain> {
        let Some(file) = &self.selected else {
            return Vec::new();
        };
        let diff = self.diff.as_ref();
        let whole = self.whole.contains(&file.path);
        let texts = self
            .view
            .sync_file(&file.path, self.number, diff, &self.open_folds, whole);
        let scroll_to = &mut self.scroll_to;
        self.view
            .scroll_to_change(|id| scroll_to.take_if(|asked| asked == id).is_some());
        texts
    }
}

/// Blocking: call off the UI thread.
fn run(job: Job) -> Done {
    match job {
        Job::List(cwd, pr) => {
            let repo = repo_name(&pr.url);
            let file = |file: PrFile| TreeFile {
                repo: repo.into(),
                worktree: pr.head_ref.clone(),
                path: file.path.clone(),
                status: file.status.clone(),
                added: file.added,
                removed: file.removed,
                item: file,
            };
            let files = pr_files(&cwd, &pr).map(|files| files.into_iter().map(file).collect());
            Done::List(key(&cwd, &pr), files)
        }
        Job::File { number, cwd, file } => {
            let sides = read_pr_file(&cwd, &file);
            let diff = sides.map(|(old, new)| diff(old.as_deref(), new.as_deref()));
            Done::File { number, diff }
        }
    }
}

/// `name` of `https://host/owner/name/pull/1`.
fn repo_name(url: &str) -> &str {
    let repo = url.rsplit_once("/pull/").map_or(url, |(repo, _)| repo);
    repo.rsplit('/').next().unwrap_or(repo)
}

fn on_press(row: Stateful<Div>, action: Action, cx: &mut Context<ArvineView>) -> Stateful<Div> {
    row.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |view, _, _, cx| view.on_pr_action(action.clone(), cx)),
    )
}

fn pr_row(
    list: &PrList,
    pr: &PullRequestInfo,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    let title = format!("#{} {}", pr.number, pr.title);
    let el = list_row(t, format!("pr-{}", pr.number), Space::sm())
        .child(arrow(list.open == Some(pr.number), t))
        .child(icons::icon(
            icons::PULL_REQUEST,
            12.,
            pr_color(t, pr.checks_state),
        ))
        .child(div().flex_1().min_w(px(0.)).truncate().child(title))
        .when(pr.is_draft, |el| el.child(badge(t, "draft")))
        .children(list.file_count(pr).map(|count| small(t, count.to_string())));
    on_press(el, Action::Toggle(pr.number), cx)
}

fn draw(list: &PrList, row: &Row, t: Theme, cx: &mut Context<ArvineView>) -> AnyElement {
    let note = |text: String| {
        let row = div().h(px(ROW_H)).flex().items_center().gap(Space::sm());
        let text = div().id("pr-note").min_w(px(0.)).truncate().child(text);
        row.px(Space::md()).text_color(t.text_muted()).child(text)
    };
    match row {
        Row::Pr(i) => list.prs.get(*i).map_or_else(
            || div().into_any_element(),
            |pr| pr_row(list, pr, t, cx).into_any_element(),
        ),
        Row::Loading => note("Loading...".into()).into_any_element(),
        Row::NoFiles => note("No changed files".into()).into_any_element(),
        Row::Failed(e) => {
            let retry = |view: &mut ArvineView, cx: &mut Context<ArvineView>| {
                view.on_pr_action(Action::Retry, cx);
            };
            let retry = button(
                t,
                "pr-retry",
                "Retry",
                move |view, _, cx| retry(view, cx),
                cx,
            );
            div()
                .id("pr-failed")
                .tooltip(tip(t, e.clone()))
                .child(note(e.clone()).child(retry.flex_shrink_0()))
                .into_any_element()
        }
        Row::Tree(row) => {
            let file = match row.kind {
                NodeKind::File(i) => list.files().get(i),
                _ => None,
            };
            let Some(file) = file else {
                let folder = Action::ToggleFolder(row.key.clone());
                return on_press(folder_row(row, t), folder, cx).into_any_element();
            };
            let selected = list.selected.as_ref().is_some_and(|f| f.item == file.item);
            let el = file_cells(row, file, &row.key, selected, file.path.clone(), t)
                .child(open_button(list, file, t, cx))
                .child(status_letter(&file.status, t));
            on_press(el, Action::Select(file.item.clone()), cx).into_any_element()
        }
    }
}

fn open_button(
    list: &PrList,
    file: &TreeFile<PrFile>,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> Stateful<Div> {
    let on = list.shows_whole(&file.item);
    let item = file.item.clone();
    let open = button(
        t,
        SharedString::from(format!("pr-open-{}", file.path)),
        open_glyph(on, t),
        move |view, _, cx| view.on_pr_action(Action::OpenWhole(item.clone()), cx),
        cx,
    );
    let open = open.when(on, |el| el.bg(t.list_selected()));
    icon_button(open, t, open_tooltip(on))
}

/// A small rounded label; not a button.
pub(super) fn badge(t: Theme, text: &'static str) -> Div {
    small(t, text)
        .px(px(6.))
        .rounded(Radius::pill())
        .border_1()
        .border_color(t.border())
}

/// Name of a section of the rail.
pub(super) fn heading(t: Theme, name: &'static str) -> Div {
    small(t, name)
        .px(Space::md())
        .pt(Space::md())
        .pb(Space::xs())
}

/// The pull request section. It is as high as its rows need, and leaves room for `held` reviews.
pub(super) fn render(
    list: &PrList,
    held: bool,
    t: Theme,
    cx: &mut Context<ArvineView>,
) -> AnyElement {
    if list.prs.is_empty() {
        let none = div().flex_shrink_0().px(Space::md());
        let none = none.text_color(t.text_muted());
        if let Some(why) = &list.error {
            let why = load_error(t, "pr-load-error", why);
            return none.child(why).into_any_element();
        }
        return none.child("No open pull requests").into_any_element();
    }
    let rows = cx.processor(move |view: &mut ArvineView, range: Range<usize>, _, cx| {
        let list = &view.wiring.pr_list;
        let rows = list.rows.iter().skip(range.start).take(range.len());
        rows.map(|row| draw(list, row, t, cx)).collect()
    });
    div()
        .group(TREE_GROUP)
        .h(px(ROW_H * list.rows.len() as f32))
        .min_h(px(0.))
        .when(held, |el| el.max_h(relative(0.6)))
        .px(px(6.))
        .child(
            uniform_list("pr-rows", list.rows.len(), rows)
                .size_full()
                .track_scroll(&list.scroll),
        )
        .into_any_element()
}

impl ArvineView {
    /// Called from render while the PR view shows, so nothing of another workspace or commit is
    /// drawn.
    pub(super) fn sync_prs(&mut self, cx: &mut Context<Self>) {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ws = mgr.active_workspace_id().and_then(|id| mgr.workspace(id));
        let (cwd, prs) = ws.map_or((Path::new(""), &[][..]), |ws| (&ws.cwd, &ws.prs));
        let list = &mut self.wiring.pr_list;
        list.error = ws.and_then(|ws| ws.prs_error.clone());
        if list.cwd == cwd && list.prs == prs {
            return;
        }
        let job = list.sync(cwd, prs);
        drop(mgr);
        self.prs_changed(job, cx);
    }

    pub(super) fn on_pr_action(&mut self, action: Action, cx: &mut Context<Self>) {
        // Keeps the line at the top when the view goes back to the changes.
        if matches!(action, Action::OpenWhole(_)) {
            let open = edit_review::Action::OpenWhole(String::new());
            self.wiring.pr_list.view.before(&open);
        }
        let job = self.wiring.pr_list.handle(action);
        self.prs_changed(job, cx);
        cx.notify();
    }

    /// For what is clicked in the diff on screen.
    pub(super) fn on_diff_action(&mut self, action: edit_review::Action, cx: &mut Context<Self>) {
        if self.wiring.edits.view == PeekView::Edits {
            return self.on_edit_action(action, cx);
        }
        let fold = match &action {
            edit_review::Action::ToggleFold(_, fold) => Action::ToggleFold(*fold),
            edit_review::Action::ToggleWhole(_) => Action::ToggleWhole,
            _ => return,
        };
        self.wiring.pr_list.view.before(&action);
        self.on_pr_action(fold, cx);
    }

    fn prs_changed(&mut self, job: Option<Job>, cx: &mut Context<Self>) {
        let texts = self.wiring.pr_list.show();
        self.colour(PeekView::Pr, texts, cx);
        let Some(job) = job else { return };
        let task = cx.background_executor().spawn(async move { run(job) });
        cx.spawn(async move |view, cx| {
            let done = task.await;
            let _ = view.update(cx, |this, cx| {
                let next = this.wiring.pr_list.finish(done);
                this.prs_changed(next, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use arvine_mux::file_tree::FileStatus;

    use super::*;

    type List = PrList<&'static str>;

    fn pr(number: u64, head: &str) -> PullRequestInfo {
        PullRequestInfo {
            number,
            title: String::new(),
            state: "OPEN".into(),
            url: String::new(),
            head_ref: "topic".into(),
            head_oid: head.into(),
            is_draft: false,
            review_decision: None,
            checks_state: Default::default(),
            changed_files: None,
        }
    }

    #[test]
    fn the_file_count_is_of_the_loaded_list_else_of_the_listing() {
        let mut listing = pr(1, "a");
        assert_eq!(synced(&[listing.clone()]).file_count(&listing), None);
        listing.changed_files = Some(9);
        assert_eq!(synced(&[listing.clone()]).file_count(&listing), Some(9));
        assert_eq!(opened(&["x", "y"]).file_count(&listing), Some(2));
    }

    fn at(head: &str) -> Key {
        ("repo".into(), 1, head.into())
    }

    /// Files named by path and content.
    fn files(items: &[&'static str]) -> Files<&'static str> {
        let file = |item: &&'static str| TreeFile {
            repo: "repo".into(),
            worktree: "topic".into(),
            path: item.split('@').next().unwrap().into(),
            status: FileStatus::Modified,
            added: 1,
            removed: 0,
            item: *item,
        };
        Ok(items.iter().map(file).collect())
    }

    fn text(new: &str) -> Diff {
        Ok(diff(Some(b"old\n"), Some(new.as_bytes())))
    }

    fn synced(prs: &[PullRequestInfo]) -> List {
        let mut list = List::default();
        assert!(list.sync(Path::new("repo"), prs).is_none());
        list
    }

    /// Pull request 1 is open and lists these files.
    fn opened(items: &[&'static str]) -> List {
        let mut list = synced(&[pr(1, "a"), pr(2, "a")]);
        assert_eq!(listed(list.handle(Action::Toggle(1))), Some(1));
        assert!(list.finish(Done::List(at("a"), files(items))).is_none());
        list
    }

    fn listed(job: Option<Job<&'static str>>) -> Option<u64> {
        job.map(|job| match job {
            Job::List(_, pr) => pr.number,
            Job::File { .. } => panic!("expected a list"),
        })
    }

    /// The file a job reads and the number to answer with.
    fn read(job: Option<Job<&'static str>>) -> Option<(&'static str, u64)> {
        job.map(|job| match job {
            Job::File { file, number, .. } => (file, number),
            Job::List(..) => panic!("expected a file"),
        })
    }

    /// Selects and loads a file.
    fn load(list: &mut List, item: &'static str) -> u64 {
        let (_, number) = read(list.handle(Action::Select(item))).unwrap();
        let diff = text(item);
        assert!(list.finish(Done::File { number, diff }).is_none());
        assert!(list.diff.is_some());
        number
    }

    fn picked(list: &List) -> Option<&'static str> {
        list.selected.as_ref().map(|f| f.item)
    }

    #[test]
    fn one_pull_request_is_open_at_a_time() {
        let mut list = synced(&[pr(1, "a"), pr(2, "a")]);
        assert_eq!(list.rows, [Row::Pr(0), Row::Pr(1)]);
        assert_eq!(listed(list.handle(Action::Toggle(1))), Some(1));
        assert_eq!(list.rows, [Row::Pr(0), Row::Loading, Row::Pr(1)]);
        list.finish(Done::List(at("a"), files(&["src/x"])));
        assert_eq!(list.rows.len(), 2 + 4, "repository, branch, folder, file");
        load(&mut list, "src/x");
        assert_eq!(listed(list.handle(Action::Toggle(2))), Some(2));
        assert_eq!(list.rows, [Row::Pr(0), Row::Pr(1), Row::Loading]);
        assert_eq!(picked(&list), None);
        assert!(list.handle(Action::Toggle(2)).is_none());
        assert_eq!(list.rows, [Row::Pr(0), Row::Pr(1)]);
        // Kept, so nothing loads.
        assert!(list.handle(Action::Toggle(1)).is_none());
        assert_eq!(list.rows.len(), 6);
    }

    #[test]
    fn an_empty_pull_request_says_so_and_folders_close() {
        assert_eq!(opened(&[]).rows, [Row::Pr(0), Row::NoFiles, Row::Pr(1)]);
        let mut list = opened(&["src/x", "y"]);
        let folder = list.rows.iter().find_map(|row| match row {
            Row::Tree(row) if row.name == "src" => Some(row.key.clone()),
            _ => None,
        });
        let folder = Action::ToggleFolder(folder.unwrap());
        for want in [6, 7] {
            assert!(list.handle(folder.clone()).is_none());
            assert_eq!(list.rows.len(), want);
        }
    }

    #[test]
    fn a_failed_list_waits_for_retry() {
        let mut list = synced(&[pr(1, "a")]);
        list.handle(Action::Toggle(1));
        assert!(list.finish(Done::List(at("a"), Err("no".into()))).is_none());
        assert_eq!(list.rows, [Row::Pr(0), Row::Failed("no".into())]);
        assert!(list.sync(Path::new("repo"), &[pr(1, "a")]).is_none());
        assert_eq!(listed(list.handle(Action::Retry)), Some(1));
        assert_eq!(list.rows, [Row::Pr(0), Row::Loading]);
    }

    #[test]
    fn quick_picks_read_only_the_running_and_the_last_file() {
        let mut list = opened(&["a", "b", "c"]);
        let (file, first) = read(list.handle(Action::Select("a"))).unwrap();
        assert_eq!(file, "a");
        assert!(list.handle(Action::Select("b")).is_none());
        assert!(list.handle(Action::Select("c")).is_none());
        let late = Done::File {
            number: first,
            diff: text("a"),
        };
        let (file, number) = read(list.finish(late)).unwrap();
        assert_eq!((file, list.diff.is_none()), ("c", true));
        let diff = text("c");
        assert!(list.finish(Done::File { number, diff }).is_none());
        assert_eq!((picked(&list), list.diff.is_some()), (Some("c"), true));
        // The same file again, or one that is not listed, changes nothing.
        for item in ["c", "gone"] {
            assert!(list.handle(Action::Select(item)).is_none());
            assert_eq!((picked(&list), list.diff.is_some()), (Some("c"), true));
        }
    }

    #[test]
    fn a_file_that_failed_loads_again_on_a_click() {
        let mut list = opened(&["a"]);
        let (_, number) = read(list.handle(Action::Select("a"))).unwrap();
        let diff = Err("no".into());
        assert!(list.finish(Done::File { number, diff }).is_none());
        let again = read(list.handle(Action::Select("a"))).unwrap();
        assert_eq!(again.0, "a");
        assert_ne!(again.1, number);
    }

    #[test]
    fn lists_load_one_at_a_time_and_only_the_open_one_follows() {
        let mut list = synced(&[pr(1, "a"), pr(2, "a"), pr(3, "a")]);
        assert_eq!(listed(list.handle(Action::Toggle(1))), Some(1));
        assert!(list.handle(Action::Toggle(2)).is_none());
        assert!(list.handle(Action::Toggle(3)).is_none());
        let next = list.finish(Done::List(at("a"), files(&["a"])));
        assert_eq!(listed(next), Some(3));
        // The late one was kept all the same.
        assert!(list.handle(Action::Toggle(1)).is_none());
        assert_eq!(list.files().len(), 1);
    }

    #[test]
    fn a_new_head_loads_again_and_keeps_the_selected_path() {
        let mut list = opened(&["a@1", "b@1"]);
        let old = load(&mut list, "b@1");
        list.handle(Action::ToggleFold(0));
        let sync = list.sync(Path::new("repo"), &[pr(1, "b")]);
        assert_eq!(listed(sync), Some(1));
        assert!(list.diff.is_none() && list.open_folds.is_empty());
        assert_eq!(list.rows, [Row::Pr(0), Row::Loading]);
        // Neither the old list nor the old file comes back.
        let diff = text("b@1");
        assert!(list.finish(Done::File { number: old, diff }).is_none());
        assert!(list.diff.is_none());
        let job = list.finish(Done::List(at("b"), files(&["a@2", "b@2"])));
        assert_eq!(read(job).unwrap().0, "b@2");
        assert_eq!(picked(&list), Some("b@2"));

        list.sync(Path::new("repo"), &[pr(1, "c")]);
        assert!(list.finish(Done::List(at("c"), files(&["a@3"]))).is_none());
        assert_eq!(picked(&list), None);
    }

    #[test]
    fn a_failed_reload_shows_its_error_and_retry_finds_the_path() {
        let mut list = opened(&["a@1"]);
        load(&mut list, "a@1");
        list.sync(Path::new("repo"), &[pr(1, "b")]);
        assert!(list.finish(Done::List(at("b"), Err("no".into()))).is_none());
        assert!(matches!(list.diff.as_deref(), Some(Err(e)) if e == "no"));
        assert_eq!(listed(list.handle(Action::Retry)), Some(1));
        assert!(list.diff.is_none());
        let job = list.finish(Done::List(at("b"), files(&["a@2"])));
        assert_eq!(read(job).unwrap().0, "a@2");
    }

    #[test]
    fn a_list_of_an_old_head_is_ignored() {
        let mut list = synced(&[pr(1, "a")]);
        list.handle(Action::Toggle(1));
        assert!(list.sync(Path::new("repo"), &[pr(1, "b")]).is_none());
        let next = list.finish(Done::List(at("a"), files(&["a"])));
        assert_eq!(listed(next), Some(1));
        assert_eq!(list.rows, [Row::Pr(0), Row::Loading]);
    }

    #[test]
    fn another_directory_or_a_gone_pull_request_drops_everything() {
        for (dir, prs) in [("other", vec![pr(1, "a")]), ("repo", vec![pr(2, "a")])] {
            let mut list = opened(&["a", "b"]);
            load(&mut list, "a");
            let (_, number) = read(list.handle(Action::Select("b"))).unwrap();
            assert!(list.sync(Path::new(dir), &prs).is_none());
            assert_eq!(list.rows, [Row::Pr(0)]);
            assert!(list.lists.is_empty() && list.selected.is_none());
            let diff = text("b");
            assert!(list.finish(Done::File { number, diff }).is_none());
            assert!(list.finish(Done::List(at("a"), files(&["a"]))).is_none());
            assert!(list.diff.is_none() && list.lists.is_empty(), "{dir}");
        }
    }

    #[test]
    fn five_lists_are_kept_and_the_last_used_ones_stay() {
        let prs: Vec<_> = (1..=6).map(|n| pr(n, "a")).collect();
        let mut list = synced(&prs);
        let open = |list: &mut List, n| {
            let job = listed(list.handle(Action::Toggle(n)));
            if job.is_some() {
                let key = ("repo".into(), n, "a".into());
                list.finish(Done::List(key, files(&["a"])));
            }
            job
        };
        for n in 1..=5 {
            assert_eq!(open(&mut list, n), Some(n));
        }
        assert_eq!(open(&mut list, 1), None);
        assert_eq!(open(&mut list, 6), Some(6));
        assert_eq!(list.lists.len(), MAX_LISTS);
        assert_eq!(open(&mut list, 1), None);
        assert_eq!(open(&mut list, 2), Some(2), "2 was used least recently");
    }

    #[test]
    fn a_file_is_shown_whole_by_its_button_and_the_toggle() {
        let mut list = opened(&["a", "b"]);
        load(&mut list, "a");
        list.handle(Action::ToggleFold(0));
        let open = |list: &mut List, item| {
            list.handle(Action::OpenWhole(item));
            (list.shows_whole(&item), list.scroll_to.is_some())
        };
        // The button on the selected file, again, and once more; the folds stay.
        for want in [(true, true), (false, false), (true, true)] {
            assert_eq!(open(&mut list, "a"), want);
            assert!(list.open_folds.contains(&0) && list.diff.is_some());
        }
        list.show();
        assert_eq!(list.scroll_to, None, "taken once the rows are there");
        list.handle(Action::ToggleWhole);
        assert!(!list.shows_whole(&"a"));
        list.handle(Action::ToggleWhole);
        // Another file is selected, and the scroll waits for its diff.
        assert_eq!(open(&mut list, "b"), (true, true));
        list.show();
        assert_eq!(
            (picked(&list), list.scroll_to.as_deref()),
            (Some("b"), Some("b"))
        );
        // Each keeps its view, and a file that is not selected shows as not on screen.
        assert!(!list.shows_whole(&"a") && list.whole.contains("a"));
        list.handle(Action::Select("a"));
        assert!(list.shows_whole(&"a") && list.scroll_to.is_none());
        assert_eq!(open(&mut list, "gone"), (false, false));
        assert_eq!(picked(&list), Some("a"));
    }

    #[test]
    fn a_reload_keeps_the_view_of_listed_files_and_another_pull_request_forgets_it() {
        let whole = || {
            let mut list = opened(&["a@1", "b@1"]);
            list.handle(Action::OpenWhole("a@1"));
            list.handle(Action::OpenWhole("b@1"));
            list
        };
        let mut list = whole();
        list.sync(Path::new("repo"), &[pr(1, "b")]);
        assert_eq!(list.whole.len(), 2, "kept while the new list loads");
        list.finish(Done::List(at("b"), files(&["b@2"])));
        assert_eq!(list.whole, HashSet::from(["b".to_string()]));
        assert!(list.shows_whole(&"b@2"));
        list.sync(Path::new("repo"), &[pr(1, "c")]);
        list.finish(Done::List(at("c"), Err("no".into())));
        assert_eq!(list.whole.len(), 1, "a failed reload drops no file");

        for leave in [Action::Toggle(2), Action::Toggle(1)] {
            let mut list = whole();
            list.handle(leave);
            assert!(list.whole.is_empty());
        }
        for (dir, prs) in [("other", [pr(1, "a")]), ("repo", [pr(2, "a")])] {
            let mut list = whole();
            list.sync(Path::new(dir), &prs);
            assert!(list.whole.is_empty(), "{dir}");
        }
    }

    #[test]
    fn folds_belong_to_the_selected_file() {
        let mut list = opened(&["a", "b"]);
        let (_, number) = read(list.handle(Action::Select("a"))).unwrap();
        let old: String = (0..60).map(|i| format!("{i}\n")).collect();
        let new = old.replace("30\n", "x\n");
        let diff = Ok(diff(Some(old.as_bytes()), Some(new.as_bytes())));
        list.finish(Done::File { number, diff });
        list.handle(Action::ToggleFold(1));
        for _ in 0..2 {
            list.handle(Action::ToggleWhole);
            assert_eq!(list.open_folds.len(), 1);
        }
        list.handle(Action::Select("b"));
        assert!(list.open_folds.is_empty());
    }

    #[test]
    fn deselecting_drops_the_diff_and_its_late_result() {
        let mut list = opened(&["a"]);
        let (_, number) = read(list.handle(Action::Select("a"))).unwrap();
        list.deselect();
        let diff = text("a");
        assert!(list.finish(Done::File { number, diff }).is_none());
        assert!(list.selected.is_none() && list.diff.is_none());
        assert_eq!(list.files().len(), 1, "the pull request stays open");
    }

    #[test]
    fn the_repository_is_named_by_the_address() {
        assert_eq!(
            repo_name("https://example.invalid/Owner/Name/pull/1"),
            "Name"
        );
        assert_eq!(repo_name(""), "");
    }
}
