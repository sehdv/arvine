//! Regression, through the installed shim: with review off (the default), `git commit` must work
//! in a program that outlived the pane it was started from.

use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use arvine::shim::{install, APPROVED_ENV};
use arvine_mux::ipc::IpcServer;
use arvine_mux::workspace::WorkspaceManager;

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_outlives_its_pane_when_review_is_off() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    install(home.path(), Path::new(env!("CARGO_BIN_EXE_arvine"))).unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws, pane) = mgr
        .lock()
        .unwrap()
        .create_workspace("w", repo.path().to_path_buf());
    let _server = IpcServer::start(home.path(), mgr).await.unwrap();

    let real = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(repo.path())
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    real(&["init", "-q"]);
    real(&["config", "user.name", "t"]);
    real(&["config", "user.email", "t@example.com"]);
    real(&["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.path().join("a.txt"), "one").unwrap();
    real(&["add", "a.txt"]);

    let shim = format!("git{}", std::env::consts::EXE_SUFFIX);
    let out = Command::new(home.path().join("shims").join(shim))
        .current_dir(repo.path())
        .args(["commit", "-qm", "x"])
        .env("ARVINE_HOME", home.path())
        .env("ARVINE_WORKSPACE", ws.to_string())
        .env("ARVINE_PANE", (pane + 100).to_string())
        .env_remove(APPROVED_ENV)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    real(&["rev-parse", "--verify", "-q", "HEAD"]);
}
