use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use arvine_mux::git::{allocate_worktree, inspect_git};
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::osc::{OscEvent, OscParser};
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};
use tempfile::tempdir;

fn run_git(cwd: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args([
            "-c",
            "user.name=arvine",
            "-c",
            "user.email=arvine@example.com",
        ])
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn workspace_ratio_clamping_rejects_or_sanitizes_nan_and_preserves_ipc_roundtrip() {
    let mut mgr = WorkspaceManager::new();
    let (ws, p1) = mgr.create_workspace("main", tempdir().unwrap().path().to_path_buf());
    let _p2 = mgr.split_pane(ws, p1, SplitAxis::Horizontal).unwrap();

    // Extreme finite and infinite values must stay within [0.1, 0.9].
    for (input, expected) in [
        (-10.0_f32, 0.1_f32),
        (0.0, 0.1),
        (0.05, 0.1),
        (0.5, 0.5),
        (0.95, 0.9),
        (10.0, 0.9),
        (f32::NEG_INFINITY, 0.1),
        (f32::INFINITY, 0.9),
    ] {
        mgr.resize_root(ws, input).unwrap();
        let actual = mgr.workspace(ws).unwrap().layout.ratio().unwrap();
        assert!(
            actual.is_finite() && (actual - expected).abs() < 1e-5,
            "input {input} produced unexpected ratio {actual}"
        );
    }

    // NaN must never poison the split ratio (either return Err or keep a finite ratio in [0.1, 0.9]).
    let _ = mgr.resize_root(ws, f32::NAN);
    let ratio_after_nan = mgr.workspace(ws).unwrap().layout.ratio().unwrap();
    assert!(
        ratio_after_nan.is_finite() && (0.1..=0.9).contains(&ratio_after_nan),
        "NaN poisoned layout ratio: {ratio_after_nan}"
    );

    // Direct SplitNode::set_ratio must uphold the exact same invariant.
    let node = &mut mgr.workspace_mut(ws).unwrap().layout;
    let _ = node.set_ratio(f32::NAN);
    let direct_ratio = node.ratio().unwrap();
    assert!(
        direct_ratio.is_finite() && (0.1..=0.9).contains(&direct_ratio),
        "SplitNode::set_ratio(NaN) poisoned ratio: {direct_ratio}"
    );

    // End-to-end: ListWorkspaces over IPC must still serialize and deserialize cleanly.
    let dir = tempdir().unwrap();
    let shared = Arc::new(Mutex::new(mgr));
    let server = IpcServer::start(dir.path(), shared).await.unwrap();
    let client = IpcClient::from_home(dir.path()).unwrap();
    let resp = client
        .send(&IpcCommand::ListWorkspaces)
        .await
        .expect("ListWorkspaces must succeed after NaN resize attempt");
    match resp {
        IpcResponse::Workspaces { workspaces } => {
            assert_eq!(workspaces.len(), 1);
            let r = workspaces[0].layout.ratio().unwrap();
            assert!(r.is_finite() && (0.1..=0.9).contains(&r));
        }
        other => panic!("unexpected response: {other:?}"),
    }
    server.shutdown();
}

#[test]
fn osc_parser_recovers_after_aborted_escape_before_new_osc_across_chunk_sizes() {
    let stream = concat!(
        "\x1b]2;aborted-title\x1b\x1b]9;Recovered OSC 9\x07",
        "\x1b]9;aborted-body\x1b\x1b]777;notify;Agy;Recovered OSC 777\x1b\\",
        "\x1b]777;notify;x;y\x1b\x1b\x1b]99;i=2:d=0;Recovered OSC 99\x1b\\",
        "\x1b]99;i=3;cut\x1b\x1b]2;Recovered Title\x07",
    );

    let expected = vec![
        OscEvent::Notification {
            title: None,
            body: "Recovered OSC 9".into(),
        },
        OscEvent::Notification {
            title: Some("Agy".into()),
            body: "Recovered OSC 777".into(),
        },
        OscEvent::Notification {
            title: None,
            body: "Recovered OSC 99".into(),
        },
        OscEvent::Title("Recovered Title".into()),
    ];

    for chunk_size in [1usize, 2, 3, 7, stream.len()] {
        let mut parser = OscParser::new();
        let mut events = Vec::new();
        for chunk in stream.as_bytes().chunks(chunk_size) {
            events.extend(parser.feed(chunk));
        }
        assert_eq!(
            events, expected,
            "failed to recover OSC events at chunk_size={chunk_size}"
        );
    }
}

#[test]
fn git_inspector_includes_staged_and_mixed_changes_against_head() {
    let dir = tempdir().unwrap();
    let repo = dir.path().join("demo");
    std::fs::create_dir_all(&repo).unwrap();

    run_git(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("hello.txt"), "line1\nline2\n").unwrap();
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-m", "initial"]);

    let alloc = allocate_worktree(&repo, "staged-diff").unwrap();
    assert!(alloc.isolated);

    // 1. Staged modification to an existing tracked file.
    std::fs::write(alloc.path.join("hello.txt"), "line1\nstaged_change\n").unwrap();
    run_git(&alloc.path, &["add", "hello.txt"]);

    let staged_only = inspect_git(&alloc.path).unwrap();
    assert_eq!(staged_only.branch.as_deref(), Some("arvine/staged-diff"));
    assert_eq!(
        staged_only.insertions, 1,
        "staged modification insertions missed"
    );
    assert_eq!(
        staged_only.deletions, 1,
        "staged modification deletions missed"
    );
    assert_eq!(staged_only.files.len(), 1);
    assert!(
        staged_only.unified_diff.contains("+staged_change"),
        "staged modification missing from unified_diff: {:?}",
        staged_only.unified_diff
    );

    // 2. Staged new file + unstaged further edit on hello.txt.
    std::fs::write(alloc.path.join("new_file.txt"), "alpha\nbeta\n").unwrap();
    run_git(&alloc.path, &["add", "new_file.txt"]);
    std::fs::write(
        alloc.path.join("hello.txt"),
        "line1\nstaged_change\nunstaged_extra\n",
    )
    .unwrap();

    let mixed = inspect_git(&alloc.path).unwrap();
    assert_eq!(mixed.insertions, 4, "combined staged+unstaged insertions");
    assert_eq!(mixed.deletions, 1, "combined staged+unstaged deletions");
    assert_eq!(mixed.files.len(), 2, "expected both modified and new file");
    assert!(mixed.unified_diff.contains("+staged_change"));
    assert!(mixed.unified_diff.contains("+unstaged_extra"));
    assert!(mixed.unified_diff.contains("+alpha"));
}

#[tokio::test]
async fn ipc_server_stops_serving_when_dropped_without_explicit_shutdown() {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let server = IpcServer::start(dir.path(), mgr).await.unwrap();
    let client = IpcClient::from_home(dir.path()).unwrap();

    // Sanity check: server responds while alive.
    let list = client.send(&IpcCommand::ListWorkspaces).await.unwrap();
    assert!(matches!(list, IpcResponse::Workspaces { workspaces } if workspaces.is_empty()));

    // Drop without calling shutdown(); background listener must be aborted.
    drop(server);
    for _ in 0..5 {
        tokio::task::yield_now().await;
    }

    assert!(
        client.send(&IpcCommand::ListWorkspaces).await.is_err(),
        "dropped IpcServer leaked its background listener and is still serving requests"
    );
}
