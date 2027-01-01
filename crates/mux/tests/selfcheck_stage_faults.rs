//! Reading a diff leaves the index alone, and a file that took the place of a folder, or the
//! other way round, can be read, staged, unstaged and discarded.

use std::path::{Path, PathBuf};
use std::process::Command;

use arvine_mux::stage::{discard, stage, staged, unstage, unstaged, FileDiff, LineKind, Part};

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Repo {
    fn with(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("repo");
        std::fs::create_dir(&root).expect("mkdir");
        let repo = Repo { _dir: dir, root };
        repo.git(&["init", "-q", "-b", "main"]);
        // Written directly: one git less for each setting keeps the run short.
        let config = repo.root.join(".git/config");
        let settings = std::fs::read_to_string(&config).expect("config")
            + "[user]\n\temail = t@example.com\n\tname = Tester\n[core]\n\tautocrlf = false\n";
        std::fs::write(config, settings).expect("config");
        for (path, body) in files {
            repo.write(path, body);
        }
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", "base"]);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()
            .expect("git");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "git {args:?}: {said}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn write(&self, path: &str, body: &str) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
        std::fs::write(full, body).expect("write");
    }

    /// The index as mode, object and name.
    fn index(&self) -> String {
        self.git(&["ls-files", "-s"])
    }

    fn head(&self) -> String {
        let listed = self.git(&["ls-tree", "-r", "HEAD"]);
        listed.replace(" blob ", " ").replace('\t', " 0\t")
    }

    fn names(&self) -> Vec<String> {
        self.git(&["ls-files"]).lines().map(String::from).collect()
    }

    fn bytes(&self) -> Vec<u8> {
        std::fs::read(self.root.join(".git/index")).expect("index")
    }

    /// Every file and folder of the working tree with its content.
    fn tree(&self) -> Vec<(String, String)> {
        fn walk(dir: &Path, prefix: &str, into: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(dir).expect("read_dir") {
                let entry = entry.expect("entry");
                let name = entry.file_name().to_string_lossy().into_owned();
                if name == ".git" {
                    continue;
                }
                let path = format!("{prefix}{name}");
                if entry.file_type().expect("type").is_dir() {
                    into.push((format!("{path}/"), String::new()));
                    walk(&entry.path(), &format!("{path}/"), into);
                } else {
                    let body = std::fs::read(entry.path()).expect("read");
                    into.push((path, String::from_utf8_lossy(&body).into_owned()));
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.root, "", &mut found);
        found.sort();
        found
    }
}

type Read = fn(&Path, &str) -> Result<FileDiff, String>;
type Act = fn(&Path, &str, &Part, arvine_mux::stage::Seen) -> Result<(), String>;

fn run(repo: &Repo, read: Read, act: Act, path: &str, part: &Part) -> Result<(), String> {
    let diff = read(&repo.root, path)?;
    act(&repo.root, path, part, diff.seen)
}

fn shown(diff: Result<FileDiff, String>) -> Vec<String> {
    let lines = diff.expect("diff").hunks.into_iter().flat_map(|h| h.lines);
    lines
        .map(|l| match l.kind {
            LineKind::Added => format!("+{}", l.text),
            LineKind::Removed => format!("-{}", l.text),
            LineKind::Context => format!(" {}", l.text),
        })
        .collect()
}

fn parts() -> [Part; 3] {
    let lines = vec![0];
    [Part::File, Part::Hunk(0), Part::Lines { hunk: 0, lines }]
}

/// The action is refused with a reason of our own and not one byte or file changes.
fn refused(repo: &Repo, read: Read, act: Act, path: &str, part: &Part) {
    let before = (repo.bytes(), repo.tree());
    let said = run(repo, read, act, path, part).expect_err(path);
    let raw = said.starts_with("error:") || said.starts_with("fatal:");
    assert!(!raw, "{path} {part:?}: {said}");
    assert!((repo.bytes(), repo.tree()) == before, "{path} {part:?}");
}

struct Swap {
    gone: &'static str,
    new: &'static str,
    removed: &'static [&'static str],
    added: &'static [&'static str],
}

const SWAPS: [Swap; 2] = [
    // A file became a folder.
    Swap {
        gone: "f",
        new: "f/g",
        removed: &["-x", "-y"],
        added: &["+new"],
    },
    // A folder became a file.
    Swap {
        gone: "d/a",
        new: "d",
        removed: &["-x", "-y"],
        added: &["+new"],
    },
];

