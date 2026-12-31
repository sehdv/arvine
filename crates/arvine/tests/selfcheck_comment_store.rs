use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use arvine::comment_store::{load, quote_matches, save, Holder, Loaded, Saved};
use arvine::line_comments::Side;

const DAY: u64 = 24 * 60 * 60;
const FILE: &str = "comments.json";
const ASIDE: &str = "comments.json.damaged";

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn entry(text: &str) -> Saved {
    Saved {
        holder: Holder::Edit,
        repo: PathBuf::from("/repo"),
        file: "src/a.rs".into(),
        side: Side::New,
        line: 7,
        text: text.into(),
        quoted: "let a = 1;".into(),
        saved_at: now(),
    }
}

fn texts(loaded: &Loaded) -> Vec<&str> {
    loaded.comments.iter().map(|c| c.text.as_str()).collect()
}

fn names(home: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(home)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn odd_texts_and_paths_round_trip_in_order() {
    let home = tempfile::tempdir().unwrap();
    let odd = [
        "",
        "plain",
        "two\nlines\r\n\ttab",
        "\"quotes\" \\ back\\slash {[,:]}",
        "nul\0 esc\u{1b}[31m bidi\u{202e}",
        "\u{1f600} e\u{301} \u{4e2d}",
    ];
    let mut all = Vec::new();
    for (i, text) in odd.iter().enumerate() {
        let mut c = entry(text);
        c.holder = if i % 2 == 0 {
            Holder::Edit
        } else {
            Holder::Review
        };
        c.side = if i % 3 == 0 { Side::Old } else { Side::New };
        c.repo = PathBuf::from(format!("C:\\re po\\{text}"));
        c.file = format!("dir/{text}");
        c.quoted = text.to_string();
        c.line = [0, 1, usize::MAX][i % 3];
        all.push(c);
    }
    assert_eq!(save(home.path(), &all), Ok(0));
    let loaded = load(home.path());
    assert_eq!(loaded.comments, all);
    assert_eq!(loaded.problem, None);
    assert_eq!(names(home.path()), [FILE]);
}

/// The file is damaged: nothing loads, one line says why, the bytes are kept aside once.
fn assert_set_aside(bytes: &[u8], what: &str) {
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join(FILE), bytes).unwrap();
    let loaded = load(home.path());
    assert!(loaded.comments.is_empty(), "{what}");
    let reason = loaded
        .problem
        .unwrap_or_else(|| panic!("no reason: {what}"));
    assert!(!reason.contains(['\n', '\r']), "{what}: {reason:?}");
    assert!(reason.len() < 1000, "{what}");
    assert_eq!(names(home.path()), [ASIDE], "{what}");
    assert!(
        fs::read(home.path().join(ASIDE)).unwrap() == bytes,
        "{what}"
    );
    assert_eq!(load(home.path()), Loaded::default(), "{what}");
}

#[test]
fn every_cut_of_a_good_file_is_set_aside() {
    let home = tempfile::tempdir().unwrap();
    save(home.path(), &[entry("\u{1f600}")]).unwrap();
    let good = fs::read(home.path().join(FILE)).unwrap();
    for end in 0..good.len() {
        assert_set_aside(&good[..end], &format!("cut at {end}"));
    }
}

#[test]
fn damaged_files_are_set_aside() {
    let deep = "[".repeat(100_000);
    let variant = format!(
        r#"{{"comments":[{{"holder":"a\n{}","repo":"r","file":"f","side":"New","line":1,"text":"t","quoted":"q","saved_at":1}}]}}"#,
        "x".repeat(5000)
    );
    for bad in [
        "garbage",
        "null",
        "{}",
        r#"{"comments":5}"#,
        r#"{"comments":[{}]}"#,
        r#"{"comments":[]}x"#,
        &deep,
        &variant,
    ] {
        assert_set_aside(bad.as_bytes(), &bad[..bad.len().min(60)]);
    }
    assert_set_aside(b"\xff\xfe\x00", "not text");
    let mut large = br#"{"comments":[]}"#.to_vec();
    large.resize((1 << 20) + 1, b' ');
    assert_set_aside(&large, "too large");
}

#[test]
fn a_newer_damaged_file_replaces_the_one_kept() {
    let home = tempfile::tempdir().unwrap();
    for bad in ["first", "second"] {
        fs::write(home.path().join(FILE), bad).unwrap();
        assert!(load(home.path()).problem.is_some(), "{bad}");
    }
    assert_eq!(names(home.path()), [ASIDE]);
    assert_eq!(fs::read(home.path().join(ASIDE)).unwrap(), b"second");
    save(home.path(), &[entry("kept")]).unwrap();
    save(home.path(), &[]).unwrap();
    assert_eq!(names(home.path()), [ASIDE]);
}

