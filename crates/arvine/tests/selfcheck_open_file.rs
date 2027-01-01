//! `arvine open FILE[:LINE]` asks the running window to show a file.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command as Program, Output, Stdio};
use std::time::{Duration, Instant};

use arvine::cli::{parse_args, Command};
use arvine_mux::ipc::{IpcCommand, IpcResponse};
use serde_json::{json, Value};

fn parse(words: &[&str]) -> Result<Command, String> {
    let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
    parse_args(&words)
}

#[test]
fn open_takes_exactly_one_file() {
    let good: [(&[&str], &str); 8] = [
        (&["open", "a.rs"], "a.rs"),
        (&["open", "a.rs:12"], "a.rs:12"),
        (&["open", "a.rs:12:5"], "a.rs:12:5"),
        (&["open", "C:\\x.rs:3"], "C:\\x.rs:3"),
        (&["open", "my file.rs"], "my file.rs"),
        (&["open", "--", "-x"], "-x"),
        (&["open", "--", "--"], "--"),
        (&["open", "--", "a.rs"], "a.rs"),
    ];
    for (words, name) in good {
        let file = name.to_string();
        assert_eq!(parse(words), Ok(Command::Open { file }), "{words:?}");
    }
    let bad: [&[&str]; 10] = [
        &["open"],
        &["open", "a", "b"],
        &["open", ""],
        &["open", "-x"],
        &["open", "--json"],
        &["open", "-"],
        &["open", "--"],
        &["open", "--", ""],
        &["open", "--", "a", "b"],
        &["open", "a", "--"],
    ];
    for words in bad {
        assert!(parse(words).is_err(), "{words:?}");
    }
}

/// The caller's folder, spelled the way the program itself will see it.
struct Caller {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    home: PathBuf,
}

fn caller() -> Caller {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut root = dir.path().to_path_buf();
    if cfg!(unix) {
        root = root.canonicalize().expect("real temp dir");
    }
    let folder = root.join("work");
    let home = root.join("home");
    std::fs::create_dir_all(&folder).expect("work dir");
    std::fs::create_dir_all(&home).expect("home dir");
    Caller {
        _dir: dir,
        folder,
        home,
    }
}

fn program(at: &Caller, words: &[&str], pane: Option<&str>) -> Program {
    let mut program = Program::new(env!("CARGO_BIN_EXE_arvine"));
    program
        .args(words)
        .current_dir(&at.folder)
        .env("ARVINE_HOME", &at.home)
        .env_remove("ARVINE_PANE")
        .env_remove("ARVINE_WORKSPACE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(pane) = pane {
        program.env("ARVINE_PANE", pane);
    }
    program
}

fn write_address(home: &Path, listener: &TcpListener) {
    let addr = listener.local_addr().expect("address").to_string();
    let info = json!({ "addr": addr, "key": "k" }).to_string();
    std::fs::write(home.join("ipc.json"), info).expect("ipc.json");
}

/// Runs the program against a window that answers `reply`, or hangs up without one.
/// Returns what the program printed and the command it sent, if it sent one.
fn ask(at: &Caller, words: &[&str], pane: Option<&str>, reply: Option<&str>) -> (Output, Value) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    write_address(&at.home, &listener);
    let mut child = program(at, words, pane).spawn().expect("start arvine");
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut sent = Value::Null;
    while child.try_wait().expect("wait").is_none() {
        assert!(Instant::now() < deadline, "{words:?} did not end");
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        stream.set_nonblocking(false).expect("blocking");
        let mut line = String::new();
        BufReader::new(&stream)
            .read_line(&mut line)
            .expect("request");
        sent = serde_json::from_str::<Value>(&line).expect("json")["command"].take();
        if let Some(reply) = reply {
            writeln!(stream, "{reply}").expect("reply");
        }
    }
    (child.wait_with_output().expect("output"), sent)
}

fn reply(response: &IpcResponse) -> String {
    serde_json::to_string(response).expect("json")
}

fn show(path: PathBuf, line: Option<u32>, pane_id: Option<u64>) -> Value {
    let command = IpcCommand::ShowFile {
        path,
        line,
        pane_id,
    };
    serde_json::to_value(command).expect("json")
}

fn check(at: &Caller, words: &[&str], path: PathBuf, line: Option<u32>) {
    let ok = reply(&IpcResponse::Ok);
    let (out, sent) = ask(at, words, None, Some(&ok));
    assert!(out.status.success(), "{words:?}: {out:?}");
    assert_eq!(sent, show(path, line, None), "{words:?}");
}

#[test]
fn the_window_is_asked_for_the_file_in_the_callers_folder() {
    let at = caller();
    let here = |name: &str| at.folder.join(name);
    let cases: [(&str, PathBuf, Option<u32>); 7] = [
        ("name", here("name"), None),
        ("sub/name", here("sub").join("name"), None),
        ("name:12", here("name"), Some(12)),
        ("name:12:5", here("name"), Some(12)),
        ("sub/name:7", here("sub").join("name"), Some(7)),
        ("name:0", here("name:0"), None),
        ("name:x", here("name:x"), None),
    ];
    for (asked, path, line) in cases {
        check(&at, &["open", asked], path, line);
    }
    check(&at, &["open", "--", "-name:3"], here("-name"), Some(3));
    let far = at.home.join("far.rs");
    let far_text = far.to_str().expect("utf-8");
    check(&at, &["open", far_text], far.clone(), None);
    check(&at, &["open", &format!("{far_text}:9")], far, Some(9));
    if cfg!(windows) {
        let drive = PathBuf::from("C:\\x.rs");
        check(&at, &["open", "C:\\x.rs:3"], drive, Some(3));
    }
}