/// Each swap, moved whole and by hunk, all at once to keep the run short.
fn each_swap(check: fn(&Swap, &Part)) {
    std::thread::scope(|scope| {
        for swap in &SWAPS {
            for part in [Part::File, Part::Hunk(0)] {
                scope.spawn(move || check(swap, &part));
            }
        }
    });
}

impl Swap {
    fn made(&self) -> Repo {
        let repo = Repo::with(&[(self.gone, "x\ny\n")]);
        let top = self.gone.split('/').next().expect("top");
        match repo.root.join(top) {
            full if full.is_dir() => std::fs::remove_dir_all(full).expect("rm"),
            full => std::fs::remove_file(full).expect("rm"),
        }
        repo.write(self.new, "new\n");
        repo
    }
}

#[test]
fn reading_never_writes_the_index() {
    let repo = Repo::with(&[("same", "a\n"), ("crlf", "a\n"), ("f", "a\n"), ("s", "a\n")]);
    repo.write("s", "b\n");
    repo.git(&["add", "s"]);
    repo.write("f", "b\n");
    repo.write("u", "u\n");
    repo.git(&["config", "core.autocrlf", "true"]);
    repo.write("crlf", "a\r\n");
    for (key, value) in [
        ("diff.noprefix", "true"),
        ("diff.context", "0"),
        ("diff.external", "false"),
        ("diff.autoRefreshIndex", "true"),
        ("core.untrackedCache", "true"),
        ("core.splitIndex", "true"),
        ("color.ui", "always"),
    ] {
        repo.git(&["config", key, value]);
    }
    // Another time, the same text.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    let same = std::fs::File::options()
        .write(true)
        .open(repo.root.join("same"));
    same.expect("open").set_modified(later).expect("touch");
    let before = repo.bytes();
    for path in ["same", "crlf", "f", "s", "u", "none"] {
        unstaged(&repo.root, path).expect(path);
        staged(&repo.root, path).expect(path);
        assert!(repo.bytes() == before, "reading {path} wrote the index");
    }
    for path in ["same", "crlf"] {
        assert!(shown(unstaged(&repo.root, path)).is_empty(), "{path}");
        refused(&repo, unstaged, stage, path, &Part::File);
        refused(&repo, unstaged, discard, path, &Part::File);
    }
    assert_eq!(shown(unstaged(&repo.root, "f")), ["-a", "+b"]);
}

#[test]
fn a_staged_swap_is_read_and_unstaged_in_the_order_that_fits() {
    each_swap(|swap, part| {
        let repo = swap.made();
        repo.git(&["add", "-A"]);
        let before = repo.bytes();
        assert_eq!(shown(staged(&repo.root, swap.gone)), swap.removed);
        assert_eq!(shown(staged(&repo.root, swap.new)), swap.added);
        assert!(shown(unstaged(&repo.root, swap.gone)).is_empty());
        assert!(repo.bytes() == before);
        // The old name cannot come back while the new one holds its place.
        for wrong in parts() {
            refused(&repo, staged, unstage, swap.gone, &wrong);
        }
        run(&repo, staged, unstage, swap.new, part).expect(swap.new);
        assert!(repo.names().is_empty(), "{}", swap.new);
        run(&repo, staged, unstage, swap.gone, part).expect(swap.gone);
        assert_eq!(repo.index(), repo.head(), "{}", swap.gone);
    });
}

#[test]
fn an_unstaged_swap_is_read_and_staged_in_the_order_that_fits() {
    each_swap(|swap, part| {
        let repo = swap.made();
        let before = repo.bytes();
        assert_eq!(shown(unstaged(&repo.root, swap.gone)), swap.removed);
        assert_eq!(shown(unstaged(&repo.root, swap.new)), swap.added);
        assert!(repo.bytes() == before);
        for wrong in parts() {
            refused(&repo, unstaged, stage, swap.new, &wrong);
        }
        let tree = repo.tree();
        run(&repo, unstaged, stage, swap.gone, part).expect(swap.gone);
        assert!(repo.names().is_empty(), "{}", swap.gone);
        run(&repo, unstaged, stage, swap.new, part).expect(swap.new);
        assert_eq!(repo.names(), [swap.new]);
        assert_eq!(repo.git(&["show", &format!(":{}", swap.new)]), "new\n");
        assert_eq!(repo.tree(), tree);
    });
}

#[test]
fn discarding_across_a_swap_loses_only_what_the_diff_shows() {
    each_swap(|swap, part| {
        let repo = swap.made();
        let index = repo.index();
        for wrong in parts() {
            refused(&repo, unstaged, discard, swap.gone, &wrong);
        }
        run(&repo, unstaged, discard, swap.new, &Part::File).expect(swap.new);
        run(&repo, unstaged, discard, swap.gone, part).expect(swap.gone);
        assert_eq!(repo.index(), index);
        let back = std::fs::read_to_string(repo.root.join(swap.gone));
        assert_eq!(back.expect("back"), "x\ny\n");
        assert_eq!(repo.git(&["status", "--porcelain", "-uall"]), "");
    });
}