#[test]
fn a_missing_file_is_empty_and_a_folder_in_its_place_is_left_alone() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(load(home.path()), Loaded::default());
    assert_eq!(load(&home.path().join("no/home")), Loaded::default());
    fs::create_dir(home.path().join(FILE)).unwrap();
    let loaded = load(home.path());
    assert!(loaded.comments.is_empty() && loaded.problem.is_some());
    assert_eq!(names(home.path()), [FILE]);
}

#[test]
fn unknown_fields_are_ignored() {
    let home = tempfile::tempdir().unwrap();
    let json = format!(
        r#"{{"version":9,"new":{{"a":[1]}},"comments":[{{"holder":"Review","repo":"r","file":"f","side":"Old","line":3,"text":"t","quoted":"q","saved_at":{},"mood":null}}]}}"#,
        now()
    );
    fs::write(home.path().join(FILE), json).unwrap();
    let loaded = load(home.path());
    assert_eq!(loaded.problem, None);
    assert_eq!(texts(&loaded), ["t"]);
    assert_eq!(loaded.comments[0].side, Side::Old);
    assert_eq!(loaded.comments[0].holder, Holder::Review);
}

#[test]
fn only_the_listed_fields_are_written() {
    let home = tempfile::tempdir().unwrap();
    save(home.path(), &[entry("t")]).unwrap();
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(home.path().join(FILE)).unwrap()).unwrap();
    let keys = |v: &serde_json::Value| {
        let mut keys: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    assert_eq!(keys(&json), ["comments", "version"]);
    assert_eq!(
        keys(&json["comments"][0]),
        ["file", "holder", "line", "quoted", "repo", "saved_at", "side", "text"]
    );
}

#[test]
fn the_newest_500_win() {
    let home = tempfile::tempdir().unwrap();
    for (count, left_out) in [(499, 0), (500, 0), (501, 1), (1200, 700)] {
        let all: Vec<Saved> = (0..count).map(|i| entry(&i.to_string())).collect();
        let same_time: Vec<Saved> = all
            .iter()
            .cloned()
            .map(|mut c| {
                c.saved_at = all[0].saved_at;
                c
            })
            .collect();
        assert_eq!(save(home.path(), &same_time), Ok(left_out), "{count}");
        assert_eq!(load(home.path()).comments, same_time[left_out..], "{count}");
    }
    // The time counts before the place in the list.
    let mut all: Vec<Saved> = (0..501).map(|i| entry(&i.to_string())).collect();
    for c in &mut all {
        c.saved_at = now();
    }
    all[200].saved_at -= DAY;
    assert_eq!(save(home.path(), &all), Ok(1));
    all.remove(200);
    assert_eq!(load(home.path()).comments, all);
}

#[test]
fn long_texts_and_quotes_are_cut_between_characters() {
    let home = tempfile::tempdir().unwrap();
    for c in ['a', '\u{1f600}', '\u{1}'] {
        for (length, text_left, quoted_left) in [
            (199, 199, 199),
            (201, 201, 200),
            (10_000, 10_000, 200),
            (10_001, 10_000, 200),
        ] {
            let long = c.to_string().repeat(length);
            let mut one = entry(&long);
            one.quoted = long;
            assert_eq!(save(home.path(), &[one]), Ok(0));
            let loaded = load(home.path());
            assert_eq!(loaded.comments[0].text, c.to_string().repeat(text_left));
            assert_eq!(loaded.comments[0].quoted, c.to_string().repeat(quoted_left));
        }
    }
}

#[test]
fn the_file_stays_loadable_and_the_newest_survive() {
    let home = tempfile::tempdir().unwrap();
    for c in ['a', '\u{1f600}', '\u{1}'] {
        let all: Vec<Saved> = (0..150)
            .map(|i| entry(&format!("{i:03}{}", c.to_string().repeat(9997))))
            .collect();
        let left_out = save(home.path(), &all).unwrap();
        let size = fs::metadata(home.path().join(FILE)).unwrap().len();
        assert!(size <= 1 << 20, "{size}");
        let loaded = load(home.path());
        assert_eq!(loaded.problem, None);
        assert_eq!(loaded.comments.len(), 150 - left_out);
        assert!(!loaded.comments.is_empty() && left_out > 0);
        let kept: Vec<&str> = texts(&loaded).iter().map(|t| &t[..3]).collect();
        let newest: Vec<String> = (left_out..150).map(|i| format!("{i:03}")).collect();
        assert_eq!(kept, newest);
        // One more of the same size would not have fitted.
        let one = size / loaded.comments.len() as u64;
        assert!(size + one + 100 > 1 << 20, "{size}");
    }
}

