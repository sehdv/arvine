//! Names and messages with bytes that are not UTF-8, which a locale can trip on.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use arvine_mux::history::find_commits;

fn git(cwd: &Path, args: &[&str], input: &[u8]) -> String {
    let mut child = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input)
        .expect("write");
    let out = child.wait_with_output().expect("wait");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

#[test]
fn bytes_that_are_not_utf8_hide_nothing_around_them() {
    let repo = tempfile::tempdir().expect("folder");
    let cwd = repo.path();
    git(cwd, &["init", "-q", "-b", "main"], b"");
    let tree = git(cwd, &["write-tree"], b"");
    // The name and the message, each with the bytes before or after the words.
    let held: [(&[u8], &[u8]); 4] = [
        (b"\xff\xfe Quokka J\xc3\xbcrgen", b"m"),
        (b"Quokka J\xc3\xbcrgen \xff\xfe", b"m"),
        (b"a", b"\xff\xfe Quokka J\xc3\xbcrgen"),
        (b"a", b"Quokka J\xc3\xbcrgen \xff\xfe"),
    ];
    for (name, message) in held {
        let mut text = format!("tree {tree}\nauthor ").into_bytes();
        text.extend(name);
        text.extend(b" <a@b> 5 +0000\ncommitter c <c@d> 7 +0000\n\n");
        text.extend(message);
        text.push(b'\n');
        let args = [
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--stdin",
            "--literally",
        ];
        let id = git(cwd, &args, &text);
        git(cwd, &["update-ref", "HEAD", &id], b"");
        // ASCII text goes as a regular expression, other text as fixed text.
        for wanted in ["quokka", "Jürgen", "quokka J"] {
            let found = find_commits(cwd, wanted, 9).expect(wanted);
            let found: Vec<String> = found.into_iter().map(|c| c.id).collect();
            assert_eq!(
                found,
                std::slice::from_ref(&id),
                "{wanted} in {name:?} {message:?}"
            );
        }
    }
}