#[test]
fn only_empty_real_folders_make_way_for_a_discarded_file() {
    let gone = |inside: &str| {
        let repo = Repo::with(&[("f", "x\n")]);
        std::fs::remove_file(repo.root.join("f")).expect("rm");
        std::fs::create_dir_all(repo.root.join(inside)).expect("mkdir");
        repo
    };
    std::thread::scope(|scope| {
        for part in parts() {
            scope.spawn(move || {
                let repo = gone("f/a/b");
                std::fs::create_dir(repo.root.join("f/c")).expect("mkdir");
                run(&repo, unstaged, discard, "f", &part).expect("discard");
                assert_eq!(repo.tree(), [("f".to_string(), "x\n".to_string())]);
            });
        }
    });
    // One file anywhere below, and every folder stays.
    let repo = gone("f/a");
    std::fs::create_dir(repo.root.join("f/b")).expect("mkdir");
    repo.write("f/b/kept", "k\n");
    refused(&repo, unstaged, discard, "f", &Part::File);
    // A link in the folder, or in its place, is never removed or followed.
    for (inside, link) in [("f", "f/link"), ("f/a", "f/a/b"), (".", "f")] {
        let repo = gone(inside);
        if link != "f" {
            std::fs::create_dir(repo.root.join("f/empty")).expect("mkdir");
        }
        let outside = repo.root.parent().expect("parent").join("outside");
        std::fs::create_dir(&outside).expect("mkdir");
        linked(&outside, &repo.root.join(link));
        let _ = run(&repo, unstaged, discard, "f", &Part::File).map(|()| {
            // Only a link in the file's own place may be replaced.
            assert_eq!(link, "f");
        });
        assert!(outside.is_dir(), "{link}");
        if link != "f" {
            assert!(repo.root.join(link).symlink_metadata().is_ok());
            assert!(repo.root.join("f/empty").is_dir(), "{link}");
        }
    }
}

fn linked(to: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link.components().collect::<PathBuf>())
            .arg(to)
            .output()
            .expect("mklink");
        assert!(made.status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, link).expect("link");
}

#[test]
fn a_file_renamed_across_a_swap_is_read_and_unstaged() {
    let body = "1\n2\n3\n4\n5\n6\n";
    let moves = [("d/a", "d"), ("a", "a/b")];
    let renamed = |old: &str, new: &str| {
        let repo = Repo::with(&[(old, body), ("keep", "k\n")]);
        repo.git(&["mv", old, "tmp"]);
        let top = repo.root.join(new.split('/').next().expect("top"));
        if top.is_dir() {
            std::fs::remove_dir(&top).expect("rmdir");
        }
        std::fs::create_dir_all(repo.root.join(new).parent().expect("parent")).expect("mkdir");
        repo.git(&["mv", "tmp", new]);
        let diff = staged(&repo.root, new).expect(new);
        assert_eq!(diff.old_path.as_deref(), Some(old));
        assert!(diff.hunks.is_empty(), "{new}");
        run(&repo, staged, unstage, new, &Part::File).expect(new);
        assert_eq!(repo.index(), repo.head(), "{new}");
    };
    std::thread::scope(|scope| {
        for (old, new) in moves {
            scope.spawn(move || renamed(old, new));
        }
    });
    // Other staged files below the names are neither shown nor taken along.
    let repo = Repo::with(&[("a", body)]);
    repo.git(&["mv", "a", "b"]);
    repo.write("a/x", "secret\n");
    repo.git(&["add", "-A"]);
    assert!(shown(staged(&repo.root, "b")).is_empty());
    refused(&repo, staged, unstage, "b", &Part::File);
    // Two renames that trade a file and a folder are never shown as one diff.
    let other = "u\nv\nw\nz\n";
    let repo = Repo::with(&[("a", body), ("b/y", other)]);
    repo.git(&["mv", "a", "tmp"]);
    repo.git(&["mv", "b/y", "tmp2"]);
    let _ = std::fs::remove_dir(repo.root.join("b"));
    repo.git(&["mv", "tmp", "b"]);
    std::fs::create_dir(repo.root.join("a")).expect("mkdir");
    repo.git(&["mv", "tmp2", "a/y"]);
    repo.write("a/y", &format!("{other}more\n"));
    repo.git(&["add", "-A"]);
    if let Ok(diff) = staged(&repo.root, "b") {
        assert!(shown(Ok(diff)).is_empty());
    }
}

