use std::path::{Path, PathBuf};

use super::{hits, load, name_and_line, FileSearch, Listed};
use crate::gui::panels::palette_heading;
use crate::palette::{build_palette_entries, filter_palette, PaletteAction, PaletteEntry};

const ROOT: &str = "/repo";

fn listing(files: &[&str]) -> Option<Listed> {
    let files = files.iter().map(|f| f.to_string()).collect();
    Some((PathBuf::from(ROOT), files))
}

fn path_of(entry: &PaletteEntry) -> Option<(&str, Option<u32>)> {
    match &entry.action {
        PaletteAction::OpenFile { path, line, .. } => Some((path, *line)),
        _ => None,
    }
}

fn shown(search: &FileSearch, query: &str) -> Vec<String> {
    let all = search.with_files(Vec::new(), query);
    all.iter()
        .filter_map(path_of)
        .map(|(path, _)| path.to_string())
        .collect()
}

/// A search that is open and has these files.
fn ready(files: &[&str]) -> FileSearch {
    let mut search = FileSearch::default();
    let ticket = search.open();
    assert!(search.listed(ticket, listing(files)));
    search
}

/// Runs the search for `query` to the end.
fn answer(search: &mut FileSearch, query: &str) {
    if let Some((ticket, root, files)) = search.wanted(query) {
        let found = hits(&root, &files, query);
        search.found(ticket, query.to_string(), query, found);
    }
}

#[derive(Clone, Copy, Debug)]
enum Event {
    Open,
    TypeA,
    TypeB,
    List,
    OldestSearch,
    NewestSearch,
    Close,
}

type Pending = (u64, String, Vec<PaletteEntry>);

#[test]
fn every_order_shows_only_the_files_of_the_present_query_and_opening() {
    use Event::*;
    const EVENTS: [Event; 7] = [Open, TypeA, TypeB, List, OldestSearch, NewestSearch, Close];
    const STEPS: u32 = 7;
    for mut code in 0..EVENTS.len().pow(STEPS) {
        let mut order = Vec::new();
        for _ in 0..STEPS {
            order.push(EVENTS[code % EVENTS.len()]);
            code /= EVENTS.len();
        }
        let mut search = FileSearch::default();
        let (mut opening, mut open, mut listed) = (0, false, false);
        let mut query = String::new();
        let mut lists: Vec<(u64, u32)> = Vec::new();
        let mut searches: Vec<(u32, Pending)> = Vec::new();
        for event in &order {
            let mut must_show = false;
            let mut start = false;
            match event {
                Open => {
                    opening += 1;
                    (open, listed) = (true, false);
                    query.clear();
                    lists.push((search.open(), opening));
                }
                Close => {
                    (open, listed) = (false, false);
                    query.clear();
                    search.close();
                }
                TypeA | TypeB if open => {
                    let typed = if matches!(event, TypeA) { "aa" } else { "bb" };
                    query = typed.to_string();
                    start = true;
                }
                List if !lists.is_empty() => {
                    let (ticket, of) = lists.remove(0);
                    let names = [format!("aa{of}.rs"), format!("bb{of}.rs")];
                    let current = open && of == opening;
                    let files = listing(&[&names[0], &names[1]]);
                    assert_eq!(search.listed(ticket, files), current, "{order:?}");
                    listed |= current;
                    start = current;
                }
                OldestSearch | NewestSearch if !searches.is_empty() => {
                    let at = match event {
                        OldestSearch => 0,
                        _ => searches.len() - 1,
                    };
                    let (of, (ticket, asked, found)) = searches.remove(at);
                    must_show = open && of == opening && asked == query;
                    search.found(ticket, asked, &query, found);
                }
                _ => {}
            }
            if start {
                if let Some((ticket, root, files)) = search.wanted(&query) {
                    assert!(listed, "{order:?}");
                    let found = hits(&root, &files, &query);
                    searches.push((opening, (ticket, query.clone(), found)));
                }
            }
            let got = shown(&search, &query);
            let want = vec![format!("{query}{opening}.rs")];
            if must_show {
                assert_eq!(got, want, "{order:?}");
            } else {
                assert!(
                    got.is_empty() || (listed && got == want),
                    "{order:?} {got:?}"
                );
            }
        }
    }
}

