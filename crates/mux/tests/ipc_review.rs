use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use arvine_mux::git::WorktreeInfo;
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::review::{FileVerdict, ReviewKind, ReviewMode};
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId, WorkspaceManager};
use tempfile::{tempdir, TempDir};

struct Rig {
    dir: TempDir,
    mgr: Arc<Mutex<WorkspaceManager>>,
    _server: IpcServer,
    client: IpcClient,
    ws: WorkspaceId,
    pane: PaneId,
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(ok.status.success(), "git {args:?}: {ok:?}");
}

/// A repo on `main` with two committed files, served in Heavy mode.
async fn rig() -> Rig {
    let dir = tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    git(dir.path(), &["config", "user.name", "t"]);
    git(dir.path(), &["config", "user.email", "t@t"]);
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.path().join(name), "one").unwrap();
    }
    git(dir.path(), &["add", "a.txt", "b.txt"]);
    git(dir.path(), &["commit", "-qm", "init"]);
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws, pane) = mgr
        .lock()
        .unwrap()
        .create_workspace("w", dir.path().to_path_buf());
    mgr.lock().unwrap().set_review_mode(ReviewMode::Heavy);
    let home = dir.path().join(".git");
    let server = IpcServer::start(&home, mgr.clone()).await.unwrap();
    let client = IpcClient::from_home(&home).unwrap();
    Rig {
        dir,
        mgr,
        _server: server,
        client,
        ws,
        pane,
    }
}

impl Rig {
    fn change(&self, name: &str) {
        std::fs::write(self.dir.path().join(name), "two").unwrap();
    }

    async fn shim(&self, line: &str) -> Result<IpcResponse, String> {
        let mut words = line.split(' ').map(String::from);
        let program = words.next().unwrap();
        let cmd = IpcCommand::Shim {
            workspace_id: self.ws,
            pane_id: self.pane,
            cwd: self.dir.path().to_path_buf(),
            program,
            args: words.collect(),
        };
        self.client.send(&cmd).await
    }

    async fn queued(&self, line: &str) -> u64 {
        match self.shim(line).await {
            Ok(IpcResponse::ReviewQueued { id }) => id,
            other => panic!("{line}: {other:?}"),
        }
    }

    async fn passes(&self, line: &str) {
        let got = self.shim(line).await;
        assert!(
            matches!(got, Ok(IpcResponse::PassThrough)),
            "{line}: {got:?}"
        );
    }

    fn files(&self, id: u64) -> Vec<String> {
        let mgr = self.mgr.lock().unwrap();
        let review = mgr.review(id).unwrap();
        review.files.iter().map(|f| f.path.clone()).collect()
    }
}

#[tokio::test]
async fn commit_lists_exactly_what_would_be_committed() {
    let rig = rig().await;
    rig.passes("git commit -m x").await; // clean tree
    rig.change("a.txt");
    rig.change("new.txt");
    rig.passes("git commit -m x").await; // nothing staged
    let all = rig.queued("git commit -am x").await;
    assert_eq!(rig.files(all), ["a.txt"]);
    let path = rig.queued("git commit -m x a.txt").await;
    assert_eq!(rig.files(path), ["a.txt"]);
    git(rig.dir.path(), &["add", "new.txt"]);
    git(rig.dir.path(), &["mv", "b.txt", "c.txt"]);
    let staged = rig.queued("git commit -m x").await;
    assert_eq!(rig.files(staged), ["c.txt", "new.txt"]);
}

#[tokio::test]
async fn same_command_from_a_pane_keeps_one_review_until_removed() {
    let rig = rig().await;
    rig.change("a.txt");
    let first = rig.queued("git commit -am x").await;
    assert_eq!(rig.queued("git commit -am x").await, first);
    assert_ne!(rig.queued("git commit -am y").await, first);
    {
        let mut mgr = rig.mgr.lock().unwrap();
        assert_eq!(mgr.reviews().count(), 2);
        let before = mgr.revision();
        mgr.set_review_verdict(first, "a.txt", FileVerdict::Approved, true)
            .unwrap();
        assert!(mgr.revision() > before);
        assert_eq!(mgr.remove_review(first).map(|r| r.id), Some(first));
        assert!(mgr.remove_review(first).is_none());
    }
    assert_ne!(rig.queued("git commit -am x").await, first);
}

#[tokio::test]
async fn snapshot_moves_only_with_what_the_command_would_land() {
    let rig = rig().await;
    let snap = |line: &str| {
        let argv: Vec<String> = line.split(' ').map(String::from).collect();
        WorkspaceManager::review_snapshot(ReviewKind::GitCommit, rig.dir.path(), &argv).unwrap()
    };
    let write = |name: &str, text: &str| std::fs::write(rig.dir.path().join(name), text).unwrap();
    let lines = [
        "git commit -m x",
        "git commit -am x",
        "git commit -m x a.txt",
        "git commit --amend",
    ];
    write("a.txt", "staged");
    git(rig.dir.path(), &["add", "a.txt"]);
    let before = lines.map(snap);
    assert_eq!(lines.map(snap), before);

    // Unstaged edits of another file only reach `-a`.
    write("b.txt", "unstaged");
    let moved = |was: &[String; 4]| lines.iter().zip(was).map(|(l, w)| snap(l) != *w).collect();
    let got: Vec<bool> = moved(&before);
    assert_eq!(got, [false, true, false, false]);

    // Editing a committed file reaches the worktree forms; staging it reaches all.
    let before = lines.map(snap);
    write("a.txt", "again");
    let got: Vec<bool> = moved(&before);
    assert_eq!(got, [false, true, true, false]);
    let before = lines.map(snap);
    git(rig.dir.path(), &["add", "a.txt"]);
    assert!(snap(lines[0]) != before[0] && snap(lines[3]) != before[3]);

    // Same content on another branch or HEAD is a different commit.
    let before = lines.map(snap);
    git(rig.dir.path(), &["switch", "-qc", "other"]);
    let got: Vec<bool> = moved(&before);
    assert_eq!(got, [true; 4]);
}