#[test]
fn nothing_goes_through_a_junction_that_replaced_a_folder() {
    let repo = Repo::with(&[("real/x", "x\n")]);
    let outside = repo.root.parent().expect("parent").join("outside");
    std::fs::create_dir(&outside).expect("mkdir");
    std::fs::write(outside.join("x"), "secret\n").expect("write");
    std::fs::remove_dir_all(repo.root.join("real")).expect("rm");
    linked(&outside, &repo.root.join("real"));
    let before = repo.bytes();
    let seen = unstaged(&repo.root, "keep").expect("diff").seen;
    assert!(unstaged(&repo.root, "real/x").is_err());
    for act in [stage, unstage, discard] {
        assert!(act(&repo.root, "real/x", &Part::File, seen).is_err());
    }
    assert!(repo.bytes() == before);
    let kept = std::fs::read_to_string(outside.join("x"));
    assert_eq!(kept.expect("kept"), "secret\n");
}

const BODY: &str = "1\n2\n3\n4\n5\n6\n";
const LONGER: &str = "1\n2\n3\n4\n5\n6\n7\n";

/// A swap among renames: a file of the other side must never be taken for a name's partner.
struct Moved {
    files: [&'static str; 2],
    change: fn(&Repo),
    path: &'static str,
    /// What git must list, or the case does not test what it says.
    listed: &'static str,
    want: &'static [&'static str],
    /// The names to unstage, in an order that works.
    order: [&'static str; 2],
}

fn folder(repo: &Repo, path: &str) {
    std::fs::create_dir_all(repo.root.join(path)).expect("mkdir");
}

#[test]
fn a_swap_among_renames_shows_the_listed_change_only() {
    const GONE: &[&str] = &["-1", "-2", "-3", "-4", "-5", "-6"];
    const NEW: &[&str] = &["+1", "+2", "+3", "+4", "+5", "+6", "+7"];
    const MORE: &[&str] = &[" 4", " 5", " 6", "+7"];
    let cases = [
        Moved {
            files: ["f", "k/g"],
            change: |r| {
                std::fs::remove_file(r.root.join("f")).expect("rm");
                folder(r, "f");
                r.git(&["mv", "k/g", "f/g"]);
            },
            path: "f",
            listed: "D\tf\n",
            want: GONE,
            order: ["f/g", "f"],
        },
        Moved {
            files: ["d/a", "keep"],
            change: |r| {
                folder(r, "k");
                r.git(&["mv", "d/a", "k/a"]);
                let _ = std::fs::remove_dir(r.root.join("d"));
                // Unlike "d/a", so that git pairs that with "k/a" and lists "d" as added.
                r.write("d", LONGER);
            },
            path: "d",
            listed: "A\td\n",
            want: NEW,
            order: ["d", "k/a"],
        },
        Moved {
            files: ["a", "k/x"],
            change: |r| {
                r.git(&["mv", "a", "b"]);
                r.write("b", LONGER);
                folder(r, "a");
                r.git(&["mv", "k/x", "a/x"]);
            },
            path: "b",
            listed: "\ta\tb\n",
            want: MORE,
            order: ["a/x", "b"],
        },
        Moved {
            files: ["a", "k/c"],
            change: |r| {
                r.git(&["mv", "a", "tmp"]);
                folder(r, "a");
                r.git(&["mv", "tmp", "a/b"]);
                r.write("a/b", LONGER);
                r.git(&["mv", "k/c", "a/c"]);
            },
            path: "a/b",
            listed: "\ta\ta/b\n",
            want: MORE,
            order: ["a/c", "a/b"],
        },
        Moved {
            files: ["d/a", "d/b"],
            change: |r| {
                r.git(&["mv", "d", "e"]);
                r.git(&["mv", "e/a", "d"]);
                r.write("d", LONGER);
            },
            path: "d",
            listed: "\td/a\td\n",
            want: MORE,
            order: ["d", "e/b"],
        },
    ];
    std::thread::scope(|scope| {
        for case in &cases {
            scope.spawn(move || {
                let repo = Repo::with(&case.files.map(|f| (f, BODY)));
                (case.change)(&repo);
                repo.git(&["add", "-A"]);
                let label = format!("{} of {:?}", case.path, case.files);
                let listed = repo.git(&["diff", "--cached", "--name-status", "-M"]);
                assert!(listed.contains(case.listed), "{label}: {listed}");
                assert_eq!(shown(staged(&repo.root, case.path)), case.want, "{label}");
                for path in case.order {
                    run(&repo, staged, unstage, path, &Part::File).expect(&label);
                }
                assert_eq!(repo.index(), repo.head(), "{label}");
            });
        }
    });
}

/// The hunk lines of what git itself prints.
fn lines(printed: &str) -> Vec<String> {
    let body = printed.lines().skip_while(|l| !l.starts_with("@@"));
    body.filter(|l| l.starts_with([' ', '+', '-']))
        .map(String::from)
        .collect()
}

#[test]
fn odd_names_read_as_git_shows_them_and_unstage_to_head() {
    let names = ["a b", "-x", "--cacheinfo", "[x]", "!x", "\u{e9}", "#h"];
    let repo = Repo::with(&names.map(|n| (n, "1\n2\n")));
    for name in names {
        repo.write(name, "9\n2\n");
    }
    repo.write("-new", "n\n");
    repo.git(&["add", "-A"]);
    for name in names {
        repo.write(name, "9\n2\n3\n");
    }
    let before = repo.bytes();
    let all: Vec<_> = names.into_iter().chain(["-new"]).collect();
    let both = |n| (shown(unstaged(&repo.root, n)), shown(staged(&repo.root, n)));
    let read: Vec<_> = std::thread::scope(|scope| {
        let readers: Vec<_> = all.iter().map(|&n| scope.spawn(move || both(n))).collect();
        readers
            .into_iter()
            .map(|r| r.join().expect("read"))
            .collect()
    });
    assert!(repo.bytes() == before);
    for (name, (loose, ready)) in all.iter().zip(read) {
        let git = |extra: &[&str]| {
            let args = [&["--literal-pathspecs", "diff"], extra, &["--", name]].concat();
            lines(&repo.git(&args))
        };
        assert_eq!(loose, git(&[]), "{name}");
        assert_eq!(ready, git(&["--cached"]), "{name}");
    }
    for name in all {
        run(&repo, staged, unstage, name, &Part::File).expect(name);
    }
    assert_eq!(repo.index(), repo.head());
}

#[test]
fn a_whole_tree_that_became_a_file_and_a_moved_submodule_are_read() {
    let files = ["d/a", "d/b", "d/e/f/c"];
    let repo = Repo::with(&files.map(|f| (f, "x\n")));
    let commit = repo.git(&["rev-parse", "HEAD"]);
    let link = |name: &str| format!("160000,{},{name}", commit.trim());
    repo.git(&["update-index", "--add", "--cacheinfo", &link("sub")]);
    repo.git(&["commit", "-q", "-m", "sub"]);
    repo.git(&["update-index", "--force-remove", "sub"]);
    repo.git(&["update-index", "--add", "--cacheinfo", &link("moved")]);
    std::fs::remove_dir_all(repo.root.join("d")).expect("rm");
    repo.write("d", "new\n");
    assert_eq!(shown(unstaged(&repo.root, "d")), ["+new"]);
    repo.git(&["rm", "-q", "-r", "--cached", "d"]);
    repo.git(&["add", "d"]);
    assert_eq!(shown(staged(&repo.root, "d")), ["+new"]);
    let moved = staged(&repo.root, "moved").expect("moved");
    assert_eq!(moved.old_path.as_deref(), Some("sub"));
    for path in ["d", "d/a", "d/b", "d/e/f/c"] {
        run(&repo, staged, unstage, path, &Part::File).expect(path);
    }
    let left = repo.git(&["diff", "--cached", "--name-only", "--no-renames"]);
    assert_eq!(left, "moved\nsub\n");
}

#[test]
fn a_conflict_over_a_removed_file_is_still_refused() {
    let repo = Repo::with(&[("f", "base\n")]);
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.git(&["rm", "-q", "f"]);
    repo.git(&["commit", "-q", "-m", "gone"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("f", "main\n");
    repo.git(&["commit", "-q", "-am", "main"]);
    let merge = Command::new("git")
        .arg("-C")
        .arg(&repo.root)
        .args(["merge", "side"])
        .output();
    assert!(!merge.expect("merge").status.success());
    assert!(unstaged(&repo.root, "f").is_err());
    assert!(staged(&repo.root, "f").is_err());
}

#[cfg(unix)]
#[test]
fn a_link_that_took_the_place_of_a_folder_is_read() {
    let repo = Repo::with(&[("d/a", "x\n")]);
    std::fs::remove_dir_all(repo.root.join("d")).expect("rm");
    linked(Path::new("elsewhere"), &repo.root.join("d"));
    assert_eq!(shown(unstaged(&repo.root, "d")), ["+elsewhere"]);
}