#[test]
fn entries_older_than_30_days_are_not_loaded() {
    let home = tempfile::tempdir().unwrap();
    let mut all = Vec::new();
    for (name, saved_at) in [
        ("young", now() - 30 * DAY + 60),
        ("old", now() - 30 * DAY - 60),
        ("ancient", 1),
        ("future", now() + 400 * DAY),
    ] {
        let mut c = entry(name);
        c.saved_at = saved_at;
        all.push(c);
    }
    save(home.path(), &all).unwrap();
    let loaded = load(home.path());
    assert_eq!(texts(&loaded), ["young", "future"]);
    assert_eq!(loaded.problem, None);
}

#[test]
fn the_time_is_set_once() {
    let home = tempfile::tempdir().unwrap();
    let mut new = entry("new");
    new.saved_at = 0;
    let mut earlier = entry("earlier");
    earlier.saved_at = now() - 5 * DAY;
    let before = now();
    save(home.path(), &[new, earlier.clone()]).unwrap();
    let first = load(home.path()).comments;
    assert!((before..=now()).contains(&first[0].saved_at));
    assert_eq!(first[1], earlier);
    save(home.path(), &first).unwrap();
    assert_eq!(load(home.path()).comments, first);
}

#[test]
fn an_empty_list_removes_the_file() {
    let home = tempfile::tempdir().unwrap();
    let inner = home.path().join("made/by/save");
    assert_eq!(save(&inner, &[]), Ok(0));
    save(&inner, &[entry("t")]).unwrap();
    assert_eq!(save(&inner, &[]), Ok(0));
    assert!(names(&inner).is_empty());
    assert_eq!(save(&inner, &[]), Ok(0));
}

#[test]
fn a_failed_save_says_so() {
    let home = tempfile::tempdir().unwrap();
    let not_a_folder = home.path().join("plain");
    fs::write(&not_a_folder, "x").unwrap();
    assert!(save(&not_a_folder, &[entry("t")]).is_err());
    assert_eq!(fs::read(&not_a_folder).unwrap(), b"x");
    fs::create_dir(home.path().join(FILE)).unwrap();
    assert!(save(home.path(), &[entry("t")]).is_err());
    assert_eq!(names(home.path()), [FILE, "plain"]);
}

#[cfg(unix)]
#[test]
fn only_the_owner_reads_the_file_and_a_refused_save_keeps_the_old_one() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    save(home.path(), &[entry("old")]).unwrap();
    let path = home.path().join(FILE);
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    fs::set_permissions(home.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let refused = save(home.path(), &[entry("new")]);
    fs::set_permissions(home.path(), fs::Permissions::from_mode(0o700)).unwrap();
    // Root may write anyway.
    if refused.is_err() {
        assert_eq!(texts(&load(home.path())), ["old"]);
    }
}

