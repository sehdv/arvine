//! Unsent line comments over a restart of the app: read once at the start, written after a change
//! and once more when the window closes. Messages that could not be pasted are not kept.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arvine_mux::flatten_line;
use arvine_mux::workspace::WorkspaceManager;
use gpui::Context;

use super::code_peek_diff::{Loaded as Diff, Row};
use super::ArvineView;
use crate::comment_store::{self, quote_matches, Holder, Loaded, Saved};
use crate::line_comments::{Comment, LineComments, Side};

/// How long closing the window waits for the last save.
const CLOSE_WAIT: Duration = Duration::from_millis(500);

/// Line comments of held reviews, by review id and file path.
type Held = BTreeMap<(u64, String), LineComments>;

/// What is on disk, shared by the saves off the UI thread.
#[derive(Debug, Default)]
struct Writer {
    seq: u64,
    done: Vec<Saved>,
}

#[derive(Debug, Default)]
pub(super) struct Keeper {
    /// The file was read and its comments taken back. Nothing is saved before.
    loaded: bool,
    /// The file could not be read or set aside, so it is never written.
    blocked: bool,
    /// Comments of reviews that have not come yet.
    waiting: Vec<Saved>,
    /// Put back comments still to be found in their review's diff.
    unplaced: BTreeSet<(u64, String)>,
    /// The comments as last seen, for the time of their first save.
    known: Vec<Saved>,
    /// The list last handed to a save.
    tried: Vec<Saved>,
    seq: u64,
    writer: Arc<Mutex<Writer>>,
    told_failed: bool,
    told_left_out: bool,
}

/// The file's comments, and whether it must be left alone.
fn read(home: &Path) -> (Loaded, bool) {
    let loaded = comment_store::load(home);
    // A damaged file that was moved aside is gone.
    let there = || {
        let found = std::fs::symlink_metadata(home.join("comments.json"));
        !matches!(found, Err(e) if e.kind() == ErrorKind::NotFound)
    };
    let blocked = loaded.problem.is_some() && there();
    (loaded, blocked)
}

fn sort(list: &mut [Saved]) {
    list.sort_by(|a, b| {
        let key = |s: &Saved| {
            let side = s.side == Side::New;
            (s.holder == Holder::Review, s.line, side, s.saved_at)
        };
        (&a.repo, &a.file, key(a), &a.text, &a.quoted).cmp(&(
            &b.repo,
            &b.file,
            key(b),
            &b.text,
            &b.quoted,
        ))
    });
}

/// Gives each comment without a time the one it had before, else `now`.
fn stamp(list: &mut [Saved], known: &[Saved], now: u64) {
    let mut left: Vec<&Saved> = known.iter().collect();
    // Those with a time keep their own entry.
    for saved in list.iter().filter(|s| s.saved_at != 0) {
        if let Some(found) = left.iter().position(|k| *k == saved) {
            left.remove(found);
        }
    }
    // Equal comments can have different times, so the one on its saved line comes first.
    for on_its_line in [true, false] {
        for saved in list.iter_mut().filter(|s| s.saved_at == 0) {
            let its = |k: &&Saved| {
                (k.holder, &k.repo, &k.file, k.side)
                    == (saved.holder, &saved.repo, &saved.file, saved.side)
                    && (&k.quoted, &k.text) == (&saved.quoted, &saved.text)
                    && (!on_its_line || k.line == saved.line)
            };
            if let Some(found) = left.iter().position(its) {
                saved.saved_at = left.remove(found).saved_at;
            }
        }
    }
    for saved in list.iter_mut().filter(|s| s.saved_at == 0) {
        saved.saved_at = now;
    }
}

/// A file's comments as they would be saved now, the open input included.
fn finished(comments: &LineComments) -> Vec<Comment> {
    let mut list = comments.list().to_vec();
    if let Some((at, typed)) = comments.draft() {
        let mut one = LineComments::default();
        one.add(typed.clone(), 0);
        // An emptied input has not removed its comment yet.
        match (at, one.take().pop()) {
            (Some(at), Some(typed)) => list[at] = typed,
            (None, Some(typed)) => list.push(typed),
            (_, None) => {}
        }
    }
    list
}

