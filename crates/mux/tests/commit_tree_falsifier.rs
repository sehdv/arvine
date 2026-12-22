//! Regressions: the throwaway git directory must stand in for the real one completely. Whatever
//! the repository's layout, config or history, the previewed base and tree are what lands.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use arvine_mux::commit_tree::CommitTree;
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::review::ReviewMode;
use arvine_mux::workspace::WorkspaceManager;

fn run(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env("GIT_EDITOR", "true")
        .output()
        .expect("run git");
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn git(cwd: &Path, line: &str) -> String {
    let args: Vec<&str> = line.split_whitespace().collect();
    run(cwd, &args).unwrap_or_else(|e| panic!("git {line}: {e}"))
}

fn write(dir: &Path, file: &str, text: &str) {
    std::fs::write(dir.join(file), text).expect("write");
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn identify(repo: &Path) {
    for config in [
        "user.name t",
        "user.email t@example.com",
        "commit.gpgsign false",
        "core.autocrlf false",
        "core.safecrlf false",
    ] {
        git(repo, &format!("config {config}"));
    }
}

/// Two commits touching `a`, on `main`.
fn init(repo: &Path, options: &str) {
    std::fs::create_dir_all(repo).unwrap();
    git(repo, &format!("init -q -b main {options}"));
    identify(repo);
    for text in ["one\n", "two\n"] {
        write(repo, "a", text);
        git(repo, "add a");
        git(repo, &format!("commit -q -m {}", text.trim()));
    }
}

/// How the preview of `git <line>` differs from what running it for real records, if it does.
fn wrong(cwd: &Path, line: &str) -> Option<String> {
    let args: Vec<String> = line.split_whitespace().map(String::from).collect();
    let shown = CommitTree::new(cwd, &args).map(|t| t.expect("not interactive"));
    git(cwd, line);
    let tree = git(cwd, "rev-parse HEAD^{tree}");
    let base = run(cwd, &["rev-parse", "-q", "--verify", "HEAD^1^{tree}"]).ok();
    match shown {
        Err(e) => Some(format!("{line}: lands, but the review is refused: {e}")),
        Ok(t) if t.tree != tree => Some(format!("{line}: another tree lands than shown")),
        Ok(t) if base.as_ref().is_some_and(|b| *b != t.base) => {
            Some(format!("{line}: shown against another base"))
        }
        Ok(_) => None,
    }
}

/// Every form of commit that reads `a` from the worktree.
const FROM_WORKTREE: [&str; 4] = [
    "commit -q -am x",
    "commit -q -m x -- a",
    "commit -q -m x -i a",
    "commit -q --amend -am x",
];

/// A checkout whose `includeIf` on its own git directory sets `config`, with CRLF text in `a`.
fn conditional(dir: &Path, config: &str, linked: bool) -> PathBuf {
    let repo = dir.join("repo");
    init(&repo, "");
    let extra = dir.join("extra");
    std::fs::write(&extra, config).unwrap();
    let root = git(&repo, "rev-parse --show-toplevel");
    let key = format!("includeIf.gitdir:{root}/.path");
    run(&repo, &["config", &key, &slashed(&extra)]).unwrap();
    write(&repo, ".git/info/attributes", "a filter=own\n");
    let cwd = if linked {
        git(&repo, "worktree add -q ../linked");
        dir.join("linked")
    } else {
        repo
    };
    write(&cwd, "a", "new\r\n");
    cwd
}

#[test]
fn config_included_for_this_repository_shapes_the_preview() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = conditional(dir.path(), "[core]\n\tautocrlf = true\n", false);
    assert_eq!(wrong(&cwd, "commit -q -am x"), None);
}

#[test]
fn no_conditional_config_is_lost_in_any_checkout_or_commit_form() {
    let mut bad = Vec::new();
    for config in [
        "[core]\n\tautocrlf = true\n",
        "[core]\n\tautocrlf = input\n",
        "[filter \"own\"]\n\tclean = tr n N\n",
    ] {
        for linked in [false, true] {
            for line in FROM_WORKTREE {
                let dir = tempfile::tempdir().unwrap();
                let cwd = conditional(dir.path(), config, linked);
                let found = wrong(&cwd, line);
                bad.extend(found.map(|e| format!("{config:?} linked={linked} {e}")));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A required clean filter that reads a key from the git directory, as encryption filters do.
fn keyed(dir: &Path, linked: bool) -> PathBuf {
    let repo = dir.join("repo");
    init(&repo, "");
    let clean = "cat \"$(git rev-parse --git-common-dir)/own/key\" -";
    run(&repo, &["config", "filter.own.clean", clean]).unwrap();
    git(&repo, "config filter.own.smudge cat");
    git(&repo, "config filter.own.required true");
    std::fs::create_dir(repo.join(".git/own")).unwrap();
    write(&repo, ".git/own/key", "key\n");
    write(&repo, ".git/info/attributes", "a filter=own\n");
    let cwd = if linked {
        git(&repo, "worktree add -q ../linked");
        dir.join("linked")
    } else {
        repo
    };
    write(&cwd, "a", "a secret\n");
    cwd
}

#[test]
fn a_filter_that_keeps_its_key_in_the_git_directory_can_be_reviewed() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = keyed(dir.path(), false);
    assert_eq!(wrong(&cwd, "commit -q -am x"), None);
}

#[test]
fn no_commit_form_breaks_a_filter_that_reads_the_git_directory() {
    let mut bad = Vec::new();
    for linked in [false, true] {
        for line in FROM_WORKTREE {
            let dir = tempfile::tempdir().unwrap();
            let cwd = keyed(dir.path(), linked);
            bad.extend(wrong(&cwd, line).map(|e| format!("linked={linked} {e}")));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The last commit undone with a new text staged, and every kind of name for a commit in use.
fn undone(dir: &Path) {
    init(dir, "");
    git(dir, "checkout -q -b other");
    git(dir, "checkout -q main");
    git(dir, "fetch -q . other");
    for text in ["stash 1\n", "stash 2\n"] {
        write(dir, "a", text);
        git(dir, "stash -q");
    }
    git(dir, "reset -q --soft HEAD~1");
    write(dir, "a", "three\n");
    git(dir, "add a");
}

#[test]
fn an_undone_commit_can_be_redone_with_its_message() {
    let dir = tempfile::tempdir().unwrap();
    undone(dir.path());
    assert_eq!(wrong(dir.path(), "commit -q -C ORIG_HEAD"), None);
}

#[test]
fn every_name_git_knows_a_commit_by_can_be_used() {
    let mut bad = Vec::new();
    for name in [
        "ORIG_HEAD",
        "FETCH_HEAD",
        "HEAD@{1}",
        "main@{1}",
        "@{-1}",
        "stash@{1}",
        "other",
    ] {
        for how in ["-C", "--amend -C", "-m x --squash"] {
            let dir = tempfile::tempdir().unwrap();
            undone(dir.path());
            bad.extend(wrong(dir.path(), &format!("commit -q {how} {name}")));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A linked worktree on its own branch, one commit ahead of the main one, with `a` staged.
fn linked(dir: &Path, options: &str) -> PathBuf {
    let repo = dir.join("repo");
    init(&repo, options);
    git(&repo, "worktree add -q -b topic ../linked");
    let cwd = dir.join("linked");
    write(&cwd, "b", "only on topic\n");
    git(&cwd, "add b");
    git(&cwd, "commit -q -m topic");
    write(&cwd, "a", "three\n");
    git(&cwd, "add a");
    cwd
}

#[test]
fn a_linked_worktree_with_reftable_refs_is_shown_against_its_own_head() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = linked(dir.path(), "--ref-format=reftable");
    assert_eq!(wrong(&cwd, "commit -q -m x"), None);
}

/// The gate lets a commit without changes through, so a wrong base must not hide the changes.
#[tokio::test]
async fn a_commit_in_a_linked_worktree_never_slips_past_the_gate() {
    let mut bad = Vec::new();
    for format in ["files", "reftable"] {
        let dir = tempfile::tempdir().unwrap();
        let cwd = linked(dir.path(), &format!("--ref-format={format}"));
        // Undoes what the branch added: a deletion of `b`.
        git(&cwd, "reset -q --hard");
        git(&cwd, "rm -q b");
        let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
        let (workspace_id, pane_id) = mgr
            .lock()
            .unwrap()
            .create_workspace("w".to_string(), cwd.clone());
        mgr.lock().unwrap().set_review_mode(ReviewMode::Heavy);
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _server = IpcServer::start(&home, mgr.clone()).await.unwrap();
        let client = IpcClient::from_home(&home).unwrap();
        let shim = IpcCommand::Shim {
            workspace_id,
            pane_id,
            cwd,
            program: "git".into(),
            args: ["commit", "-m", "x"].map(String::from).to_vec(),
        };
        let got = client.send(&shim).await;
        if !matches!(got, Ok(IpcResponse::ReviewQueued { .. })) {
            bad.push(format!("{format}: {got:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A merge stopped before its commit in a clone cut off at `depth`.
fn shallow_merge(dir: &Path, depth: usize) -> PathBuf {
    let origin = dir.join("origin");
    init(&origin, "");
    git(&origin, "checkout -q -b topic");
    write(&origin, "b", "b\n");
    git(&origin, "add b");
    git(&origin, "commit -q -m b");
    git(&origin, "checkout -q main");
    write(&origin, "c", "c\n");
    git(&origin, "add c");
    git(&origin, "commit -q -m c");
    let url = format!("file:///{}", slashed(&origin).trim_start_matches('/'));
    let args = format!("clone -q --no-single-branch --depth {depth} {url} clone");
    git(dir, &args);
    let clone = dir.join("clone");
    identify(&clone);
    let merge = "merge -q --no-commit --no-ff --allow-unrelated-histories origin/topic";
    // Without a common commit it stops on a conflict, which the next lines settle.
    let _ = run(&clone, &merge.split(' ').collect::<Vec<_>>());
    write(&clone, "a", "merged\n");
    git(&clone, "add a");
    clone
}

/// Separates paths in a list on this system, yet is legal in a directory name.
const SEPARATOR: char = if cfg!(windows) { ';' } else { ':' };

#[test]
fn a_repository_under_a_path_with_a_list_separator_can_be_reviewed() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join(format!("a{SEPARATOR}b"));
    init(&repo, "");
    write(&repo, "a", "three\n");
    assert_eq!(wrong(&repo, "commit -q -am x"), None);
}

#[test]
fn every_repository_layout_is_shown_as_it_lands() {
    let mut bad = Vec::new();
    for line in [
        "commit -q -m x",
        "commit -q -am x",
        "commit -q --amend -m x",
    ] {
        for format in ["files", "reftable"] {
            let options = format!("--ref-format={format}");
            let dir = tempfile::tempdir().unwrap();
            let repo = dir.path().join(format!("a{SEPARATOR}b"));
            init(&repo, &options);
            write(&repo, "a", "three\n");
            git(&repo, "add a");
            bad.extend(wrong(&repo, line).map(|e| format!("{format} separator {e}")));
            let repo = dir.path().join("plain");
            init(&repo, &options);
            write(&repo, "a", "three\n");
            git(&repo, "add a");
            bad.extend(wrong(&repo, line).map(|e| format!("{format} plain {e}")));
            let cwd = linked(dir.path(), &options);
            bad.extend(wrong(&cwd, line).map(|e| format!("{format} linked {e}")));

            // A worktree of a bare repository.
            let dir = tempfile::tempdir().unwrap();
            let seed = dir.path().join("seed");
            init(&seed, "");
            git(dir.path(), &format!("clone -q --bare {options} seed bare"));
            let bare = dir.path().join("bare");
            identify(&bare);
            git(&bare, "worktree add -q -b topic ../work");
            let work = dir.path().join("work");
            write(&work, "a", "three\n");
            git(&work, "add a");
            bad.extend(wrong(&work, line).map(|e| format!("{format} bare {e}")));

            // Inside a submodule, whose git directory names its worktree.
            let add = "-c protocol.file.allow=always submodule --quiet add";
            git(&seed, &format!("{add} {} sub", slashed(&bare)));
            let sub = seed.join("sub");
            identify(&sub);
            write(&sub, "a", "three\n");
            git(&sub, "add a");
            bad.extend(wrong(&sub, line).map(|e| format!("{format} submodule {e}")));
        }
        // Borrowed objects and a sparse checkout.
        let dir = tempfile::tempdir().unwrap();
        init(&dir.path().join("seed"), "");
        git(dir.path(), "clone -q --shared seed shared");
        let shared = dir.path().join("shared");
        identify(&shared);
        git(&shared, "sparse-checkout set d");
        write(&shared, "a", "three\n");
        git(&shared, "add a");
        bad.extend(wrong(&shared, line).map(|e| format!("shared {e}")));
        for depth in [1, 2] {
            // git refuses to amend in the middle of a merge.
            if !line.contains("--amend") {
                let dir = tempfile::tempdir().unwrap();
                let clone = shallow_merge(dir.path(), depth);
                bad.extend(wrong(&clone, line).map(|e| format!("shallow {depth} {e}")));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
