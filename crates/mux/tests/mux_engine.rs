use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use arvine_mux::git::{allocate_worktree, inspect_git};
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::osc::{OscEvent, OscParser};
use arvine_mux::workspace::{
    detect_agent_from_hint, pane_env, AgentKind, SplitAxis, WorkspaceManager,
};
use tempfile::tempdir;

#[test]
fn workspace_split_focus_close_and_notification_rings_maintain_invariants() {
    let mut mgr = WorkspaceManager::new();
    let (ws1, p1) = mgr.create_workspace("main", PathBuf::from("/repo"));
    assert_eq!(mgr.active_workspace_id(), Some(ws1));
    assert_eq!(mgr.workspace(ws1).unwrap().active_pane, p1);

    // Split p1 right -> p2, then split p2 down -> p3.
    let p2 = mgr.split_pane(ws1, p1, SplitAxis::Horizontal).unwrap();
    let p3 = mgr.split_pane(ws1, p2, SplitAxis::Vertical).unwrap();
    assert_eq!(mgr.workspace(ws1).unwrap().panes.len(), 3);
    assert_eq!(mgr.workspace(ws1).unwrap().active_pane, p3);

    // Resize clamps ratio safely inside [0.1, 0.9] and rejects NaN.
    mgr.resize_root(ws1, 0.01).unwrap();
    assert!((mgr.workspace(ws1).unwrap().layout.ratio().unwrap() - 0.1).abs() < 1e-5);
    mgr.resize_root(ws1, 0.99).unwrap();
    assert!((mgr.workspace(ws1).unwrap().layout.ratio().unwrap() - 0.9).abs() < 1e-5);
    assert!(mgr.resize_root(ws1, f32::NAN).is_err());

    // Background pane notification sets unread ring and next_unread_pane jumps to it.
    mgr.notify_pane(ws1, p1, Some("Claude".into()), "Needs approval".into())
        .unwrap();
    assert_eq!(mgr.next_unread_pane(), Some((ws1, p1)));
    mgr.focus_pane(ws1, p1).unwrap();
    assert_eq!(mgr.next_unread_pane(), None);

    // Closing a pane collapses its parent split and keeps active_pane valid.
    mgr.close_pane(ws1, p3).unwrap();
    assert_eq!(mgr.workspace(ws1).unwrap().panes.len(), 2);
    assert!(mgr
        .workspace(ws1)
        .unwrap()
        .panes
        .contains_key(&mgr.workspace(ws1).unwrap().active_pane));

    // Cannot close the last remaining pane of a workspace via close_pane; close_workspace removes it.
    mgr.close_pane(ws1, p2).unwrap();
    assert!(mgr.close_pane(ws1, p1).is_err());
    mgr.close_workspace(ws1).unwrap();
    assert_eq!(mgr.active_workspace_id(), None);
}

#[test]
fn pane_env_has_only_arvine_vars_and_no_agent_account_or_endpoint_vars() {
    let dir = tempdir().unwrap();
    let env = pane_env(dir.path(), Some("ws-1"), Some("pane-1"));
    assert_eq!(
        env.get("ARVINE_WORKSPACE").map(String::as_str),
        Some("ws-1")
    );
    assert_eq!(env.get("ARVINE_PANE").map(String::as_str), Some("pane-1"));
    assert!(env.contains_key("ARVINE_HOME"));
    assert_eq!(pane_env(dir.path(), None, None).len(), 2);
    let path_key = env.keys().find(|k| k.eq_ignore_ascii_case("PATH")).unwrap();
    let first = std::env::split_paths(&env[path_key]).next().unwrap();
    assert_eq!(first, dir.path().join("shims"));
    for key in env.keys().filter(|k| *k != path_key) {
        let k = key.to_ascii_uppercase();
        assert!(k.starts_with("ARVINE_"), "unexpected pane env var {key}");
        assert!(
            !k.starts_with("ANTHROPIC_")
                && !k.starts_with("OPENAI_")
                && !k.starts_with("GEMINI_")
                && !k.ends_with("_ACCOUNT")
                && k != "CODEX_HOME",
            "pane env leaks agent var {key}"
        );
    }
}

#[test]
fn detects_claude_codex_and_agy_hints_without_false_positives() {
    assert_eq!(
        detect_agent_from_hint("claude --resume"),
        Some(AgentKind::Claude)
    );
    assert_eq!(
        detect_agent_from_hint("claude-code"),
        Some(AgentKind::Claude)
    );
    assert_eq!(
        detect_agent_from_hint("codex --full-auto"),
        Some(AgentKind::Codex)
    );
    assert_eq!(
        detect_agent_from_hint("openai-codex"),
        Some(AgentKind::Codex)
    );
    assert_eq!(detect_agent_from_hint("agy chat"), Some(AgentKind::Agy));
    assert_eq!(detect_agent_from_hint("antigravity"), Some(AgentKind::Agy));
    assert_eq!(detect_agent_from_hint("pwsh"), None);
    assert_eq!(detect_agent_from_hint("bash"), None);
}

