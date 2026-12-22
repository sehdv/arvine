use std::fs;
use std::path::Path;
use std::time::Duration;

use arvine_runner::builtins::run_builtin;
use arvine_runner::cache::RamCache;
use arvine_runner::exec::{self, Job};

const LONG: Duration = Duration::from_secs(300);

fn builtin(cache: &RamCache, dir: &Path, name: &str, args: &[&str]) -> Result<String, String> {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    run_builtin(cache, dir, name, &args).expect("built-in")
}

fn fresh(dir: &Path, name: &str, args: &[&str]) -> String {
    builtin(&RamCache::new(1 << 20, LONG), dir, name, args).expect("success")
}

// `diff` compares lossily decoded text, so different bytes can look equal.

#[test]
fn diff_reports_files_that_differ_only_in_invalid_utf8() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("a"), b"caf\xe9\n").expect("write");
    fs::write(dir.path().join("b"), b"caf\xe8\n").expect("write");
    let cache = RamCache::new(1 << 20, LONG);
    // An error is also honest; an empty success claims the files match.
    let shown = builtin(&cache, dir.path(), "diff", &["a", "b"]);
    assert_ne!(
        shown,
        Ok(String::new()),
        "different files reported as equal"
    );
}

#[test]
fn diff_is_empty_only_for_identical_bytes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = RamCache::new(1 << 20, LONG);
    let pairs: [(&[u8], &[u8]); 5] = [
        (b"\xff", b"\xfe"),
        (b"x\n\x80\ny\n", b"x\n\x81\ny\n"),
        (b"\xff\n", "\u{fffd}\n".as_bytes()),
        (b"\0\xc3\n", b"\0\xc4\n"),
        (b"\xe2\x82\n", b"\xe2\x83\n"),
    ];
    let mut equal = Vec::new();
    for (old, new) in pairs {
        fs::write(dir.path().join("a"), old).expect("write");
        fs::write(dir.path().join("b"), new).expect("write");
        // A cache per pair keeps this about decoding, not staleness.
        let cache_for_pair = RamCache::new(0, LONG);
        if builtin(&cache_for_pair, dir.path(), "diff", &["a", "b"]) == Ok(String::new()) {
            equal.push((old, new));
        }
    }
    assert!(equal.is_empty(), "reported as equal: {equal:?}");
    assert_eq!(
        builtin(&cache, dir.path(), "diff", &["a", "a"]),
        Ok(String::new())
    );
}

// `outline` names `macro_rules!` as a definition but the trailing `\b` can never match it.

#[test]
fn outline_lists_macro_rules() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("m.rs"), "macro_rules! square {\n}\n").expect("write");
    assert_eq!(
        fresh(dir.path(), "outline", &["m.rs"]),
        "1:macro_rules! square {\n"
    );
}

#[test]
fn outline_lists_every_definition_kind_it_names() {
    let kinds = [
        "fn a() {}",
        "func a() {}",
        "function a() {}",
        "def a():",
        "class A {}",
        "struct A;",
        "enum A {}",
        "trait A {}",
        "impl A {}",
        "interface A {}",
        "type A = B;",
        "mod a;",
        "const A: u8 = 1;",
        "static A: u8 = 1;",
        "let a = 1;",
        "macro_rules! a {}",
        "macro_rules!a {}",
    ];
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("s"), kinds.join("\n")).expect("write");
    let shown = fresh(dir.path(), "outline", &["s"]);
    let missing: Vec<_> = kinds.iter().filter(|k| !shown.contains(*k)).collect();
    assert!(missing.is_empty(), "not listed: {missing:?}");
}

// Paths under the filesystem root lose their leading slash and so name other files.

#[test]
fn fd_keeps_the_root_in_printed_paths() {
    let dir = tempfile::tempdir().expect("tempdir");
    let shown = fresh(dir.path(), "fd", &["", "/"]);
    let first = shown.lines().next().expect("an entry under /");
    assert!(
        first.starts_with('/'),
        "printed {first:?} for a hit under /"
    );
}

#[test]
fn printed_paths_resolve_from_cwd_for_every_root_spelling() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("sub")).expect("mkdir");
    fs::write(dir.path().join("sub/f.txt"), "x\n").expect("write");
    let absolute = dir.path().to_str().expect("utf-8 path");
    let mut roots = vec![
        ".", "./", "sub", "sub/", "./sub", "sub/..", absolute, "/", "//",
    ];
    if cfg!(windows) {
        roots.push("\\");
        // `//` starts a network path on Windows.
        roots.retain(|r| *r != "//");
    }
    let mut lost = Vec::new();
    for root in roots {
        let shown = fresh(dir.path(), "fd", &["", root]);
        let first = shown.lines().next().expect("an entry").to_owned();
        if fs::symlink_metadata(dir.path().join(&first)).is_err() {
            lost.push((root, first));
        }
    }
    assert!(lost.is_empty(), "printed paths that do not exist: {lost:?}");
}

