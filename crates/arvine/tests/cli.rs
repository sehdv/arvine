use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arvine::cli::{parse_args, run_ipc_command, Command};
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcServer};
use arvine_mux::mailbox::MailRecipient;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};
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
        })
    );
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
    let out = run_ipc_command(
        home.path(),
        &Command::Diff {
            path: Some(work.path().to_path_buf()),
        },
    )
    .await
    .unwrap();
    assert!(out.contains("0 files"));

    let skill_out = run_ipc_command(home.path(), &Command::Skill).await.unwrap();
    assert!(skill_out.contains("arvine barn ls"));
    assert!(skill_out.contains("arvine mail send"));
}

#[test]
fn cli_parses_mail_send_inbox_and_ack_commands() {
    assert_eq!(
        parse_args(&args(&[
            "mail",
            "send",
            "--workspace",
            "1",
            "--from",
            "1",
            "--to",
            "2",
            "--subject",
            "review",
            "please",
            "check",
            "diff"
        ])),
        Ok(Command::MailSend {
            workspace_id: Some(1),
            from_pane: Some(1),
            to: MailRecipient::Pane(2),
            subject: Some("review".into()),
            body: "please check diff".into(),
        })
    );
    assert_eq!(
        parse_args(&args(&["mail", "send", "--to", "all", "tests", "green"])),
        Ok(Command::MailSend {
            workspace_id: None,
            from_pane: None,
            to: MailRecipient::All,
            subject: None,
            body: "tests green".into(),
        })
    );
    assert_eq!(
        parse_args(&args(&[
            "mail",
            "inbox",
            "--workspace",
            "1",
            "--pane",
            "2",
            "--unread",
            "--json"
        ])),
        Ok(Command::MailInbox {
            workspace_id: Some(1),
            pane_id: Some(2),
            unread_only: true,
            json: true,
        })
    );
    assert_eq!(
        parse_args(&args(&[
            "mail",
            "ack",
            "--workspace",
            "1",
            "--pane",
            "2",
            "7"
        ])),
        Ok(Command::MailAck {
            workspace_id: Some(1),
            pane_id: Some(2),
            message_id: 7,
        })
    );
    // Missing --to or empty body must fail cleanly.
    assert!(parse_args(&args(&["mail", "send", "hello"])).is_err());
    assert!(parse_args(&args(&["mail", "send", "--to", "2"])).is_err());
    assert!(parse_args(&args(&["mail", "ack"])).is_err());
}

#[tokio::test]
async fn cli_mail_commands_roundtrip_over_live_ipc() {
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

    let sent = run_ipc_command(
        dir.path(),
        &Command::MailSend {
            workspace_id: Some(1),
            from_pane: Some(1),
            to: MailRecipient::Pane(2),
            subject: Some("handoff".into()),
            body: "ready for tests".into(),
        },
    )
    .await
    .unwrap();
    assert!(sent.contains("#1"));

    let inbox_json = run_ipc_command(
        dir.path(),
        &Command::MailInbox {
            workspace_id: Some(1),
            pane_id: Some(2),
            unread_only: true,
            json: true,
        },
    )
    .await
    .unwrap();
    let msgs: serde_json::Value = serde_json::from_str(&inbox_json).unwrap();
    assert_eq!(msgs.as_array().unwrap().len(), 1);
    assert_eq!(msgs[0]["body"], "ready for tests");

    run_ipc_command(
        dir.path(),
        &Command::MailAck {
            workspace_id: Some(1),
            pane_id: Some(2),
            message_id: 1,
        },
    )
    .await
    .unwrap();

    let after_ack = run_ipc_command(
        dir.path(),
        &Command::MailInbox {
            workspace_id: Some(1),
            pane_id: Some(2),
            unread_only: true,
            json: true,
        },
    )
    .await
    .unwrap();
    let msgs_after: serde_json::Value = serde_json::from_str(&after_ack).unwrap();
    assert!(msgs_after.as_array().unwrap().is_empty());

    // Barn CLI roundtrip over live IPC
    IpcClient::from_home(dir.path())
        .unwrap()
        .send(&IpcCommand::FeedPost {
            workspace_id: 1,
            pane_id: 1,
            value: r#"{"tool":"Bash"}"#.into(),
        })
        .await
        .unwrap();

    let barn_json = run_ipc_command(
        dir.path(),
        &Command::BarnLs {
            workspace_id: Some(1),
            json: true,
        },
    )
    .await
    .unwrap();
    let entries: serde_json::Value = serde_json::from_str(&barn_json).unwrap();
    assert_eq!(entries.as_array().unwrap().len(), 1);
    assert_eq!(entries[0]["key"], "feed/1/0000000001");
    assert!(entries[0].get("pinned").is_none());

    run_ipc_command(
        dir.path(),
        &Command::BarnRm {
            workspace_id: Some(1),
            key: "feed/1/0000000001".into(),
        },
    )
    .await
    .unwrap();

    let cleared = run_ipc_command(
        dir.path(),
        &Command::BarnClear {
            workspace_id: Some(1),
        },
    )
    .await
    .unwrap();
    assert!(cleared.contains("cleared 0"));

    server.shutdown();
}

#[test]
fn cli_parses_barn_ls_rm_and_clear_commands() {
    assert_eq!(
        parse_args(&args(&["barn", "ls", "--workspace", "1", "--json"])),
        Ok(Command::BarnLs {
            workspace_id: Some(1),
            json: true,
        })
    );
    assert_eq!(
        parse_args(&args(&["barn", "rm", "--workspace", "1", "plan"])),
        Ok(Command::BarnRm {
            workspace_id: Some(1),
            key: "plan".into(),
        })
    );
    assert_eq!(
        parse_args(&args(&["barn", "clear", "--workspace", "1"])),
        Ok(Command::BarnClear {
            workspace_id: Some(1),
        })
    );
    assert!(parse_args(&args(&["barn", "rm"])).is_err());
}

#[test]
fn skill_text_says_state_is_in_memory_and_mentions_no_proxy() {
    use arvine::cli::AGENT_SKILL_MARKDOWN as s;
    assert!(s.contains("in-memory"));
    assert!(!s.contains("arvine.db") && !s.to_lowercase().contains("proxy"));
    for cmd in ["arvine barn ls", "arvine mail send", "arvine mail inbox"] {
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
fn cli_parses_mail_ack_and_pane_alias_for_from() {
    assert_eq!(
        parse_args(&args(&[
            "mail",
            "ack",
            "--workspace",
            "1",
            "--pane",
            "2",
            "9"
        ])),
        Ok(Command::MailAck {
            workspace_id: Some(1),
            pane_id: Some(2),
            message_id: 9,
        })
    );
    let via_pane = parse_args(&args(&["mail", "send", "--pane", "3", "--to", "4", "hi"]));
    let via_from = parse_args(&args(&["mail", "send", "--from", "3", "--to", "4", "hi"]));
    assert!(via_pane.is_ok());
    assert_eq!(via_pane, via_from);
    assert!(parse_args(&args(&[
        "mail", "send", "--from", "3", "--pane", "3", "--to", "4", "hi"
    ]))
    .is_err());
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