#[test]
fn osc_parser_handles_osc_9_99_777_and_titles_across_chunk_boundaries() {
    let mut parser = OscParser::new();
    let stream = concat!(
        "normal output ",
        "\x1b]9;Claude finished build\x07",
        "\x1b]777;notify;Agy;Tests passed\x1b\\",
        "\x1b]99;i=1:d=0;Needs input\x1b\\",
        "\x1b]2;claude · feat/mux\x07",
    );

    // Feed 3 bytes at a time to stress chunk boundaries.
    let mut events = Vec::new();
    for chunk in stream.as_bytes().chunks(3) {
        events.extend(parser.feed(chunk));
    }

    assert_eq!(
        events,
        vec![
            OscEvent::Notification {
                title: None,
                body: "Claude finished build".into(),
            },
            OscEvent::Notification {
                title: Some("Agy".into()),
                body: "Tests passed".into(),
            },
            OscEvent::Notification {
                title: None,
                body: "Needs input".into(),
            },
            OscEvent::Title("claude · feat/mux".into()),
        ]
    );
}

#[test]
fn git_inspector_reports_branch_diff_stats_and_allocates_isolated_worktree() {
    let dir = tempdir().unwrap();
    let repo = dir.path().join("demo");
    std::fs::create_dir_all(&repo).unwrap();

    let git = |cwd: &std::path::Path, args: &[&str]| {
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
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    git(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("hello.txt"), "line1\nline2\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "initial"]);

    // Allocate an isolated worktree and modify a file there.
    let alloc = allocate_worktree(&repo, "feat-sidebar").unwrap();
    assert!(alloc.isolated);
    assert_eq!(alloc.branch.as_deref(), Some("arvine/feat-sidebar"));
    std::fs::write(alloc.path.join("hello.txt"), "line1\nchanged\nadded\n").unwrap();

    let summary = inspect_git(&alloc.path).unwrap();
    assert_eq!(summary.branch.as_deref(), Some("arvine/feat-sidebar"));
    assert_eq!(summary.insertions, 2);
    assert_eq!(summary.deletions, 1);
    assert_eq!(summary.files.len(), 1);
    assert!(summary.unified_diff.contains("+added"));
}

#[tokio::test]
async fn ipc_server_authenticates_and_drives_workspace_commands_end_to_end() {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let server = IpcServer::start(dir.path(), mgr.clone()).await.unwrap();

    // Wrong key is rejected.
    let bad = IpcClient::new(server.addr(), "wrong-key".into());
    assert!(bad.send(&IpcCommand::ListWorkspaces).await.is_err());

    // Valid client creates a workspace, splits a pane, sends a notification, and lists state.
    let client = IpcClient::from_home(dir.path()).unwrap();
    let created = client
        .send(&IpcCommand::NewWorkspace {
            name: "work".into(),
            cwd: dir.path().to_path_buf(),
            worktree: None,
        })
        .await
        .unwrap();
    let (ws_id, pane_id) = match created {
        IpcResponse::WorkspaceCreated {
            workspace_id,
            pane_id,
        } => (workspace_id, pane_id),
        other => panic!("unexpected response: {other:?}"),
    };

    let split = client
        .send(&IpcCommand::SplitPane {
            workspace_id: Some(ws_id),
            pane_id: Some(pane_id),
            axis: SplitAxis::Horizontal,
            limits: None,
        })
        .await
        .unwrap();
    let pane2 = match split {
        IpcResponse::PaneCreated { pane_id, .. } => pane_id,
        other => panic!("unexpected split response: {other:?}"),
    };

    let _ = client
        .send(&IpcCommand::Notify {
            workspace_id: ws_id,
            pane_id,
            title: Some("Claude".into()),
            body: "Waiting for input".into(),
            kind: None,
        })
        .await
        .unwrap();

    let list = client.send(&IpcCommand::ListWorkspaces).await.unwrap();
    match list {
        IpcResponse::Workspaces { workspaces } => {
            assert_eq!(workspaces.len(), 1);
            assert_eq!(workspaces[0].panes.len(), 2);
            assert_eq!(workspaces[0].active_pane, pane2);
            assert!(workspaces[0].panes[&pane_id].notification.is_some());
        }
        other => panic!("unexpected list response: {other:?}"),
    }

    server.shutdown();
}

#[test]
fn workspace_manager_revision_tracks_mutations_and_ignores_reads() {
    let mut mgr = WorkspaceManager::new();
    let r0 = mgr.revision();
    let (ws, p1) = mgr.create_workspace("dev", PathBuf::from("."));
    let r1 = mgr.revision();
    assert!(r1 > r0);

    // Read-only calls must not bump revision.
    let _ = mgr.workspaces();
    let _ = mgr.workspace(ws);
    assert_eq!(mgr.revision(), r1);

    let p2 = mgr.split_pane(ws, p1, SplitAxis::Horizontal).unwrap();
    let r2 = mgr.revision();
    assert!(r2 > r1);

    mgr.feed_post(ws, p1, r#"{"tool":"Bash"}"#.into())
        .unwrap()
        .expect("posted");
    assert!(mgr.revision() > r2);

    let r3 = mgr.revision();
    mgr.close_pane(ws, p2).unwrap();
    assert!(mgr.revision() > r3);
}