/// Each comment on the nearest row of its side with its text, the one above on a tie; without
/// such a row it is "line changed".
fn on_rows(comments: &[Comment], rows: &[Row]) -> LineComments {
    let mut placed = LineComments::default();
    for comment in comments {
        let side = rows.iter().filter_map(|(old, new)| match comment.side {
            // The old side of an unchanged line takes no comment.
            Side::Old => old.as_ref().filter(|cell| cell.changed),
            Side::New => new.as_ref(),
        });
        let found = side
            .filter(|cell| quote_matches(&cell.text, &comment.quoted))
            .map(|cell| cell.line as usize)
            .min_by_key(|&line| (line.abs_diff(comment.line), line));
        let comment = Comment {
            line: found.unwrap_or(comment.line),
            lost: found.is_none(),
            ..comment.clone()
        };
        placed.add(comment, 0);
    }
    placed
}

/// Saves unless a newer list was saved already or the file holds this one.
fn write(writer: &Mutex<Writer>, seq: u64, home: &Path, list: Vec<Saved>) -> Result<usize, String> {
    let mut writer = writer.lock().unwrap_or_else(|e| e.into_inner());
    if seq < writer.seq {
        return Ok(0);
    }
    writer.seq = seq;
    if list == writer.done {
        return Ok(0);
    }
    let left_out = comment_store::save(home, &list)?;
    writer.done = list;
    Ok(left_out)
}

/// The last save, waited for no longer than [`CLOSE_WAIT`].
fn write_last(writer: Arc<Mutex<Writer>>, seq: u64, home: PathBuf, list: Vec<Saved>) {
    let (done, wait) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = write(&writer, seq, &home, list);
        let _ = done.send(());
    });
    let _ = wait.recv_timeout(CLOSE_WAIT);
}

impl Keeper {
    /// Takes what was read and returns the comments of the Edits screen.
    fn start(&mut self, mut comments: Vec<Saved>, blocked: bool) -> Vec<Saved> {
        sort(&mut comments);
        self.loaded = true;
        self.blocked = blocked;
        self.known.clone_from(&comments);
        self.tried.clone_from(&comments);
        self.writer = Arc::new(Mutex::new(Writer {
            seq: 0,
            done: comments.clone(),
        }));
        let (edits, waiting) = comments.into_iter().partition(|s| s.holder == Holder::Edit);
        self.waiting = waiting;
        edits
    }

    /// Puts the waiting comments of the queued reviews back; true if any.
    fn put_back(&mut self, held: &mut Held, mgr: &WorkspaceManager) -> bool {
        let mut any = false;
        for review in mgr.reviews() {
            for file in &review.files {
                let waiting = std::mem::take(&mut self.waiting).into_iter();
                let (here, rest): (Vec<_>, Vec<_>) =
                    waiting.partition(|s| s.repo == review.cwd && s.file == file.path);
                self.waiting = rest;
                if here.is_empty() {
                    continue;
                }
                let key = (review.id, file.path.clone());
                let comments = held.entry(key.clone()).or_default();
                let among = comments.count();
                for saved in here {
                    let comment = Comment {
                        side: saved.side,
                        line: saved.line,
                        quoted: saved.quoted,
                        text: saved.text,
                        lost: false,
                    };
                    comments.add(comment, among);
                }
                self.unplaced.insert(key);
                any = true;
            }
        }
        any
    }

    /// Finds the put back comments of review `id` in its loaded diff; true if any.
    fn place(&mut self, held: &mut Held, id: u64, diff: &Diff) -> bool {
        let mut any = false;
        self.unplaced.retain(|key| {
            if key.0 != id {
                return true;
            }
            let Some(comments) = held.get_mut(key) else {
                return false;
            };
            // An open input is not closed under the user's hands.
            if comments.draft().is_some() {
                return true;
            }
            // A file the diff does not have has no row, so its comments are "line changed".
            let rows = diff.files.get(&key.1).map_or(&[][..], |file| &file.rows);
            *comments = on_rows(comments.list(), rows);
            any = true;
            false
        });
        any
    }

