use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arvine::cli::{parse_args, run_ipc_command, Command};
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcServer};
use arvine_mux::workspace::{NoticeKind, SplitAxis, WorkspaceManager};
use tempfile::tempdir;

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn cli_parses_gui_and_mux_commands() {
    assert_eq!(parse_args(&args(&[])), Ok(Command::Gui));
    assert_eq!(
        parse_args(&args(&["new", "feat", "--worktree", "sidebar"])),
        Ok(Command::New {
            name: "feat".into(),
            worktree: Some("sidebar".into()),
            cwd: None,
        })
    );
    assert_eq!(
        parse_args(&args(&["split", "--right"])),
        Ok(Command::Split {
            axis: SplitAxis::Horizontal
        })
    );
    assert_eq!(
        parse_args(&args(&["split", "--down"])),
        Ok(Command::Split {
            axis: SplitAxis::Vertical
        })
    );
    assert_eq!(
        parse_args(&args(&["ls", "--json"])),
        Ok(Command::Ls { json: true })
    );
    assert_eq!(
        parse_args(&args(&["focus", "1", "2"])),
        Ok(Command::Focus {
            workspace_id: 1,
            pane_id: 2
        })
    );
    assert_eq!(
        parse_args(&args(&["close", "1", "2"])),
        Ok(Command::Close {
            workspace_id: 1,
            pane_id: 2
        })
    );
    assert_eq!(
        parse_args(&args(&[
            "notify",
            "--workspace",
            "1",
            "--pane",
            "2",
            "--title",
            "Claude",
            "Build finished"
        ])),
        Ok(Command::Notify {
            workspace_id: Some(1),
            pane_id: Some(2),
            title: Some("Claude".into()),
            body: "Build finished".into(),
            kind: None,
        })
    );
    for (word, kind) in [
        ("needs-input", NoticeKind::NeedsInput),
        ("finished", NoticeKind::Finished),
    ] {
        assert_eq!(
            parse_args(&args(&["notify", "--kind", word, "hi"])),
            Ok(Command::Notify {
                workspace_id: None,
                pane_id: None,
                title: None,
                body: "hi".into(),
                kind: Some(kind),
            })
        );
    }
    for bad in [
        &["notify", "--kind", "loud", "hi"][..],
        &["notify", "hi", "--kind"],
    ] {
        assert!(parse_args(&args(bad)).is_err(), "{bad:?}");
    }
    assert_eq!(
        parse_args(&args(&["diff", "/repo"])),
        Ok(Command::Diff {
            path: Some(PathBuf::from("/repo"))
        })
    );
    assert_eq!(parse_args(&args(&["skill"])), Ok(Command::Skill));
    // Proxy commands are gone: they are ordinary unknown commands now.
    assert!(parse_args(&args(&["serve"])).is_err());
    assert!(parse_args(&args(&["status", "--json"])).is_err());
    assert!(parse_args(&args(&["bogus"])).is_err());
    assert!(parse_args(&args(&["focus", "not-a-num", "2"])).is_err());
}

#[tokio::test]
async fn cli_commands_drive_live_ipc_server_end_to_end() {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let server = IpcServer::start(dir.path(), mgr.clone()).await.unwrap();

    let created = run_ipc_command(
        dir.path(),
        &Command::New {
            name: "main".into(),
            worktree: None,
            cwd: Some(dir.path().to_path_buf()),
        },
    )
    .await
    .unwrap();
    assert!(created.contains("workspace 1"));

    let split = run_ipc_command(
        dir.path(),
        &Command::Split {
            axis: SplitAxis::Horizontal,
        },
    )
    .await
    .unwrap();
    assert!(split.contains("pane 2"));

    let _ = run_ipc_command(
        dir.path(),
        &Command::Notify {
            workspace_id: Some(1),
            pane_id: Some(1),
            title: Some("Agy".into()),
            body: "Tests green".into(),
            kind: Some(NoticeKind::NeedsInput),
        },
    )
    .await
    .unwrap();

    let json_out = run_ipc_command(dir.path(), &Command::Ls { json: true })
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 1);
    assert_eq!(
        parsed[0]["panes"]["1"]["notification"]["body"],
        "Tests green"
    );
    assert_eq!(
        parsed[0]["panes"]["1"]["notification"]["kind"],
        "needs-input"
    );

    let _ = run_ipc_command(
        dir.path(),
        &Command::Focus {
            workspace_id: 1,
            pane_id: 1,
        },
    )
    .await
    .unwrap();
    let _ = run_ipc_command(
        dir.path(),
        &Command::Close {
            workspace_id: 1,
            pane_id: 2,
        },
    )
    .await
    .unwrap();

    server.shutdown();
}

