//! Loaded comments go back to their place, and the unsent ones can be listed for saving.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arvine::comment_store::{load, save, Holder, Saved};
use arvine::edit_review::{run, Act, Action, EditReview, Job};
use arvine::line_comments::{Comment, Side};
use arvine_mux::edits::{EditContext, EditStore};
use tempfile::TempDir;

/// Line 2 is changed, so it is on the old side too.
const OLD: &str = "a\nwas\n}\nb\n}\n";
const NEW: &str = "a\nis\n}\nb\n}\n";

struct Fixture {
    dir: TempDir,
    store: EditStore,
    review: EditReview,
}

fn context() -> EditContext {
    EditContext {
        agent: "claude".into(),
        workspace: Default::default(),
        pane: Default::default(),
    }
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for repo in ["one", "two"] {
            fs::create_dir_all(dir.path().join(repo).join(".git")).unwrap();
        }
        let store = EditStore::new(&dir.path().join("home"), Duration::from_secs(20));
        let review = EditReview::new(true, true);
        Self { dir, store, review }
    }

    fn edit(&self, repo: &str, file: &str, new: &[u8]) {
        let path = self.dir.path().join(repo).join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if !path.exists() {
            fs::write(&path, OLD).unwrap();
        }
        self.store.begin_edit(&context(), &path).unwrap();
        fs::write(&path, new).unwrap();
        self.store.finish_edit(&context(), &path).unwrap();
    }

    fn drive(&mut self, jobs: Vec<Job>) {
        let mut queue = VecDeque::from(jobs);
        while let Some(job) = queue.pop_front() {
            let done = run(job, &self.store);
            queue.extend(self.review.finish(done));
        }
    }

    fn act(&mut self, action: Action) {
        let jobs = self.review.handle(action);
        self.drive(jobs);
    }

    fn id(&self, file: &str) -> String {
        let r = &self.review;
        let mut all = r.pending.iter().chain(&r.accepted).chain(&r.rejected);
        all.find(|f| f.path == file).unwrap().item.id.clone()
    }

    /// The root the entries of a repository carry.
    fn root(&self, repo: &str) -> PathBuf {
        let real = fs::canonicalize(self.dir.path().join(repo)).unwrap();
        let r = &self.review;
        let listed = r.pending.iter().map(|f| f.item.root.clone());
        listed
            .into_iter()
            .find(|root| fs::canonicalize(root).unwrap() == real)
            .unwrap_or(real)
    }

    fn list(&self, file: &str) -> Vec<(Side, usize, String, bool)> {
        let comments = self.review.comments(&self.id(file));
        let list = comments.map_or(&[][..], |c| c.list());
        list.iter()
            .map(|c: &Comment| (c.side, c.line, c.text.clone(), c.lost))
            .collect()
    }

    fn key(&mut self, key: &str, typed: Option<&str>) {
        assert!(self.review.comment_key(key, typed, false, false));
    }

    fn write(&mut self, file: &str, line: usize, quoted: &str, text: &str) {
        let id = self.id(file);
        self.review.start_comment(&id, Side::New, line, quoted);
        for c in text.chars() {
            self.key("x", Some(&c.to_string()));
        }
        self.key("enter", None);
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn saved(repo: &Path, file: &str, side: Side, line: usize, quoted: &str, text: &str) -> Saved {
    Saved {
        holder: Holder::Edit,
        repo: repo.into(),
        file: file.into(),
        side,
        line,
        text: text.into(),
        quoted: quoted.into(),
        saved_at: now() - 1000,
    }
}

/// One loaded file "f" in repository "one", and that repository's root.
fn loaded(new: &[u8]) -> (Fixture, PathBuf) {
    let mut f = Fixture::new();
    f.edit("one", "f", new);
    f.act(Action::Reload);
    let root = f.root("one");
    (f, root)
}

#[test]
fn comments_are_placed_followed_or_marked_changed() {
    let long = "q".repeat(300);
    let with_long = format!("a\n{long}\n");
    let cut = "q".repeat(200);
    // (file content, side, saved line, quoted, line after, lost)
    type Row<'a> = (&'a [u8], Side, usize, &'a str, usize, bool);
    let table: [Row; 8] = [
        (NEW.as_bytes(), Side::New, 2, "is", 2, false),
        (NEW.as_bytes(), Side::Old, 2, "was", 2, false),
        (NEW.as_bytes(), Side::New, 40, "b", 4, false),
        (NEW.as_bytes(), Side::New, 5, "}", 5, false),
        (NEW.as_bytes(), Side::New, 2, "gone", 2, true),
        (with_long.as_bytes(), Side::New, 9, &cut, 2, false),
        (b"\0binary", Side::New, 2, "is", 2, true),
        (b"\0binary", Side::Old, 2, "was", 2, false),
    ];
    for (i, (new, side, line, quoted, after, lost)) in table.into_iter().enumerate() {
        // The diff is loaded before the comments come back, or after.
        for first in [true, false] {
            let mut f = Fixture::new();
            f.edit("one", "f", new);
            let real = if first {
                f.act(Action::Reload);
                f.act(Action::Select(f.id("f")));
                f.root("one")
            } else {
                let mut probe = Fixture::new();
                probe.store = EditStore::new(&f.dir.path().join("home"), Duration::from_secs(20));
                probe.act(Action::Reload);
                probe.review.pending[0].item.root.clone()
            };
            let back = saved(&real, "f", side, line, quoted, "note");
            f.review.take_back(vec![back.clone()]);
            if !first {
                assert_eq!(
                    f.review.unsent(),
                    std::slice::from_ref(&back),
                    "row {i} waits"
                );
                f.act(Action::Reload);
                f.act(Action::Select(f.id("f")));
            }
            let want = [(side, after, "note".to_string(), lost)];
            assert_eq!(f.list("f"), want, "row {i}, diff first: {first}");
            let want = Saved {
                line: after,
                ..back
            };
            assert_eq!(f.review.unsent(), [want], "row {i}, diff first: {first}");
        }
    }
}

#[test]
fn a_comment_is_never_there_twice() {
    let (mut f, root) = loaded(NEW.as_bytes());
    let first = saved(&root, "f", Side::New, 3, "}", "fix");
    let second = saved(&root, "f", Side::New, 5, "}", "fix");
    let waits = saved(&root, "later", Side::New, 2, "is", "soon");
    let list = vec![first.clone(), second.clone(), waits.clone()];
    f.review.take_back(list.clone());
    f.review.take_back(list.clone());
    assert_eq!(f.review.unsent(), list);

    // Written by the user before the list comes back, also at a line that has moved since.
    let (mut f, root) = loaded(NEW.as_bytes());
    f.act(Action::Select(f.id("f")));
    f.write("f", 4, "b", "mine");
    f.review
        .take_back(vec![saved(&root, "f", Side::New, 30, "b", "mine")]);
    assert_eq!(f.list("f"), [(Side::New, 4, "mine".into(), false)]);

    // Being typed while the list comes back.
    let (mut f, root) = loaded(NEW.as_bytes());
    let id = f.id("f");
    f.review.start_comment(&id, Side::New, 4, "b");
    f.key("x", Some("z"));
    f.review
        .take_back(vec![saved(&root, "f", Side::New, 4, "b", "z")]);
    f.key("enter", None);
    assert_eq!(f.list("f"), [(Side::New, 4, "z".into(), false)]);
}

#[test]
fn drafts_count_and_sent_or_deleted_comments_do_not_come_back() {
    let (mut f, root) = loaded(NEW.as_bytes());
    f.edit("two", "g", NEW.as_bytes());
    f.act(Action::Reload);
    let other = f.root("two");
    f.review
        .take_back(vec![saved(&root, "f", Side::New, 4, "b", "old")]);
    // A draft of a new comment, then one over a saved comment.
    let g = f.id("g");
    f.review.start_comment(&g, Side::New, 2, "is");
    assert_eq!(f.review.unsent().len(), 1, "an empty input is nothing");
    f.key("x", Some("t"));
    let all = f.review.unsent();
    let of = |s: &Saved| {
        (
            s.repo.clone(),
            s.file.clone(),
            s.text.clone(),
            s.saved_at == 0,
        )
    };
    let got: Vec<_> = all.iter().map(of).collect();
    let want = [
        (root.clone(), "f".into(), "old".into(), false),
        (other, "g".into(), "t".into(), true),
    ];
    assert_eq!(got, want);
    f.key("escape", None);
    let id = f.id("f");
    f.review.edit_comment(&id, 0);
    f.key("x", Some("!"));
    assert_eq!(f.review.unsent()[0].text, "old!");
    for _ in 0..4 {
        f.key("backspace", None);
    }
    assert_eq!(f.review.unsent()[0].text, "old", "not removed yet");
    f.key("enter", None);
    assert_eq!(f.review.unsent(), [], "deleted");

    // Sent: by a decision on the screen.
    f.review
        .take_back(vec![saved(&root, "f", Side::New, 4, "b", "sent")]);
    f.act(Action::Select(f.id("f")));
    f.act(Action::Act(Act::Accept, f.id("f")));
    assert_eq!(f.review.take_messages().len(), 1);
    f.act(Action::Reload);
    assert_eq!(f.review.unsent(), []);
}

#[test]
fn a_comment_waits_until_its_file_is_pending() {
    let (mut f, root) = loaded(NEW.as_bytes());
    f.act(Action::Select(f.id("f")));
    f.act(Action::Act(Act::Accept, f.id("f")));
    let back = saved(&root, "f", Side::New, 4, "b", "later");
    let elsewhere = saved(&root.join("no"), "f", Side::New, 4, "b", "never");
    let review = Saved {
        holder: Holder::Review,
        ..back.clone()
    };
    f.review
        .take_back(vec![back.clone(), elsewhere.clone(), review]);
    f.act(Action::Reload);
    assert_eq!(f.review.unsent(), [back.clone(), elsewhere.clone()]);
    assert_eq!(f.review.take_messages(), []);
    f.edit("one", "f", b"b\nmore\n");
    f.act(Action::Reload);
    f.act(Action::Select(f.id("f")));
    assert_eq!(f.list("f"), [(Side::New, 1, "later".into(), false)]);
    assert_eq!(f.review.unsent().len(), 2);
}

#[test]
fn long_texts_stay_whole_through_the_store() {
    for len in [501, 10_000] {
        let (mut f, root) = loaded(NEW.as_bytes());
        let text = "w".repeat(len);
        let list = vec![
            saved(&root, "f", Side::New, 4, "b", &text),
            saved(&root, "none", Side::Old, 1, "x", &text),
        ];
        let home = f.dir.path().join("comments");
        assert_eq!(save(&home, &list), Ok(0));
        f.review.take_back(load(&home).comments);
        assert_eq!(f.review.unsent(), list);
        assert_eq!(save(&home, &f.review.unsent()), Ok(0));
        assert_eq!(load(&home).comments, list);
        f.act(Action::Select(f.id("f")));
        f.act(Action::Act(Act::Accept, f.id("f")));
        assert!(f.review.take_messages()[0].text.ends_with(&text));
    }
}

/// What the screen has done with the diff of "f" when a list comes back.
#[derive(Debug, Clone, Copy)]
enum Shown {
    Never,
    Now,
    /// Shown, then another file was selected, which drops the diff.
    Before,
}

/// "f" and "g" loaded, with `list` taken back and the diff of "f" then as `shown` says.
fn placed(shown: Shown, list: impl Fn(&Path) -> Vec<Saved>) -> (Fixture, PathBuf) {
    let (mut f, root) = loaded(NEW.as_bytes());
    f.edit("one", "g", NEW.as_bytes());
    f.act(Action::Reload);
    f.act(Action::Select(f.id("g")));
    f.review.take_back(list(&root));
    if !matches!(shown, Shown::Never) {
        f.act(Action::Select(f.id("f")));
    }
    if matches!(shown, Shown::Before) {
        f.act(Action::Select(f.id("g")));
    }
    (f, root)
}

#[test]
fn the_same_list_again_adds_nothing() {
    let mut cases = 0;
    for shown in [Shown::Never, Shown::Now, Shown::Before] {
        for (side, line, quoted) in [
            (Side::New, 4, "b"),
            (Side::New, 40, "b"),
            (Side::Old, 9, "was"),
            (Side::New, 7, "gone"),
        ] {
            let case = format!("{shown:?} {side:?} {line} {quoted}");
            let list = |root: &Path| vec![saved(root, "f", side, line, quoted, "n")];
            let (mut f, root) = placed(shown, list);
            let once = f.review.unsent();
            f.review.take_back(list(&root));
            assert_eq!(f.review.unsent(), once, "the first list, {case}");
            f.review.take_back(once.clone());
            assert_eq!(f.review.unsent(), once, "its own list, {case}");
            f.act(Action::Select(f.id("f")));
            assert_eq!(f.list("f").len(), 1, "{case}");
            f.review.take_back(list(&root));
            assert_eq!(f.list("f").len(), 1, "after following, {case}");
            cases += 1;
        }
    }
    assert_eq!(cases, 12);
}

#[test]
fn equal_comments_on_equal_lines_stay_two_with_their_times() {
    let mut cases = 0;
    for shown in [Shown::Never, Shown::Now] {
        // In place, one moved, and both nearest to the same line.
        for lines in [[3, 5], [3, 40], [20, 30]] {
            for loaded_first in [false, true] {
                let case = format!("{shown:?} {lines:?} {loaded_first}");
                let list = |root: &Path| {
                    let mut list: Vec<_> = lines
                        .iter()
                        .map(|&line| saved(root, "f", Side::New, line, "}", "same"))
                        .collect();
                    list[1].saved_at -= 500;
                    list
                };
                let (mut f, root) = placed(shown, |_| Vec::new());
                if loaded_first {
                    f.act(Action::Select(f.id("f")));
                }
                let back = list(&root);
                f.review.take_back(back.clone());
                f.act(Action::Select(f.id("f")));
                f.review.take_back(back.clone());
                let mut times: Vec<u64> = f.review.unsent().iter().map(|s| s.saved_at).collect();
                times.sort_unstable();
                assert_eq!(times, [back[1].saved_at, back[0].saved_at], "{case}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 12);
}

#[test]
fn a_written_comment_does_not_take_the_time_of_a_loaded_one() {
    for line in [3, 30] {
        let (mut f, root) = loaded(NEW.as_bytes());
        f.act(Action::Select(f.id("f")));
        f.write("f", 5, "}", "same");
        let back = saved(&root, "f", Side::New, 3, "}", "same");
        let back = Saved { line, ..back };
        f.review.take_back(vec![back.clone()]);
        let got: Vec<_> = f.review.unsent();
        if line == 3 {
            let got: Vec<_> = got.iter().map(|s| (s.line, s.saved_at)).collect();
            assert_eq!(got, [(3, back.saved_at), (5, 0)]);
        } else {
            // Followed to line 5, where the user's one stands already.
            assert_eq!(got.len(), 1);
        }
    }
}

#[test]
fn a_comment_being_typed_is_not_doubled() {
    for typed in ["z", "z ", " z"] {
        let (mut f, root) = loaded(NEW.as_bytes());
        f.act(Action::Select(f.id("f")));
        let id = f.id("f");
        f.review.start_comment(&id, Side::New, 4, "b");
        for c in typed.chars() {
            f.key("x", Some(&c.to_string()));
        }
        f.review
            .take_back(vec![saved(&root, "f", Side::New, 4, "b", "z")]);
        assert_eq!(f.review.unsent().len(), 1, "{typed:?}");
        f.key("enter", None);
        assert_eq!(f.list("f").len(), 1, "{typed:?}");
    }
}

#[test]
fn a_deleted_comment_stays_deleted_and_one_is_sent_once() {
    let list = |root: &Path| vec![saved(root, "f", Side::New, 40, "b", "n")];
    let (mut f, root) = placed(Shown::Now, list);
    f.review.edit_comment(&f.id("f"), 0);
    f.key("backspace", None);
    f.key("enter", None);
    f.review.take_back(list(&root));
    assert_eq!(f.review.unsent(), []);

    // Coming back while the accept runs.
    let (mut f, root) = loaded(NEW.as_bytes());
    f.act(Action::Select(f.id("f")));
    let jobs = f.review.handle(Action::Act(Act::Accept, f.id("f")));
    f.review.take_back(list(&root));
    f.drive(jobs);
    let messages = f.review.take_messages();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].text.contains("line 4 `b`: n"), "followed");
    assert_eq!(f.review.unsent(), []);
}

#[test]
fn a_cut_quote_finds_its_line_and_nothing_else_is_guessed() {
    let mut cases = 0;
    for letter in ["q", "é", "漢"] {
        // (length of the line, length of the quote, lost)
        for (line, quote, lost) in [
            (199, 199, false),
            (199, 200, true),
            (200, 200, false),
            (201, 200, false),
            (900, 200, false),
            (201, 199, true),
            (201, 201, false),
            (202, 201, true),
        ] {
            let text = format!("a\n{}\n", letter.repeat(line));
            let (mut f, root) = loaded(text.as_bytes());
            let quoted = letter.repeat(quote);
            f.review
                .take_back(vec![saved(&root, "f", Side::New, 2, &quoted, "n")]);
            f.act(Action::Select(f.id("f")));
            assert_eq!(f.list("f")[0].3, lost, "{letter} {line} {quote}");
            cases += 1;
        }
    }
    assert_eq!(cases, 24);
}

#[test]
fn names_texts_and_other_holders_round_trip() {
    let mut f = Fixture::new();
    let names = ["a b.rs", "sub/dïr/漢.rs", "x.y.z"];
    for name in names {
        f.edit("one", name, NEW.as_bytes());
    }
    f.act(Action::Reload);
    let root = f.root("one");
    f.review.take_back(Vec::new());
    let files: Vec<String> = f.review.pending.iter().map(|p| p.path.clone()).collect();
    assert_eq!(files.len(), 3);
    let long = "é".repeat(300);
    let texts = ["x", "\"quoted\" \\ {}", "漢字 🙂", &long];
    let mut list = Vec::new();
    for file in &files {
        for (i, text) in texts.iter().enumerate() {
            list.push(saved(&root, file, Side::New, i + 1, "", text));
        }
    }
    let home = f.dir.path().join("comments");
    assert_eq!(save(&home, &list), Ok(0));
    f.review.take_back(load(&home).comments);
    for file in &files {
        assert_eq!(f.list(file).len(), texts.len(), "{file}");
    }
    let got = f.review.unsent();
    assert_eq!(got.len(), list.len());
    assert!(list.iter().all(|s| got.contains(s)));
    assert_eq!(save(&home, &got), Ok(0));
    f.review.take_back(load(&home).comments);
    assert_eq!(f.review.unsent(), got);
}