    /// The list to save, if it changed since the last one.
    fn next(
        &mut self,
        edits: Vec<Saved>,
        held: &Held,
        mgr: &WorkspaceManager,
    ) -> Option<(u64, Vec<Saved>)> {
        if !self.loaded || self.blocked {
            return None;
        }
        let mut list = edits;
        list.extend(self.waiting.iter().cloned());
        for ((id, path), comments) in held {
            // Without its review it is about to become an unsent message.
            let Some(review) = mgr.review(*id) else {
                continue;
            };
            list.extend(finished(comments).into_iter().map(|c| Saved {
                holder: Holder::Review,
                repo: review.cwd.clone(),
                file: path.clone(),
                side: c.side,
                line: c.line,
                text: c.text,
                quoted: c.quoted,
                saved_at: 0,
            }));
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        stamp(&mut list, &self.known, now);
        sort(&mut list);
        self.known.clone_from(&list);
        if list == self.tried {
            return None;
        }
        self.tried.clone_from(&list);
        self.seq += 1;
        Some((self.seq, list))
    }

    /// The list for the save at the close, also one handed over before: that save may still be
    /// on its way, or have failed.
    fn last(
        &mut self,
        edits: Vec<Saved>,
        held: &Held,
        mgr: &WorkspaceManager,
    ) -> Option<(u64, Vec<Saved>)> {
        if !self.loaded || self.blocked {
            return None;
        }
        self.tried.clear();
        let next = self.next(edits, held, mgr);
        // An empty list equals the cleared one, and may still have a file to remove.
        Some(next.unwrap_or((self.seq + 1, Vec::new())))
    }

    /// The line to show for a save's result; each kind once until it is over.
    fn report(&mut self, done: Result<usize, String>) -> Option<String> {
        match done {
            Err(why) => {
                let said = std::mem::replace(&mut self.told_failed, true);
                (!said).then(|| flatten_line(&format!("Comments not saved: {why}")))
            }
            Ok(left_out) => {
                self.told_failed = false;
                let said = std::mem::replace(&mut self.told_left_out, left_out > 0);
                (!said && left_out > 0)
                    .then(|| format!("Comments: {left_out} too many or too long to be saved"))
            }
        }
    }
}

impl ArvineView {
    /// Reads the saved comments off the UI thread, and saves once more when the window closes.
    pub(super) fn start_keeping_comments(&mut self, cx: &mut Context<Self>) {
        cx.on_release(|view, _| view.keep_comments_on_close())
            .detach();
        let home = self.home.clone();
        cx.spawn(async move |view, cx| {
            let (loaded, blocked) = cx
                .background_executor()
                .spawn(async move { read(&home) })
                .await;
            let _ = view.update(cx, |this, cx| {
                let edits = this.keeper.start(loaded.comments, blocked);
                this.wiring.edits.review.take_back(edits);
                if let Some(problem) = loaded.problem {
                    this.comment_notice(problem);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// On the 2 s tick: puts back the comments of new reviews and saves a change.
    pub(super) fn keep_comments(&mut self, cx: &mut Context<Self>) {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let peek = &mut self.wiring.code_peek;
        let mut changed = self.keeper.put_back(&mut peek.held, &mgr);
        if let (Some(id), Some(Ok(diff))) = (peek.review_id, &peek.diff) {
            changed |= self.keeper.place(&mut peek.held, id, diff);
        }
        let edits = self.wiring.edits.review.unsent();
        let next = self.keeper.next(edits, &peek.held, &mgr);
        drop(mgr);
        if changed {
            cx.notify();
        }
        let Some((seq, list)) = next else {
            return;
        };
        let (writer, home) = (Arc::clone(&self.keeper.writer), self.home.clone());
        cx.spawn(async move |view, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { write(&writer, seq, &home, list) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if let Some(line) = this.keeper.report(done) {
                    this.comment_notice(line);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn keep_comments_on_close(&mut self) {
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let edits = self.wiring.edits.review.unsent();
        let next = self.keeper.last(edits, &self.wiring.code_peek.held, &mgr);
        drop(mgr);
        let Some((seq, list)) = next else {
            return;
        };
        write_last(
            Arc::clone(&self.keeper.writer),
            seq,
            self.home.clone(),
            list,
        );
    }

    fn comment_notice(&mut self, line: String) {
        let peek = &mut self.wiring.code_peek;
        peek.status = Some(line.clone());
        peek.notice = Some(line);
    }
}

#[cfg(test)]
mod tests {
    use arvine_mux::review::{PendingReview, ReviewFile, ReviewKind};
    use arvine_mux::text_diff::{diff, FileDiff, TextDiff};

    use super::super::code_peek::{Action, CodePeekState};
    use super::super::code_peek_diff::{Cell, Change, FileView};
    use super::*;
    use crate::edit_review::EditReview;

    fn saved(holder: Holder, repo: &Path, file: &str, line: usize, text: &str) -> Saved {
        Saved {
            holder,
            repo: repo.into(),
            file: file.into(),
            side: Side::New,
            line,
            text: text.into(),
            quoted: "q".into(),
            saved_at: 0,
        }
    }

    fn review(mgr: &mut WorkspaceManager, cwd: &Path, argv: &str, files: &[&str]) -> u64 {
        let (ws_id, pane_id) = mgr.create_workspace("w".to_string(), cwd.to_path_buf());
        mgr.queue_review(PendingReview {
            id: 0,
            ws_id,
            pane_id,
            cwd: cwd.to_path_buf(),
            kind: ReviewKind::GitCommit,
            argv: vec![argv.to_string()],
            files: files
                .iter()
                .map(|p| ReviewFile {
                    path: (*p).to_string(),
                })
                .collect(),
            snapshot: String::new(),
            verdicts: BTreeMap::new(),
        })
    }

    fn texts(list: &[Saved]) -> Vec<&str> {
        list.iter().map(|s| s.text.as_str()).collect()
    }

    fn comment(line: usize, text: &str) -> Comment {
        Comment {
            side: Side::New,
            line,
            quoted: "q".into(),
            text: text.into(),
            lost: false,
        }
    }

    #[test]
    fn nothing_is_saved_before_the_load_or_over_an_unread_file() {
        let mgr = WorkspaceManager::new();
        let one = vec![saved(Holder::Edit, Path::new("r"), "a", 1, "t")];
        for (loaded, blocked, saves) in [
            (false, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            let mut keeper = Keeper::default();
            if loaded {
                keeper.start(Vec::new(), blocked);
            }
            let next = keeper.next(one.clone(), &Held::new(), &mgr);
            assert_eq!(next.is_some(), saves, "{loaded} {blocked}");
        }
    }

    #[test]
    fn only_a_change_is_saved_and_a_first_time_is_kept() {
        let mgr = WorkspaceManager::new();
        let r = Path::new("r");
        let old = Saved {
            saved_at: 7,
            ..saved(Holder::Edit, r, "a", 1, "t")
        };
        let mut keeper = Keeper::default();
        let edits = keeper.start(vec![old.clone()], false);
        let none = Held::new();
        assert_eq!(keeper.next(edits.clone(), &none, &mgr), None);
        // Without its time, moved to another line: still the same comment.
        let moved = saved(Holder::Edit, r, "a", 4, "t");
        let new = saved(Holder::Edit, r, "a", 2, "u");
        let (seq, list) = keeper
            .next(vec![moved.clone(), new.clone()], &none, &mgr)
            .unwrap();
        assert_eq!(seq, 1);
        assert_eq!(texts(&list), ["u", "t"]);
        assert_eq!(list[1].saved_at, 7);
        let first = list[0].saved_at;
        assert!(first > 7);
        keeper.known[0].saved_at = 9;
        assert_eq!(
            keeper
                .next(vec![moved, new.clone()], &none, &mgr)
                .unwrap()
                .1[0]
                .saved_at,
            9
        );
        // Deleted comments leave, and the last one empties the list.
        assert_eq!(keeper.next(Vec::new(), &none, &mgr).unwrap().1, []);
        assert_eq!(keeper.next(Vec::new(), &none, &mgr), None);
    }

    #[test]
    fn a_review_gets_back_only_its_own_comments_once() {
        let (here, there) = (Path::new("here"), Path::new("there"));
        let mut mgr = WorkspaceManager::new();
        let mut keeper = Keeper::default();
        // As loaded: every comment has its time.
        let stored = |repo: &Path, file: &str, line, text: &str| Saved {
            saved_at: 7,
            ..saved(Holder::Review, repo, file, line, text)
        };
        keeper.start(
            vec![
                stored(here, "a", 1, "mine"),
                stored(here, "a", 2, "typed"),
                stored(here, "gone", 1, "no file"),
                stored(there, "a", 1, "elsewhere"),
            ],
            false,
        );
        let mut held = Held::new();
        assert!(!keeper.put_back(&mut held, &mgr));
        let one = review(&mut mgr, here, "one", &["a", "b"]);
        let two = review(&mut mgr, here, "two", &["a"]);
        held.entry((one, "a".into()))
            .or_default()
            .add(comment(2, "typed"), 0);
        assert!(keeper.put_back(&mut held, &mgr));
        assert!(!keeper.put_back(&mut held, &mgr));
        assert_eq!(held.len(), 1);
        assert_eq!(held[&(one, "a".to_string())].count(), 2);
        assert!(!held.contains_key(&(two, "a".to_string())));
        assert_eq!(texts(&keeper.waiting), ["no file", "elsewhere"]);
        // Placed, waiting and unseen ones are all still in the file.
        assert_eq!(keeper.next(Vec::new(), &held, &mgr), None);
        // A sent or deleted one leaves it.
        held.clear();
        let (_, list) = keeper.next(Vec::new(), &held, &mgr).unwrap();
        assert_eq!(texts(&list), ["no file", "elsewhere"]);
    }

    fn cell(line: u32, text: &str, changed: bool) -> Option<Cell> {
        Some(Cell {
            line,
            text: text.into(),
            changed,
            cut: false,
        })
    }

    #[test]
    fn a_put_back_comment_moves_to_the_nearest_row_with_its_text() {
        let rows: Vec<Row> = vec![
            (cell(1, "q", false), cell(2, "q", false)),
            (cell(5, "q", true), cell(6, "x", true)),
            (None, cell(10, "q", true)),
        ];
        // (side, saved line, quoted, line after, lost)
        let table = [
            (Side::New, 2, "q", 2, false),
            (Side::New, 1, "q", 2, false),
            (Side::New, 6, "q", 2, false),
            (Side::New, 7, "q", 10, false),
            (Side::Old, 1, "q", 5, false),
            (Side::New, 6, "x", 6, false),
            (Side::Old, 6, "x", 6, true),
            (Side::New, 4, "nowhere", 4, true),
        ];
        for (side, line, quoted, to, lost) in table {
            let before = Comment {
                side,
                quoted: quoted.into(),
                ..comment(line, "t")
            };
            let after = on_rows(&[before], &rows);
            let got = &after.list()[0];
            assert_eq!((got.line, got.lost), (to, lost), "{side:?} {line} {quoted}");
        }
    }

    #[test]
    fn placing_waits_for_the_diff_of_its_review_and_an_open_input() {
        let mut mgr = WorkspaceManager::new();
        let cwd = Path::new("r");
        let id = review(&mut mgr, cwd, "one", &["a"]);
        let mut keeper = Keeper::default();
        keeper.start(vec![saved(Holder::Review, cwd, "a", 9, "t")], false);
        let mut held = Held::new();
        keeper.put_back(&mut held, &mgr);
        let mut diff = Diff::default();
        let mut file = FileView::stub(Change::Modified, None);
        file.rows = vec![(None, cell(3, "q", true))];
        diff.files.insert("a".into(), file);
        let key = (id, "a".to_string());
        assert!(!keeper.place(&mut held, id + 1, &diff));
        held.get_mut(&key).unwrap().start(Side::New, 1, "z");
        assert!(!keeper.place(&mut held, id, &diff));
        held.get_mut(&key).unwrap().save();
        assert!(keeper.place(&mut held, id, &diff));
        assert_eq!(held[&key].list()[0].line, 3);
        assert!(!keeper.place(&mut held, id, &diff));
    }

    #[test]
    fn edits_and_a_review_come_back_from_a_real_home() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let repo = Path::new("repo");
        let mut mgr = WorkspaceManager::new();
        let id = review(&mut mgr, repo, "one", &["a"]);
        let mut peek = CodePeekState::default();
        peek.open(mgr.review(id).unwrap());
        let start = Action::Comment {
            side: Side::New,
            line: 3,
            quoted: "q".into(),
        };
        peek.handle(&mut mgr, start, home);
        // Still being typed.
        peek.key("x", Some("held"), false, false);
        let mut edits = EditReview::new(false, false);
        edits.take_back(vec![saved(Holder::Edit, repo, "e", 1, "edit")]);
        let mut keeper = Keeper::default();
        let (loaded, blocked) = read(home);
        keeper.start(loaded.comments, blocked);
        let (seq, list) = keeper.next(edits.unsent(), &peek.held, &mgr).unwrap();
        assert_eq!(write(&keeper.writer, seq, home, list), Ok(0));

        let (loaded, blocked) = read(home);
        assert_eq!((loaded.problem.as_deref(), blocked), (None, false));
        let mut keeper = Keeper::default();
        let mut edits = EditReview::new(false, false);
        edits.take_back(keeper.start(loaded.comments, blocked));
        assert_eq!(texts(&edits.unsent()), ["edit"]);
        let mut mgr = WorkspaceManager::new();
        let id = review(&mut mgr, repo, "again", &["a"]);
        let mut held = Held::new();
        keeper.put_back(&mut held, &mgr);
        assert_eq!(held[&(id, "a".to_string())].list()[0].text, "held");
        assert_eq!(keeper.next(edits.unsent(), &held, &mgr), None);
    }

    #[test]
    fn a_file_is_left_alone_unless_it_was_read_or_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("comments.json");
        assert!(!read(dir.path()).1);
        std::fs::write(&file, b"not json").unwrap();
        let (loaded, blocked) = read(dir.path());
        assert!(loaded.problem.is_some() && !blocked);
        std::fs::create_dir(&file).unwrap();
        let (loaded, blocked) = read(dir.path());
        assert!(loaded.problem.is_some() && blocked);
    }

    #[test]
    fn an_older_save_never_lands_over_a_newer_one_and_closing_does_not_wait_long() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let one = |text| vec![saved(Holder::Edit, Path::new("r"), "a", 1, text)];
        let stored = || {
            let list = comment_store::load(&home).comments;
            list.into_iter().map(|s| s.text).collect::<Vec<_>>()
        };
        let writer = Arc::new(Mutex::new(Writer::default()));
        write_last(Arc::clone(&writer), 2, home.clone(), one("new"));
        assert_eq!(write(&writer, 1, &home, one("old")), Ok(0));
        assert_eq!(stored(), ["new"]);
        let busy = writer.lock().unwrap();
        let started = std::time::Instant::now();
        write_last(Arc::clone(&writer), 3, home.clone(), one("late"));
        let waited = started.elapsed();
        assert!(
            waited >= CLOSE_WAIT && waited < CLOSE_WAIT * 4,
            "{waited:?}"
        );
        drop(busy);
    }

    #[test]
    fn a_failed_save_is_tried_at_the_next_change_and_told_once() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("comments.json");
        std::fs::create_dir(&blocker).unwrap();
        let mgr = WorkspaceManager::new();
        let mut keeper = Keeper::default();
        keeper.start(Vec::new(), false);
        let run = |keeper: &mut Keeper, text| {
            let list = vec![saved(Holder::Edit, Path::new("r"), "a", 1, text)];
            let (seq, list) = keeper.next(list, &Held::new(), &mgr)?;
            let done = write(&keeper.writer, seq, dir.path(), list);
            Some((done.is_ok(), keeper.report(done).is_some()))
        };
        assert_eq!(run(&mut keeper, "a"), Some((false, true)));
        assert_eq!(run(&mut keeper, "a"), None);
        assert_eq!(run(&mut keeper, "b"), Some((false, false)));
        std::fs::remove_dir(&blocker).unwrap();
        assert_eq!(run(&mut keeper, "c"), Some((true, false)));
        for (left_out, told) in [(2, true), (3, false), (0, false), (1, true)] {
            assert_eq!(keeper.report(Ok(left_out)).is_some(), told, "{left_out}");
        }
    }

    type Diffed = (Vec<Row>, TextDiff);

    /// The rows a diff of `old` and `new` puts on screen, and the diff itself.
    fn diffed(old: &str, new: &str) -> Diffed {
        let FileDiff::Text(text) = diff(Some(old.as_bytes()), Some(new.as_bytes())) else {
            panic!("no text diff of {old:?} {new:?}");
        };
        let rows = (0..)
            .map_while(|i| text.pair(i))
            .map(|(before, after, changed)| {
                let side = |line: Option<&arvine_mux::text_diff::Line>| {
                    line.and_then(|l| cell(l.number as u32, &l.text, changed))
                };
                (side(before), side(after))
            })
            .collect();
        (rows, text)
    }

    #[test]
    fn keep_comments_places_like_a_reload_of_a_pending_file() {
        let mut files = vec![String::new()];
        for start in 0..13 {
            for line in ["a", "b", "c"] {
                files.push(format!("{}{line}\n", files[start]));
            }
        }
        let mut comments = Vec::new();
        for side in [Side::Old, Side::New] {
            for line in 1..=4 {
                for quoted in ["a", "b", "c", "z"] {
                    comments.push(Comment {
                        side,
                        line,
                        quoted: quoted.into(),
                        text: format!("{}", comments.len()),
                        lost: false,
                    });
                }
            }
        }
        let mut cases = 0;
        for old in &files {
            for new in &files {
                let (rows, diff) = diffed(old, new);
                let mut followed = LineComments::default();
                comments.iter().for_each(|c| followed.add(c.clone(), 0));
                followed.follow(&diff);
                let placed = on_rows(&comments, &rows);
                assert_eq!(placed.list(), followed.list(), "{old:?} {new:?}");
                cases += 1;
            }
        }
        assert_eq!(cases, 1600);
    }

    #[test]
    fn keep_comments_without_their_file_in_the_diff_are_line_changed() {
        let mut mgr = WorkspaceManager::new();
        let cwd = Path::new("r");
        let id = review(&mut mgr, cwd, "one", &["a"]);
        let mut keeper = Keeper::default();
        keeper.start(vec![saved(Holder::Review, cwd, "a", 9, "t")], false);
        let mut held = Held::new();
        keeper.put_back(&mut held, &mgr);
        assert!(keeper.place(&mut held, id, &Diff::default()));
        assert!(held[&(id, "a".to_string())].list()[0].lost);
    }

    /// Ticks, saves, restarts and lets the review come again: nothing is written a second time.
    fn restarted(list: &[Saved], case: &str) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        comment_store::save(home, list).unwrap();
        let bytes = std::fs::read(home.join("comments.json")).unwrap();
        let (loaded, blocked) = read(home);
        let mut keeper = Keeper::default();
        let mut edits = EditReview::new(false, false);
        edits.take_back(keeper.start(loaded.comments, blocked));
        let mut mgr = WorkspaceManager::new();
        let mut held = Held::new();
        for tick in 0..2 {
            let next = keeper.next(edits.unsent(), &held, &mgr);
            assert_eq!(next, None, "{case}, tick {tick}");
        }
        review(&mut mgr, Path::new(REPO), "one", &[FILE, "a"]);
        keeper.put_back(&mut held, &mgr);
        assert!(keeper.waiting.is_empty(), "{case}");
        for tick in 0..2 {
            let next = keeper.next(edits.unsent(), &held, &mgr);
            assert_eq!(next, None, "{case}, back, tick {tick}");
        }
        if let Some((seq, list)) = keeper.last(edits.unsent(), &held, &mgr) {
            assert_eq!(write(&keeper.writer, seq, home, list), Ok(0), "{case}");
        }
        let after = std::fs::read(home.join("comments.json")).unwrap();
        assert_eq!(after, bytes, "{case}");
    }

    const REPO: &str = r"C:\work\re po";
    const FILE: &str = "dir/é 世.rs";

    #[test]
    fn keep_comments_of_any_shape_are_not_written_again_after_a_restart() {
        let long = "z".repeat(300);
        let mut all = Vec::new();
        for holder in [Holder::Edit, Holder::Review] {
            for side in [Side::Old, Side::New] {
                for (line, text) in [(1, "t"), (500, "é ü 世 `q`: x"), (7, long.as_str())] {
                    for quoted in ["q", "", "\t  in  ", long.as_str()] {
                        for saved_at in [0, 1_700_000_000] {
                            let recent = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap()
                                .as_secs();
                            let one = Saved {
                                side,
                                quoted: quoted.into(),
                                saved_at: if saved_at == 0 { 0 } else { recent - 100 },
                                ..saved(holder, Path::new(REPO), FILE, line, text)
                            };
                            restarted(std::slice::from_ref(&one), &format!("{one:?}"));
                            all.push(one);
                        }
                    }
                }
            }
        }
        assert_eq!(all.len(), 96);
        // All together. The Edits screen takes two that differ only in time as one, a review
        // keeps both.
        all.retain(|c| c.holder == Holder::Review || c.saved_at == 0);
        assert_eq!(all.len(), 72);
        restarted(&all, "all");
    }

    #[test]
    fn keep_comments_save_an_open_input_as_closing_it_would() {
        let typed = |keys: &[&str], existing: bool| {
            let mut comments = LineComments::default();
            if existing {
                comments.add(comment(1, "ab"), 0);
            }
            comments.add(comment(2, "other"), 0);
            comments.start(Side::New, if existing { 1 } else { 3 }, "q");
            for key in keys {
                let typed = (*key != "backspace").then_some(*key);
                comments.key(key, typed, false, false);
            }
            comments
        };
        let all: [&[&str]; 5] = [
            &[],
            &["x"],
            &[" "],
            &["backspace"],
            &["backspace", "backspace"],
        ];
        for keys in all {
            for existing in [false, true] {
                let open = typed(keys, existing);
                let mut closed = typed(keys, existing);
                // An emptied input has not removed its comment yet.
                let emptied = closed.save().is_some();
                let want = if emptied {
                    typed(&[], existing).list().to_vec()
                } else {
                    closed.list().to_vec()
                };
                assert_eq!(finished(&open), want, "{keys:?} {existing}");
            }
        }
    }

    #[test]
    fn keep_comments_leave_a_file_alone_that_could_not_be_used() {
        let big = vec![b' '; (1 << 20) + 1];
        // (what is there, whether it may be written)
        type Setup<'a> = (&'a str, &'a dyn Fn(&Path), bool);
        let table: [Setup; 5] = [
            ("nothing", &|_| {}, true),
            (
                "damaged",
                &|home| std::fs::write(home.join("comments.json"), "{").unwrap(),
                true,
            ),
            (
                "too large",
                &|home| std::fs::write(home.join("comments.json"), &big).unwrap(),
                true,
            ),
            (
                "a folder",
                &|home| std::fs::create_dir(home.join("comments.json")).unwrap(),
                false,
            ),
            (
                "damaged and stuck",
                &|home| {
                    std::fs::write(home.join("comments.json"), "{").unwrap();
                    std::fs::create_dir_all(home.join("comments.json.damaged/full")).unwrap();
                },
                false,
            ),
        ];
        for (name, setup, writes) in table {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path();
            setup(home);
            let (loaded, blocked) = read(home);
            let before = std::fs::read(home.join("comments.json")).ok();
            let mut keeper = Keeper::default();
            keeper.start(loaded.comments, blocked);
            let mgr = WorkspaceManager::new();
            let one = vec![saved(Holder::Edit, Path::new("r"), "a", 1, "t")];
            let tick = keeper.next(one.clone(), &Held::new(), &mgr);
            assert_eq!(tick.is_some(), writes, "{name}");
            let last = keeper.last(one, &Held::new(), &mgr);
            assert_eq!(last.is_some(), writes, "{name}, close");
            if let Some((seq, list)) = last {
                assert_eq!(write(&keeper.writer, seq, home, list), Ok(0), "{name}");
            }
            let after = std::fs::read(home.join("comments.json")).ok();
            assert_eq!(after != before, writes, "{name}");
        }
    }

    #[test]
    fn keep_comments_write_at_the_close_what_is_not_on_disk() {
        let mgr = WorkspaceManager::new();
        let none = Held::new();
        let list = |texts: &[&str]| -> Vec<Saved> {
            texts
                .iter()
                .map(|t| saved(Holder::Edit, Path::new("r"), "a", 1, t))
                .collect()
        };
        /// Loaded from disk, at a tick whose save never ran, at the close.
        type Close<'a> = (&'a [&'a str], Option<&'a [&'a str]>, &'a [&'a str]);
        let table: [Close; 7] = [
            (&[], None, &[]),
            (&["a"], None, &["a"]),
            (&[], None, &["a"]),
            (&["a"], None, &[]),
            (&[], Some(&["a"]), &["a"]),
            (&["a"], Some(&[]), &[]),
            (&["a"], Some(&["a", "b"]), &["a"]),
        ];
        for (disk, tick, close) in table {
            let case = format!("{disk:?} {tick:?} {close:?}");
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path();
            comment_store::save(home, &list(disk)).unwrap();
            let mut keeper = Keeper::default();
            assert_eq!(keeper.last(list(close), &none, &mgr), None, "{case}");
            let (loaded, blocked) = read(home);
            keeper.start(loaded.comments, blocked);
            if let Some(tick) = tick {
                assert!(keeper.next(list(tick), &none, &mgr).is_some(), "{case}");
            }
            let (seq, last) = keeper.last(list(close), &none, &mgr).unwrap();
            write_last(Arc::clone(&keeper.writer), seq, home.into(), last);
            let stored = comment_store::load(home).comments;
            assert_eq!(texts(&stored), close, "{case}");
        }
    }

    #[test]
    fn keep_comments_end_with_the_newest_list_whatever_order_saves_run_in() {
        let dir = tempfile::tempdir().unwrap();
        let writer = Arc::new(Mutex::new(Writer::default()));
        for round in 0..20 {
            std::thread::scope(|scope| {
                for seq in 1..=8 {
                    let (writer, home) = (&writer, dir.path());
                    let text = format!("{}", round * 8 + seq);
                    let list = vec![saved(Holder::Edit, Path::new("r"), "a", 1, &text)];
                    scope.spawn(move || write(writer, round * 8 + seq, home, list).unwrap());
                }
            });
            let stored = comment_store::load(dir.path()).comments;
            assert_eq!(texts(&stored), [format!("{}", round * 8 + 8)]);
        }
    }

    #[test]
    fn keep_comments_line_stays_over_another_review_until_an_action_replaces_it() {
        let mut mgr = WorkspaceManager::new();
        let id = review(&mut mgr, Path::new("r"), "one", &["a"]);
        let said = || Some("Comments not saved: x".to_string());
        // (status, notice, status after opening a review)
        let table = [
            (said(), said(), said()),
            (Some("Review #1 approved".into()), said(), None),
            (Some("Review #1 approved".into()), None, None),
            (None, said(), None),
            (None, None, None),
        ];
        for (status, notice, after) in table {
            let mut peek = CodePeekState {
                status: status.clone(),
                notice: notice.clone(),
                ..CodePeekState::default()
            };
            for _ in 0..2 {
                peek.open(mgr.review(id).unwrap());
                assert_eq!(peek.status, after, "{status:?} {notice:?}");
                assert_eq!(peek.notice, notice);
            }
        }
    }
}