#[tokio::test]
async fn diff_does_not_require_ipc_server() {
    let home = tempdir().unwrap();
    let work = tempdir().unwrap();
    let diff = Command::Diff {
        path: Some(work.path().to_path_buf()),
    };

    let err = run_ipc_command(home.path(), &diff).await.unwrap_err();
    assert!(err.contains("not a git repository"), "{err}");
    assert!(!err.contains("ipc.json"), "{err}");

    let init = std::process::Command::new("git")
        .arg("-C")
        .arg(work.path())
        .args(["init", "-q"])
        .status()
        .unwrap();
    assert!(init.success());
    let out = run_ipc_command(home.path(), &diff).await.unwrap();
    assert!(out.contains("0 files"));

    let skill_out = run_ipc_command(home.path(), &Command::Skill).await.unwrap();
    assert!(skill_out.contains("arvine split"));
}

#[tokio::test]
async fn cli_new_split_feed_and_ls_roundtrip_over_live_ipc() {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let server = IpcServer::start(dir.path(), mgr.clone()).await.unwrap();

    run_ipc_command(
        dir.path(),
        &Command::New {
            name: "main".into(),
            worktree: None,
            cwd: Some(dir.path().to_path_buf()),
        },
    )
    .await
    .unwrap();
    run_ipc_command(
        dir.path(),
        &Command::Split {
            axis: SplitAxis::Horizontal,
        },
    )
    .await
    .unwrap();

    IpcClient::from_home(dir.path())
        .unwrap()
        .send(&IpcCommand::FeedPost {
            workspace_id: 1,
            pane_id: 1,
            value: r#"{"tool":"Bash"}"#.into(),
        })
        .await
        .unwrap();
    let ls = run_ipc_command(dir.path(), &Command::Ls { json: true })
        .await
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&ls).unwrap();
    assert_eq!(v[0]["panes"].as_object().map(|p| p.len()), Some(2));
    assert_eq!(v[0]["barn"]["feed/1/0000000001"]["author_pane"], 1);

    server.shutdown();
}

#[test]
fn skill_text_mentions_no_db_or_proxy_and_lists_current_commands() {
    use arvine::cli::AGENT_SKILL_MARKDOWN as s;
    assert!(!s.contains("arvine.db") && !s.to_lowercase().contains("proxy"));
    for cmd in ["arvine ls", "arvine split", "arvine diff"] {
        assert!(s.contains(cmd), "{cmd}");
    }
}

#[test]
fn cli_parses_rename_with_one_or_many_words_and_rejects_bad_input() {
    assert_eq!(
        parse_args(&args(&["rename", "3", "build"])),
        Ok(Command::Rename {
            workspace_id: 3,
            name: "build".into()
        })
    );
    assert_eq!(
        parse_args(&args(&["rename", "3", "my", "api", "work"])),
        Ok(Command::Rename {
            workspace_id: 3,
            name: "my api work".into()
        })
    );
    assert!(parse_args(&args(&["rename", "3"])).is_err());
    assert!(parse_args(&args(&["rename"])).is_err());
    assert!(parse_args(&args(&["rename", "abc", "x"])).is_err());
}

#[test]
fn cli_parses_bare_ls_split_and_new_defaults() {
    assert_eq!(parse_args(&args(&["ls"])), Ok(Command::Ls { json: false }));
    assert_eq!(
        parse_args(&args(&["split"])),
        Ok(Command::Split {
            axis: SplitAxis::Horizontal
        })
    );
    assert_eq!(
        parse_args(&args(&["new"])),
        Ok(Command::New {
            name: "workspace".into(),
            worktree: None,
            cwd: None,
        })
    );
    assert_eq!(
        parse_args(&args(&["new", "--cwd", "a/b"])),
        Ok(Command::New {
            name: "workspace".into(),
            worktree: None,
            cwd: Some(PathBuf::from("a/b")),
        })
    );
    assert!(parse_args(&args(&["new", "--bogus"])).is_err());
}

#[test]
fn cli_parses_hook_leniently_and_diff_strictly() {
    assert_eq!(
        parse_args(&args(&["hook"])),
        Ok(Command::Hook { json: false })
    );
    assert_eq!(
        parse_args(&args(&["hook", "--json"])),
        Ok(Command::Hook { json: true })
    );
    assert_eq!(
        parse_args(&args(&["hook", "--bogus"])),
        Ok(Command::Hook { json: false })
    );
    assert_eq!(
        parse_args(&args(&["hook", "--json", "x"])),
        Ok(Command::Hook { json: true })
    );
    assert_eq!(
        parse_args(&args(&["diff"])),
        Ok(Command::Diff { path: None })
    );
    assert_eq!(
        parse_args(&args(&["diff", "a/b"])),
        Ok(Command::Diff {
            path: Some(PathBuf::from("a/b"))
        })
    );
    assert!(parse_args(&args(&["diff", "--foo"])).is_err());
}