#[tokio::test]
async fn rerun_after_the_content_moved_replaces_the_review() {
    let rig = rig().await;
    rig.change("a.txt");
    let first = rig.queued("git commit -am x").await;
    std::fs::write(rig.dir.path().join("a.txt"), "three").unwrap();
    let second = rig.queued("git commit -am x").await;
    assert_ne!(second, first);
    let mgr = rig.mgr.lock().unwrap();
    assert_eq!(mgr.reviews().map(|r| r.id).collect::<Vec<_>>(), [second]);
}

#[tokio::test]
async fn interactive_commit_is_queued_without_a_file_list() {
    let rig = rig().await;
    for line in ["git commit -p", "git commit --interactive"] {
        let id = rig.queued(line).await;
        assert_eq!(rig.files(id), ["(interactive)"]);
    }
}

#[tokio::test]
async fn same_command_from_another_directory_is_its_own_review() {
    let rig = rig().await;
    rig.change("a.txt");
    let first = rig.queued("git commit -am x").await;
    let sub = rig.dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let cmd = IpcCommand::Shim {
        workspace_id: rig.ws,
        pane_id: rig.pane,
        cwd: sub,
        program: "git".into(),
        args: ["commit", "-am", "x"].map(String::from).to_vec(),
    };
    let got = rig.client.send(&cmd).await;
    assert!(
        matches!(got, Ok(IpcResponse::ReviewQueued { id }) if id != first),
        "{got:?}"
    );
}

#[tokio::test]
async fn merge_lists_the_branch_files_or_says_there_are_none() {
    let rig = rig().await;
    // The repo has no remote, so `gh` lists nothing here.
    let none = rig.queued("gh pr merge 1").await;
    assert_eq!(rig.files(none), ["(no file list)"]);
    assert!(rig.shim("gh pr merge -R -x 1").await.is_err());
    git(rig.dir.path(), &["switch", "-qc", "feat"]);
    rig.change("b.txt");
    git(rig.dir.path(), &["commit", "-qam", "b"]);
    let id = rig.queued("gh pr merge 2").await;
    assert_eq!(rig.files(id), ["b.txt"]);
}

#[tokio::test]
async fn mode_and_unrelated_commands_pass_through() {
    let rig = rig().await;
    rig.change("a.txt");
    rig.passes("git status").await;
    rig.passes("git commit --dry-run -a").await;
    rig.mgr.lock().unwrap().set_review_mode(ReviewMode::No);
    rig.passes("git commit -am x").await;
}

#[tokio::test]
async fn bad_shim_calls_are_refused_without_committing() {
    let mut rig = rig().await;
    rig.change("a.txt");
    let err = rig.shim("git commit -am x --no-dry-run").await.unwrap_err();
    assert!(err.contains("negates"), "{err}");
    rig.pane += 100;
    assert!(rig.shim("git commit -am x").await.is_err());
    assert_eq!(rig.mgr.lock().unwrap().reviews().count(), 0);
}

#[tokio::test]
async fn worktree_change_marks_stale_and_checks_the_pane() {
    let rig = rig().await;
    let cmd = |pane_id| IpcCommand::WorktreeChanged {
        workspace_id: rig.ws,
        pane_id,
        path: rig.dir.path().join("wt"),
    };
    assert!(rig.client.send(&cmd(rig.pane + 100)).await.is_err());
    assert!(!rig.mgr.lock().unwrap().take_worktrees_stale(rig.ws));
    let wake = rig.mgr.lock().unwrap().wake();
    // Drain the permit left by setup.
    wake.notified().await;
    rig.client.send(&cmd(rig.pane)).await.unwrap();
    wake.notified().await;
    let mut mgr = rig.mgr.lock().unwrap();
    assert!(mgr.take_worktrees_stale(rig.ws));
    assert!(!mgr.take_worktrees_stale(rig.ws));
}

#[test]
fn pane_is_attributed_to_the_deepest_worktree_holding_its_cwd() {
    let dir = tempdir().unwrap();
    let nested = dir.path().join("wt");
    std::fs::create_dir_all(nested.join("src")).unwrap();
    let mut mgr = WorkspaceManager::new();
    let (ws, pane) = mgr.create_workspace("w", dir.path().to_path_buf());
    let other = mgr.split_pane(ws, pane, SplitAxis::Horizontal).unwrap();
    let tree = |path: &Path| WorktreeInfo {
        path: path.to_path_buf(),
        head: None,
        branch: None,
        bare: false,
        detached: false,
        locked: false,
        prunable: false,
        is_main: false,
    };
    // A name prefix ("w") is not a path prefix.
    let trees = [dir.path(), &nested, &dir.path().join("w")].map(tree);
    mgr.set_workspace_worktrees(ws, dir.path(), trees.to_vec());
    mgr.set_pane_cwd(ws, pane, nested.join("src"));
    let of = |m: &WorkspaceManager, p| m.pane_worktree(ws, p).map(|w| w.path.clone());
    assert_eq!(of(&mgr, pane), Some(nested));
    assert_eq!(of(&mgr, other), Some(dir.path().to_path_buf()));
    assert_eq!(of(&mgr, 999), None);
}