// The cache trusts mtime and length alone, so a same-length rewrite can be served stale.

fn rewrite_keeping_mtime(path: &Path, content: &str) {
    let before = fs::metadata(path)
        .and_then(|m| m.modified())
        .expect("mtime");
    fs::write(path, content).expect("write");
    let file = fs::File::options().write(true).open(path).expect("open");
    file.set_modified(before).expect("set mtime");
}

#[test]
fn cat_sees_a_same_length_rewrite_with_the_same_mtime() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("f");
    fs::write(&path, "one\n").expect("write");
    let cache = RamCache::new(1 << 20, LONG);
    assert_eq!(
        builtin(&cache, dir.path(), "cat", &["f"]).as_deref(),
        Ok("one\n")
    );
    rewrite_keeping_mtime(&path, "two\n");
    assert_eq!(
        builtin(&cache, dir.path(), "cat", &["f"]).as_deref(),
        Ok("two\n")
    );
}

#[test]
fn no_builtin_serves_stale_content_after_a_rewrite() {
    let cases: [(&str, &[&str]); 5] = [
        ("cat", &["f"]),
        ("rg", &["fn", "f"]),
        ("slice", &["f", "1", "1"]),
        ("outline", &["f"]),
        ("diff", &["empty", "f"]),
    ];
    let mut stale = Vec::new();
    for (name, args) in cases {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f");
        fs::write(dir.path().join("empty"), "").expect("write");
        fs::write(&path, "fn one() {}\n").expect("write");
        let cache = RamCache::new(1 << 20, LONG);
        builtin(&cache, dir.path(), name, args).expect("first read");
        rewrite_keeping_mtime(&path, "fn two() {}\n");
        let shown = builtin(&cache, dir.path(), name, args).expect("second read");
        if !shown.contains("two") {
            stale.push(name);
        }
    }
    assert!(stale.is_empty(), "served old content: {stale:?}");
}

// A relative program path means a different file on Windows than on Unix.

fn copied_program(dir: &Path, name: &str) {
    let me = std::env::current_exe().expect("test binary");
    fs::copy(me, dir.join(name)).expect("copy");
}

fn list_job(program: &str, cwd: &Path) -> Job {
    Job {
        program: program.into(),
        args: vec!["--list".into()],
        cwd: cwd.to_path_buf(),
        timeout: LONG,
    }
}

#[test]
fn relative_program_is_resolved_against_cwd() {
    let dir = tempfile::tempdir().expect("tempdir");
    copied_program(dir.path(), "tool.exe");
    let out = exec::run(&list_job("./tool.exe", dir.path())).expect("program in cwd starts");
    assert_eq!(out.code, Some(0));
}

#[test]
fn every_relative_program_spelling_is_resolved_against_cwd_alone_and_in_a_batch() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(dir.path().join("bin/deep")).expect("mkdir");
    copied_program(dir.path(), "tool.exe");
    copied_program(&dir.path().join("bin"), "tool.exe");
    let mut jobs = vec![
        list_job("./tool.exe", dir.path()),
        list_job("bin/tool.exe", dir.path()),
        list_job("../tool.exe", &dir.path().join("bin")),
        list_job("../../bin/tool.exe", &dir.path().join("bin/deep")),
    ];
    if cfg!(windows) {
        jobs.push(list_job(r".\tool.exe", dir.path()));
        jobs.push(list_job(r"bin\tool.exe", dir.path()));
    }
    let results = exec::run_batch(&jobs);
    let failed: Vec<_> = jobs
        .iter()
        .zip(results)
        .filter(|(_, r)| !r.as_ref().is_ok_and(|o| o.code == Some(0)))
        .map(|(j, r)| (j.program.clone(), r.map(|o| o.code)))
        .collect();
    assert!(failed.is_empty(), "not started from cwd: {failed:?}");
}

// A timeout on Unix kills only the direct child; what it started keeps running.

#[cfg(unix)]
fn survives_timeout(script: &str) -> bool {
    let dir = tempfile::tempdir().expect("tempdir");
    let out = exec::run(&Job {
        program: "sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: dir.path().to_path_buf(),
        timeout: Duration::from_millis(300),
    })
    .expect("run");
    assert!(out.timed_out);
    std::thread::sleep(Duration::from_secs(4));
    dir.path().join("survived").exists()
}

#[cfg(unix)]
#[test]
fn timeout_kills_a_grandchild_on_unix() {
    assert!(!survives_timeout("(sleep 2; echo x >survived) & wait"));
}

#[cfg(unix)]
#[test]
fn timeout_kills_the_whole_tree_on_unix() {
    for script in [
        "sh -c 'sleep 2; echo x >survived'; true",
        "sh -c 'sh -c \"sleep 2; echo x >survived\"; true'; true",
        "(sleep 2; echo x >survived) | cat",
    ] {
        assert!(!survives_timeout(script), "survived: {script}");
    }
}