#[test]
fn at_most_eight_files_follow_the_commands_and_no_command_moves() {
    let commands = build_palette_entries(&[]);
    for count in [0, 1, 8, 9, 40] {
        let names: Vec<_> = (0..count).map(|n| format!("src/pane{n:02}.rs")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let mut search = ready(&names);
        for query in ["pane", "split", "  pane  ", "pane:3"] {
            let before: Vec<_> = filter_palette(&commands, query)
                .into_iter()
                .cloned()
                .collect();
            let late = search.with_files(commands.clone(), query);
            assert_eq!(filter_palette(&late, query).len(), before.len());
            answer(&mut search, query);
            let all = search.with_files(commands.clone(), query);
            let after = filter_palette(&all, query);
            let files = if query == "split" { 0 } else { count.min(8) };
            assert_eq!(after.len(), before.len() + files, "{query} {count}");
            for (row, entry) in before.iter().enumerate() {
                assert_eq!(after[row], entry, "{query}");
            }
            assert!(after
                .iter()
                .skip(before.len())
                .all(|e| path_of(e).is_some()));
        }
    }
}

#[test]
fn files_come_in_the_order_of_the_search_and_keep_it() {
    let files = ["docs/notes/readme.md", "readme/a.txt", "readme.md"];
    let mut search = ready(&files);
    answer(&mut search, "readme");
    let all = search.with_files(build_palette_entries(&[]), "readme");
    let got: Vec<_> = filter_palette(&all, "readme")
        .into_iter()
        .filter_map(path_of)
        .map(|(path, _)| path)
        .collect();
    let want: Vec<_> = crate::repo_files::search(&files.map(String::from), "readme", 8)
        .into_iter()
        .map(|i| files[i])
        .collect();
    assert_eq!(got, want);
}

#[test]
fn short_queries_and_missing_files_leave_the_list_as_it_was() {
    let commands = build_palette_entries(&[]);
    let mut none = FileSearch::default();
    let ticket = none.open();
    assert!(!none.listed(ticket, None));
    let mut some = ready(&["a.rs", "ab.rs"]);
    for query in ["", " ", "a", " a ", "a:12", " :3", "ab"] {
        for search in [&mut none, &mut some] {
            answer(search, query);
        }
        assert_eq!(none.with_files(commands.clone(), query), commands);
        let extra = usize::from(query == "ab");
        let all = some.with_files(commands.clone(), query);
        assert_eq!(all.len(), commands.len() + extra, "{query:?}");
    }
}

#[test]
fn a_line_number_is_split_off_the_name() {
    let cases = [
        ("ab", Some(("ab", None))),
        (" ab ", Some(("ab", None))),
        ("lib.rs:12", Some(("lib.rs", Some(12)))),
        (" lib.rs:12:4 ", Some(("lib.rs", Some(12)))),
        ("lib:", Some(("lib:", None))),
        ("a:12", None),
        ("a", None),
        ("", None),
        ("  ", None),
        ("é", None),
        ("éé", Some(("éé", None))),
    ];
    for (query, want) in cases {
        assert_eq!(name_and_line(query), want, "{query:?}");
    }
    let mut search = ready(&["src/lib.rs"]);
    answer(&mut search, "lib:12");
    let all = search.with_files(Vec::new(), "lib:12");
    assert_eq!(path_of(&all[0]), Some(("src/lib.rs", Some(12))));
}

#[test]
fn a_row_shows_the_name_and_the_folder_cut_from_the_left() {
    let long = "d".repeat(30) + "/" + &"é".repeat(30);
    let cases = [
        ("top.rs".to_string(), "top.rs", String::new()),
        ("src/gui/a.rs".to_string(), "a.rs", "src/gui".to_string()),
        ("x".repeat(50) + "/a.rs", "a.rs", "x".repeat(50)),
        (
            "y".to_string() + &"x".repeat(50) + "/a.rs",
            "a.rs",
            "…".to_string() + &"x".repeat(50),
        ),
        (
            long.clone() + "/a.rs",
            "a.rs",
            "…".to_string() + &"d".repeat(19) + "/" + &"é".repeat(30),
        ),
        (
            "a\u{202e}b/c\nd.rs".to_string(),
            "c⟨U+000A⟩d.rs",
            "a⟨U+202E⟩b".to_string(),
        ),
    ];
    for (path, title, folder) in cases {
        let found = hits(Path::new(ROOT), std::slice::from_ref(&path), "rs");
        assert_eq!(found[0].title, title, "{path:?}");
        assert_eq!(found[0].subtitle, folder, "{path:?}");
        assert_eq!(found[0].shortcut, None);
        let action = PaletteAction::OpenFile {
            root: PathBuf::from(ROOT),
            path,
            line: None,
        };
        assert_eq!(found[0].action, action);
    }
}

#[test]
fn a_files_heading_stands_above_the_first_file_for_any_query() {
    let file = hits(Path::new(ROOT), &["ab.rs".to_string()], "ab").remove(0);
    let (file, command) = (file.action, PaletteAction::ClosePane);
    for query in ["", "ab"] {
        let first = palette_heading(query, Some(&command), &file);
        assert_eq!(first, Some("Files"), "{query:?}");
        assert_eq!(palette_heading(query, None, &file), Some("Files"));
        assert_eq!(palette_heading(query, Some(&file), &file), None);
    }
    assert_eq!(palette_heading("ab", None, &command), None);
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {why}");
}

#[test]
fn a_real_repository_is_listed_from_its_top_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sub = dir.path().join("src");
    std::fs::create_dir(&sub).expect("folder");
    for name in ["src/main_view.rs", "main_note.md", "main_secret.log"] {
        std::fs::write(dir.path().join(name), "x").expect("file");
    }
    std::fs::write(dir.path().join(".gitignore"), "*.log\n").expect("ignore");
    git(dir.path(), &["init", "-q"]);

    let mut search = FileSearch::default();
    let ticket = search.open();
    assert!(search.listed(ticket, load(&sub)));
    answer(&mut search, "main");
    assert_eq!(shown(&search, "main"), ["main_note.md", "src/main_view.rs"]);
    let all = search.with_files(Vec::new(), "main");
    let PaletteAction::OpenFile { root, path, .. } = &all[0].action else {
        panic!("not a file");
    };
    assert!(root.join(path).is_file());

    assert!(load(&dir.path().join("gone")).is_none());
    let plain = tempfile::tempdir().expect("tempdir");
    assert!(load(plain.path()).is_none());
}

