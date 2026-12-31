#![allow(warnings, clippy::all)]
//! What a workspace says after a failed `gh pr list`, with a stand-in `gh` that prints and exits
//! as the folder it runs in tells it to.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use arvine_mux::git::list_pull_requests;
use arvine_mux::workspace::WorkspaceManager;

const GH: &str = r#"
use std::io::Write;
fn main() {
    let read = |name: &str| std::fs::read(name).expect(name);
    std::io::stdout().write_all(&read("out")).expect("out");
    std::io::stderr().write_all(&read("err")).expect("err");
    let code = String::from_utf8(read("code")).expect("text");
    std::process::exit(code.parse().expect("number"));
}
"#;

/// The stand-in; from the first call on it is the only `gh` on the path.
fn gh() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fake-gh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let source = dir.join("fake.rs");
        std::fs::write(&source, GH).expect("source");
        let exe = dir.join(format!("gh{}", std::env::consts::EXE_SUFFIX));
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let built = Command::new(rustc)
            .args(["--edition", "2021", "--crate-name", "gh", "-o"])
            .arg(&exe)
            .arg(&source)
            .status()
            .expect("run rustc");
        assert!(built.success(), "the stand-in gh did not build");
        let old = std::env::var_os("PATH").unwrap_or_default();
        let all = std::iter::once(dir).chain(std::env::split_paths(&old));
        std::env::set_var("PATH", std::env::join_paths(all).expect("path"));
        exe
    })
}

fn told(out: &str, err: &[u8], code: i32) -> tempfile::TempDir {
    gh();
    let dir = tempfile::tempdir().expect("tmp");
    std::fs::write(dir.path().join("out"), out).expect("out");
    std::fs::write(dir.path().join("err"), err).expect("err");
    std::fs::write(dir.path().join("code"), code.to_string()).expect("code");
    dir
}

/// The error the workspace keeps after a listing that ended so.
fn said(err: &[u8], code: i32) -> String {
    let dir = told("", err, code);
    let mut manager = WorkspaceManager::new();
    let (id, _) = manager.create_workspace("w", dir.path().into());
    manager.set_workspace_prs(id, dir.path(), list_pull_requests(dir.path()));
    let error = manager.workspace(id).expect("workspace").prs_error.clone();
    error.expect("a failed listing leaves an error")
}

/// `line` with what git and gh can print around it.
fn around(line: &str) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    for before in ["", "warning: \u{e9}\u{65e5} first\r\n", "\n  "] {
        for after in [&b""[..], b"\r\n\r\n", b"\nsecond line\n", b"\n\xff"] {
            all.push([before.as_bytes(), line.as_bytes(), after].concat());
        }
    }
    all
}

const NO_REPO: &str = "Not a git repository";
const NO_REMOTE: &str = "This repository has no remote";

#[test]
fn a_folder_without_repository_or_remote_is_named_plainly() {
    // The first text is what gh prints in such a folder.
    let git = "failed to run git: fatal: not a git repository (or any of the parent directories): .git\n\n";
    assert_eq!(said(git.as_bytes(), 1), NO_REPO);
    assert_eq!(said(b"no git remotes found\n", 1), NO_REMOTE);
}

#[test]
fn only_the_two_known_faults_get_their_own_text() {
    let known = [
        ("failed to run git: fatal: not a git repository (or any of the parent directories): .git", NO_REPO),
        ("fatal: not a git repository (or any parent up to mount point /)", NO_REPO),
        ("no git remotes found", NO_REMOTE),
    ];
    let others = [
        "none of the git remotes configured for this repository point to a known GitHub host. To tell gh about a new GitHub host, please use `gh auth login`",
        "failed to run git: fatal: detected dubious ownership in repository at '/srv/a'",
        "To get started with GitHub CLI, please run:  gh auth login",
        "HTTP 401: Bad credentials (https://api.github.com/graphql)",
        "error connecting to api.github.com",
        "GraphQL: Could not resolve to a Repository with the name 'a/b'. (repository)",
        "fatal: this operation must be run in a work tree",
        "no git remote",
        "not a git\nrepository",
        "x",
    ];
    let mut ran = 0;
    for (line, plain) in known {
        for err in around(line) {
            for code in [1, 4] {
                let shown = String::from_utf8_lossy(&err).into_owned();
                assert_eq!(said(&err, code), plain, "{shown:?}, exit {code}");
                ran += 1;
            }
        }
    }
    for line in others {
        for err in around(line) {
            let whole = String::from_utf8_lossy(&err).trim().to_string();
            assert_eq!(said(&err, 1), whole);
            ran += 1;
        }
    }
    assert_eq!(ran, 3 * 12 * 2 + 10 * 12);
}

#[test]
fn keeps_the_exit_status_when_gh_said_nothing() {
    for err in ["", "\n", " \r\n\t"] {
        for code in [1, 2, 4] {
            let dir = told("", b"", code);
            let status = Command::new(gh())
                .current_dir(dir.path())
                .status()
                .expect("gh");
            assert_eq!(status.code(), Some(code));
            let want = format!("gh pr list exited with {status}");
            assert_eq!(said(err.as_bytes(), code), want, "{err:?}");
        }
    }
}

#[test]
fn keeps_a_listing_that_succeeds_whatever_gh_warns_about() {
    let row = r#"[{"number":7,"title":"no git remotes found","state":"OPEN","url":"u","headRefName":"b"}]"#;
    for err in ["", "not a git repository\n", "no git remotes found\n"] {
        let dir = told(row, err.as_bytes(), 0);
        let prs = list_pull_requests(dir.path()).expect(err);
        assert_eq!(prs.len(), 1, "{err:?}");
        assert_eq!(
            (prs[0].number, prs[0].title.as_str()),
            (7, "no git remotes found")
        );
        let none = told("[]", err.as_bytes(), 0);
        assert_eq!(list_pull_requests(none.path()), Ok(Vec::new()), "{err:?}");
    }
}
