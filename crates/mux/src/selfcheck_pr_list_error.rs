//! Attack tests for the text shown when `gh pr list` fails. They pin behaviour, not wording.

use std::process::{Command, ExitStatus};

use super::pr_list_error;

fn statuses() -> [ExitStatus; 2] {
    let run = |arg: &str| Command::new("git").arg(arg).output().expect("git").status;
    [run("--version"), run("no-such-command")]
}

/// Lines that can stand before and after the line that names the fault.
fn around(line: &str) -> Vec<Vec<u8>> {
    let huge = "x\n".repeat(100_000);
    let before: [&[u8]; 5] = [
        b"",
        b"failed to run git: fatal: ",
        b"[git.exe remote -v]\r\n",
        "warning: \u{e9}\u{65e5}\n".as_bytes(),
        huge.as_bytes(),
    ];
    let after: [&[u8]; 6] = [
        b"",
        b"\n",
        b"\r\n",
        b" (or any of the parent directories): .git\n",
        b"\r\nsecond line\r\n",
        b"\n\xff\xfe\x00",
    ];
    let mut all = Vec::new();
    for a in before {
        for b in after {
            all.push([a, line.as_bytes(), b].concat());
        }
    }
    all
}

#[test]
fn a_known_fault_is_one_plain_line_whatever_stands_around_it() {
    let statuses = statuses();
    let mut kinds = Vec::new();
    for phrase in ["not a git repository", "no git remotes found"] {
        let cases = around(phrase);
        assert_eq!(cases.len(), 30);
        let plain = pr_list_error(phrase.as_bytes(), statuses[1]);
        assert!(!plain.is_empty() && !plain.contains('\n'), "{plain:?}");
        for part in ["fatal", "git.exe", "parent", "exited with", "gh "] {
            assert!(!plain.contains(part), "{plain:?} shows {part:?}");
        }
        for (i, stderr) in cases.iter().enumerate() {
            for status in statuses {
                assert_eq!(pr_list_error(stderr, status), plain, "{phrase}, case {i}");
            }
        }
        kinds.push(plain);
    }
    assert_ne!(kinds[0], kinds[1]);
}

#[test]
fn anything_else_is_what_it_was_before() {
    // What the code did before the two plain texts.
    let before = |stderr: &[u8], status: ExitStatus| {
        let text = String::from_utf8_lossy(stderr).trim().to_string();
        if text.is_empty() {
            format!("gh pr list exited with {status}")
        } else {
            text
        }
    };
    let others = [
        "",
        " ",
        "\t",
        "not a git",
        "a git repository",
        "not a git\nrepository",
        "not a git  repository",
        "not a git repo",
        "no git remote found",
        "no git\r\nremotes found",
        "git remotes found",
        "no remotes",
        "Could not resolve to a Repository with the name 'a/b'.",
        "none of the git remotes configured for this repository point to a known GitHub host",
        "failed to run git: fatal: this operation must be run in a work tree",
        "HTTP 502: Bad Gateway (https://api.github.com/graphql)",
    ];
    let statuses = statuses();
    let mut ran = 0;
    for line in others {
        for (i, stderr) in around(line).iter().enumerate() {
            for status in statuses {
                let said = pr_list_error(stderr, status);
                assert_eq!(said, before(stderr, status), "{line:?}, case {i}");
                ran += 1;
            }
        }
    }
    assert_eq!(ran, others.len() * 30 * 2);
}