/// Names, line suffixes and padding in every combination.
#[test]
fn any_query_splits_its_line_and_keeps_the_commands() {
    let names = [
        "", "a", "ab", "é", "日本", "src/gui", "src\\gui", "x y", ".rs", "  ",
    ];
    let suffixes = [
        ("", None),
        (":1", Some(1)),
        (":12:3", Some(12)),
        (":0", None),
        (":", None),
        (":x", None),
        (":99999999999", None),
    ];
    let commands = build_palette_entries(&[]);
    let mut files: Vec<_> = (0..20).map(|n| format!("src/gui/ab{n}.rs")).collect();
    files.extend(["日本.txt".to_string(), "x y/x y".to_string()]);
    let names_only: Vec<_> = files.iter().map(String::as_str).collect();
    let mut search = ready(&names_only);
    let mut cases = 0;
    for name in names {
        for (suffix, line) in suffixes {
            for pad in ["", " ", "  \t"] {
                cases += 1;
                let query = format!("{pad}{name}{suffix}{pad}");
                let whole = format!("{name}{suffix}");
                let (want, at) = match line {
                    Some(line) if !name.is_empty() => (name, Some(line)),
                    _ => (whole.as_str(), None),
                };
                let got = name_and_line(&query).map(|(n, l)| (n.trim(), l));
                let long = want.trim().chars().count() >= 2;
                // A name of spaces before a line number is trimmed away with the padding.
                if !name.is_empty() && name.trim().is_empty() {
                    continue;
                }
                assert_eq!(got, long.then_some((want.trim(), at)), "{query:?}");

                answer(&mut search, &query);
                let all = search.with_files(commands.clone(), &query);
                let listed = filter_palette(&all, &query);
                let plain = filter_palette(&commands, &query);
                assert_eq!(listed[..plain.len()], plain[..], "{query:?}");
                let found = &listed[plain.len()..];
                assert!(found.len() <= 8, "{query:?}");
                for entry in found {
                    assert_eq!(path_of(entry).map(|p| p.1), Some(at), "{query:?}");
                }
            }
        }
    }
    assert_eq!(cases, 10 * 7 * 3);
}