#[test]
fn writers_at_once_never_mix() {
    let home = tempfile::tempdir().unwrap();
    let lists: Vec<Vec<Saved>> = (0..4)
        .map(|writer| {
            (0..20 + writer * 20)
                .map(|_| entry(&writer.to_string().repeat(500)))
                .collect()
        })
        .collect();
    save(home.path(), &lists[0]).unwrap();
    let saved = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for list in &lists {
            scope.spawn(|| {
                for _ in 0..10 {
                    if save(home.path(), list).is_ok() {
                        saved.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
        scope.spawn(|| {
            for _ in 0..50 {
                let loaded = load(home.path());
                assert_eq!(loaded.problem, None);
                assert!(lists.contains(&loaded.comments));
            }
        });
    });
    assert!(saved.load(Ordering::Relaxed) > 0);
    assert!(lists.contains(&load(home.path()).comments));
    assert_eq!(names(home.path()), [FILE]);
}

#[test]
fn a_full_line_matches_its_stored_quote() {
    let long = "\u{1f600}".repeat(200);
    let longer = format!("{long}tail");
    let short = "a".repeat(199);
    for (line, quoted, matches) in [
        ("let a;", "let a;", true),
        ("", "", true),
        ("let a; more", "let a;", false),
        ("x", "", false),
        (&long, &long, true),
        (&longer, &long, true),
        (&longer, &longer, true),
        (&long, &longer, false),
        (&format!("{short}ab"), &short, false),
        (&format!("x{long}"), &long, false),
    ] {
        assert_eq!(quote_matches(line, quoted), matches, "{line} / {quoted}");
    }
}

#[test]
fn a_file_of_exactly_the_limit_keeps_every_comment() {
    let home = tempfile::tempdir().unwrap();
    let list = |last: usize| {
        let mut all: Vec<Saved> = (0..114).map(|_| entry(&"a".repeat(9_000))).collect();
        all.push(entry(&"b".repeat(last)));
        all
    };
    let size = |all: &[Saved]| {
        assert_eq!(save(home.path(), all), Ok(0));
        fs::metadata(home.path().join(FILE)).unwrap().len() as usize
    };
    let last = (1 << 20) - size(&list(0));
    assert!(last < 10_000, "{last}");
    assert_eq!(size(&list(last)), 1 << 20);
    assert_eq!(load(home.path()).comments.len(), 115);
    assert_eq!(save(home.path(), &list(last + 1)), Ok(1));
    assert_eq!(load(home.path()).problem, None);
}

#[test]
fn what_is_kept_is_always_the_newest_that_fit() {
    let home = tempfile::tempdir().unwrap();
    let base = now() - DAY;
    let mut cases = 0;
    for step in [1, 97] {
        for count in [2, 130, 500, 640] {
            let all: Vec<Saved> = (0..count)
                .map(|i| {
                    let length = (i * step * 131) % 10_001;
                    let mut c = entry(&"z".repeat(length));
                    c.line = i;
                    c.saved_at = base + ((i * step) % 13) as u64;
                    c
                })
                .collect();
            let left_out = save(home.path(), &all).unwrap();
            assert!(fs::metadata(home.path().join(FILE)).unwrap().len() <= 1 << 20);
            let mut order: Vec<usize> = (0..count).collect();
            order.sort_by_key(|&i| (all[i].saved_at, i));
            let mut want = order.split_off(left_out);
            want.sort_unstable();
            let got: Vec<usize> = load(home.path()).comments.iter().map(|c| c.line).collect();
            assert_eq!(got, want, "step {step} count {count}");
            cases += 1;
        }
    }
    assert_eq!(cases, 8);
}

#[test]
fn every_missing_or_wrong_field_is_set_aside() {
    let good = serde_json::json!({
        "holder": "Edit", "repo": "r", "file": "f", "side": "New",
        "line": 1, "text": "t", "quoted": "q", "saved_at": 1
    });
    let mut cases = 0;
    for field in good.as_object().unwrap().keys() {
        let wrong = [None, Some("null"), Some("{}"), Some("[]"), Some("-1.5")];
        for value in wrong {
            let mut one = good.clone();
            match value {
                Some(v) => one[field] = serde_json::from_str(v).unwrap(),
                None => drop(one.as_object_mut().unwrap().remove(field)),
            }
            let json = serde_json::json!({ "comments": [good.clone(), one] }).to_string();
            assert_set_aside(json.as_bytes(), &format!("{field} = {value:?}"));
            cases += 1;
        }
        let twice = format!(
            r#"{{"comments":[{{"{field}":{},{}]}}"#,
            good[field],
            &good.to_string()[1..]
        );
        assert_set_aside(twice.as_bytes(), &format!("{field} twice"));
        cases += 1;
    }
    assert_eq!(cases, 48);
}

#[test]
fn the_reason_is_one_plain_line_whatever_the_file_says() {
    for c in [
        '\n', '\r', '\t', '\0', '\u{1b}', '\u{85}', '\u{2028}', '\u{2029}',
    ] {
        let home = tempfile::tempdir().unwrap();
        let holder = serde_json::to_string(&format!("a{c}b")).unwrap();
        let json = format!(r#"{{"comments":[{{"holder":{holder}}}]}}"#);
        fs::write(home.path().join(FILE), json).unwrap();
        let reason = load(home.path()).problem.unwrap();
        let broken = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
        assert!(!reason.contains(broken), "{c:?}: {reason:?}");
    }
}

#[test]
fn any_changed_byte_either_loads_or_is_set_aside_whole() {
    let home = tempfile::tempdir().unwrap();
    save(home.path(), &[entry("one")]).unwrap();
    let good = fs::read(home.path().join(FILE)).unwrap();
    let mut cases = 0;
    for at in 0..good.len() {
        // Each kind of byte in turn, to write fewer files.
        for byte in [[0, b'"', b'}', 0xff][at % 4]] {
            let mut bad = good.clone();
            bad[at] = byte;
            fs::write(home.path().join(FILE), &bad).unwrap();
            let loaded = load(home.path());
            let kept = if loaded.problem.is_some() {
                ASIDE
            } else {
                FILE
            };
            assert_eq!(
                fs::read(home.path().join(kept)).unwrap(),
                bad,
                "{at} {byte}"
            );
            assert_eq!(home.path().join(FILE).exists(), kept == FILE, "{at} {byte}");
            assert!(loaded.comments.len() <= 1);
            cases += 1;
        }
    }
    assert_eq!(cases, good.len());
}

#[test]
fn a_saved_quote_matches_its_line_and_no_changed_one() {
    let home = tempfile::tempdir().unwrap();
    let chars = ['a', ' ', '\u{e9}', '\u{1f600}', '\t'];
    let lengths = [0, 1, 199, 200, 201, 450];
    for length in lengths {
        let line: Vec<char> = (0..length).map(|i| chars[i % chars.len()]).collect();
        let text = |chars: &[char]| chars.iter().collect::<String>();
        let mut one = entry("t");
        one.quoted = text(&line);
        save(home.path(), &[one]).unwrap();
        let quoted = load(home.path()).comments[0].quoted.clone();
        assert!(quote_matches(&text(&line), &quoted), "{length}");
        for at in [0, 198, 199, 200, 449] {
            if at >= length {
                continue;
            }
            let mut other = line.clone();
            other[at] = 'X';
            // Past the cut nothing is known.
            assert_eq!(
                quote_matches(&text(&other), &quoted),
                at >= 200,
                "{length} {at}"
            );
        }
        let longer = format!("{}+", text(&line));
        assert_eq!(quote_matches(&longer, &quoted), length >= 200, "{length}");
    }
}

#[test]
fn saving_what_was_loaded_writes_the_same_file() {
    let home = tempfile::tempdir().unwrap();
    let mut new = entry(&"\u{1f600}\"".repeat(6_000));
    new.saved_at = 0;
    new.quoted = "\\".repeat(500);
    let mut far = entry("far");
    far.saved_at = u64::MAX;
    save(home.path(), &[new, far]).unwrap();
    let first = fs::read(home.path().join(FILE)).unwrap();
    let loaded = load(home.path()).comments;
    assert_eq!(loaded.len(), 2);
    assert_eq!(save(home.path(), &loaded), Ok(0));
    assert_eq!(fs::read(home.path().join(FILE)).unwrap(), first);
}

#[test]
fn a_path_that_cannot_be_written_costs_only_its_comment() {
    #[cfg(windows)]
    let odd: std::ffi::OsString = std::os::windows::ffi::OsStringExt::from_wide(&[0xd800]);
    #[cfg(unix)]
    let odd: std::ffi::OsString = std::os::unix::ffi::OsStringExt::from_vec(vec![0xff]);
    let home = tempfile::tempdir().unwrap();
    let mut bad = entry("bad");
    bad.repo = PathBuf::from(odd);
    assert_eq!(save(home.path(), &[entry("a"), bad, entry("b")]), Ok(1));
    assert_eq!(texts(&load(home.path())), ["a", "b"]);
}

#[test]
fn a_deep_unknown_field_and_a_long_home_path_load() {
    let home = tempfile::tempdir().unwrap();
    let mut long = home.path().to_path_buf();
    for _ in 0..8 {
        long.push("a long folder name \u{e9} 0123456789 0123456789");
    }
    assert!(long.as_os_str().len() > 300);
    save(&long, &[entry("t")]).unwrap();
    assert_eq!(texts(&load(&long)), ["t"]);
    let deep = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
    fs::write(
        long.join(FILE),
        format!(r#"{{"new":{deep},"comments":[]}}"#),
    )
    .unwrap();
    assert_eq!(load(&long), Loaded::default());
}

#[test]
fn saving_and_removing_at_once_never_reports_a_problem() {
    let home = tempfile::tempdir().unwrap();
    let list = [entry(&"x".repeat(5_000))];
    let done = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..50 {
                let _ = save(home.path(), &list);
                let _ = save(home.path(), &[]);
            }
            done.store(1, Ordering::Relaxed);
        });
        scope.spawn(|| {
            let mut loads = 0;
            while done.load(Ordering::Relaxed) == 0 || loads < 50 {
                let loaded = load(home.path());
                assert_eq!(loaded.problem, None);
                assert!(loaded.comments.is_empty() || loaded.comments == list);
                loads += 1;
            }
        });
    });
}