#[test]
fn every_name_with_every_ending_is_split_the_same_way() {
    let at = caller();
    let names = [
        "plain",
        "with space.rs",
        "\u{fc}n\u{ef} \u{540d}.rs",
        ".hidden",
        "a.tar.gz",
        "sub/deeper/leaf",
    ];
    // What follows the name, what of it stays in the name, and the line.
    let endings: [(&str, &str, Option<u32>); 11] = [
        ("", "", None),
        (":1", "", Some(1)),
        (":4294967295", "", Some(u32::MAX)),
        (":12:5", "", Some(12)),
        (":1:2:3", ":1", Some(2)),
        ("::3", ":", Some(3)),
        (":4294967296", ":4294967296", None),
        (":0", ":0", None),
        (":", ":", None),
        (":x", ":x", None),
        (":-1", ":-1", None),
    ];
    let mut ran = 0;
    for name in names {
        for (ending, kept, line) in endings {
            let asked = format!("{name}{ending}");
            let mut path = at.folder.clone();
            path.extend(format!("{name}{kept}").split('/'));
            check(&at, &["open", &asked], path, line);
            ran += 1;
        }
    }
    assert_eq!(ran, 66);
    let up = if cfg!(windows) {
        at.folder.join("name")
    } else {
        at.folder.join("..").join("work").join("name")
    };
    check(&at, &["open", "../work/name:2"], up, Some(2));
}

#[test]
fn a_one_letter_name_with_a_line_is_not_a_drive() {
    let at = caller();
    let first = at.folder.to_str().and_then(|f| f.chars().next());
    // The letter of the caller's own drive, where "c:12" also reads as "12" on drive C.
    let letter = first.filter(char::is_ascii_alphabetic).unwrap_or('c');
    std::fs::write(at.folder.join(letter.to_string()), "x").expect("file");
    std::fs::write(at.folder.join("12"), "x").expect("file");
    let path = at.folder.join(letter.to_string());
    check(&at, &["open", &format!("{letter}:12")], path, Some(12));
}

#[test]
fn a_file_with_exactly_that_name_wins_over_the_line() {
    let at = caller();
    // On NTFS this writes a stream of "name", which the window would refuse.
    std::fs::write(at.folder.join("name:12"), "x").expect("file");
    let (whole, line) = if cfg!(windows) {
        ("name", Some(12))
    } else {
        ("name:12", None)
    };
    check(&at, &["open", "name:12"], at.folder.join(whole), line);
    check(
        &at,
        &["open", "name:12:5"],
        at.folder.join("name"),
        Some(12),
    );
    check(&at, &["open", "name:13"], at.folder.join("name"), Some(13));
    // A folder is not a file.
    std::fs::create_dir_all(at.folder.join("src")).expect("dir");
    check(&at, &["open", "src:4"], at.folder.join("src"), Some(4));
}

#[test]
fn the_asking_pane_is_named_when_the_environment_says_which() {
    let at = caller();
    let ok = reply(&IpcResponse::Ok);
    let cases = [
        (Some("7"), Some(7)),
        (Some("x"), None),
        (Some(""), None),
        (None, None),
    ];
    for (env, pane) in cases {
        let (out, sent) = ask(&at, &["open", "a"], env, Some(&ok));
        assert!(out.status.success(), "{env:?}: {out:?}");
        assert_eq!(sent, show(at.folder.join("a"), None, pane), "{env:?}");
    }
}

#[test]
fn only_an_ok_from_the_window_is_success() {
    let at = caller();
    let refusal = "that is not a file you can see";
    let refused = reply(&IpcResponse::Error {
        message: refusal.to_string(),
    });
    let (out, _) = ask(&at, &["open", "a"], None, Some(&refused));
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(refusal),
        "{out:?}"
    );

    let other = reply(&IpcResponse::PaneCreated {
        workspace_id: 1,
        pane_id: 2,
    });
    for answer in [Some(other.as_str()), Some("not json"), None] {
        let (out, _) = ask(&at, &["open", "a"], None, answer);
        assert!(!out.status.success(), "{answer:?}: {out:?}");
    }
}

#[test]
fn without_a_window_open_says_what_other_commands_say() {
    let at = caller();
    let same = || {
        let run = |words: &[&str]| program(&at, words, None).output().expect("arvine");
        let (open, ls) = (run(&["open", "a"]), run(&["ls"]));
        assert!(!open.status.success() && !ls.status.success());
        assert!(!ls.stderr.is_empty());
        assert_eq!(
            String::from_utf8_lossy(&open.stderr),
            String::from_utf8_lossy(&ls.stderr)
        );
    };
    same();
    // An address left behind by a window that is gone.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    write_address(&at.home, &listener);
    drop(listener);
    same();
}

#[test]
fn readme_lists_open_in_forms_that_parse() {
    let readme = include_str!("../../../README.md");
    let section = readme.split("## CLI Commands").nth(1).expect("section");
    let block = section.split("```").nth(1).expect("code block");
    let line = block
        .lines()
        .find(|l| l.starts_with("arvine open "))
        .expect("an arvine open line");
    let synopsis = line.split('#').next().unwrap_or_default();
    let full = synopsis.replace(['[', ']'], "").replace("<file>", "a.rs");
    for text in [full.clone(), full.replace(" -- ", " ")] {
        let words: Vec<&str> = text.split_whitespace().skip(1).collect();
        assert!(matches!(parse(&words), Ok(Command::Open { .. })), "{text}");
    }
}