#[test]
fn a_folder_of_any_length_keeps_its_end() {
    for part in ["a", "é", "日", "👍"] {
        for count in 0..=120 {
            let folder = part.repeat(count);
            let path = match count {
                0 => "f.rs".to_string(),
                _ => format!("{folder}/f.rs"),
            };
            let found = hits(Path::new(ROOT), &[path], "f.rs");
            let subtitle = &found[0].subtitle;
            let kept = match count {
                0..=50 => folder.clone(),
                _ => format!("…{}", part.repeat(50)),
            };
            assert_eq!(subtitle, &kept, "{part} {count}");
        }
    }
}

#[test]
fn odd_places_give_the_files_of_their_repository_or_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let top = dir.path().join("répo 日本 dir");
    let deep = top.join("sub dir/ü");
    std::fs::create_dir_all(&deep).expect("folders");
    git(&top, &["init", "-q"]);

    // A repository without files is listed, and finds nothing.
    let (root, files) = load(&deep).expect("empty repository");
    assert!(files.is_empty(), "{files:?}");
    assert!(root.is_dir(), "{root:?}");

    std::fs::write(deep.join("Ünï code.rs"), "x").expect("file");
    git(&top, &["add", "-A"]);
    git(
        &top,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "one",
        ],
    );
    let tree = dir.path().join("linked tree");
    let tree_text = tree.to_string_lossy().into_owned();
    git(&top, &["worktree", "add", "-q", "-b", "side", &tree_text]);
    for cwd in [top.clone(), deep.clone(), tree.join("sub dir")] {
        let (root, files) = load(&cwd).expect("repository");
        assert_eq!(files, ["sub dir/ü/Ünï code.rs"], "{cwd:?}");
        assert!(root.join(&files[0]).is_file(), "{root:?}");
    }

    let bare = dir.path().join("bare.git");
    std::fs::create_dir(&bare).expect("folder");
    git(&bare, &["init", "-q", "--bare"]);
    for cwd in [top.join(".git"), bare, dir.path().to_path_buf()] {
        assert!(load(&cwd).is_none(), "{cwd:?}");
    }
}

#[test]
fn a_closed_search_takes_nothing() {
    let mut search = ready(&["ab.rs"]);
    let (ticket, root, files) = search.wanted("ab").expect("wanted");
    search.close();
    assert!(search.wanted("ab").is_none());
    let found = hits(&root, &files, "ab");
    assert!(!search.found(ticket, "ab".to_string(), "ab", found));
    assert!(!search.listed(ticket, listing(&["ab.rs"])));
    assert!(shown(&search, "ab").is_empty());
}
