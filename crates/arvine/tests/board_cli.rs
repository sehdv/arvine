use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::process::Command as ProcessCommand;

use arvine::board_cli::{parse, BoardCommand};
use arvine::cli::{parse_args, Command};
use arvine_mux::ipc::IpcServer;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};
use tempfile::tempdir;

fn b(rest: &[&str]) -> Result<BoardCommand, String> {
    parse(rest)
}

fn p(a: &[&str]) -> Result<Command, String> {
    parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<String>>())
}

#[test]
fn parse_set_defaults_and_flags() {
    assert_eq!(
        b(&["set", "k", "v"]).unwrap(),
        BoardCommand::Set {
            workspace_id: None,
            author_pane: None,
            pinned: false,
            key: "k".into(),
            text: "v".into()
        }
    );
    assert_eq!(
        b(&[
            "set",
            "--workspace",
            "3",
            "--pane",
            "7",
            "--pin",
            "k",
            "a",
            "b"
        ])
        .unwrap(),
        BoardCommand::Set {
            workspace_id: Some(3),
            author_pane: Some(7),
            pinned: true,
            key: "k".into(),
            text: "a b".into()
        }
    );
}

#[test]
fn parse_flags_after_key_stay_in_text() {
    assert_eq!(
        b(&["set", "tip", "use", "--pin", "for", "notes"]).unwrap(),
        BoardCommand::Set {
            workspace_id: None,
            author_pane: None,
            pinned: false,
            key: "tip".into(),
            text: "use --pin for notes".into()
        }
    );
}

#[test]
fn parse_reply_show_ls_rm_clear_digest() {
    assert_eq!(
        b(&["reply", "--workspace", "2", "--pane", "5", "k", "yes", "ok"]).unwrap(),
        BoardCommand::Reply {
            workspace_id: Some(2),
            author_pane: Some(5),
            key: "k".into(),
            text: "yes ok".into()
        }
    );
    assert_eq!(
        b(&["reply", "k", "hi"]).unwrap(),
        BoardCommand::Reply {
            workspace_id: None,
            author_pane: None,
            key: "k".into(),
            text: "hi".into()
        }
    );
    assert_eq!(
        b(&["show", "k"]).unwrap(),
        BoardCommand::Show {
            workspace_id: None,
            json: false,
            key: "k".into()
        }
    );
    assert_eq!(
        b(&["show", "--workspace", "4", "--json", "k"]).unwrap(),
        BoardCommand::Show {
            workspace_id: Some(4),
            json: true,
            key: "k".into()
        }
    );
    assert_eq!(
        b(&["ls"]).unwrap(),
        BoardCommand::Ls {
            workspace_id: None,
            json: false
        }
    );
    assert_eq!(
        b(&["ls", "--workspace", "9", "--json"]).unwrap(),
        BoardCommand::Ls {
            workspace_id: Some(9),
            json: true
        }
    );
    assert_eq!(
        b(&["rm", "k"]).unwrap(),
        BoardCommand::Rm {
            workspace_id: None,
            key: "k".into()
        }
    );
    assert_eq!(
        b(&["rm", "--workspace", "1", "k"]).unwrap(),
        BoardCommand::Rm {
            workspace_id: Some(1),
            key: "k".into()
        }
    );
    assert_eq!(
        b(&["clear"]).unwrap(),
        BoardCommand::Clear { workspace_id: None }
    );
    assert_eq!(
        b(&["clear", "--workspace", "6"]).unwrap(),
        BoardCommand::Clear {
            workspace_id: Some(6)
        }
    );
    assert_eq!(
        b(&["digest"]).unwrap(),
        BoardCommand::Digest { workspace_id: None }
    );
    assert_eq!(
        b(&["digest", "--workspace", "8"]).unwrap(),
        BoardCommand::Digest {
            workspace_id: Some(8)
        }
    );
}

#[test]
fn parse_errors() {
    assert!(b(&[]).is_err());
    assert!(b(&["bogus"]).is_err());
    assert!(b(&["set"]).is_err());
    assert!(b(&["set", "k"]).is_err());
    assert!(b(&["reply", "k"]).is_err());
    assert!(b(&["show"]).is_err());
    assert!(b(&["rm"]).is_err());
}

#[test]
fn board_routes_and_barn_set_stays_removed() {
    assert!(matches!(
        p(&["board", "set", "k", "v"]),
        Ok(Command::Board(_))
    ));
    assert!(p(&["board", "bogus"]).is_err());
    assert!(p(&["barn", "set", "k", "v"]).is_err());
}

#[test]
fn hook_digest_parses() {
    assert!(matches!(p(&["hook", "--digest"]), Ok(Command::HookDigest)));
    assert!(matches!(
        p(&["hook", "--digest", "--json"]),
        Ok(Command::HookDigest)
    ));
}

#[test]
fn usage_lists_board_and_digest() {
    let usage = p(&["bogus"]).unwrap_err();
    for s in [
        "arvine board set",
        "arvine board reply",
        "arvine board digest",
        "arvine hook --digest",
    ] {
        assert!(usage.contains(s), "{s} missing: {usage}");
    }
}

async fn arvine(
    home: &Path,
    args: &[&str],
    env: &[(&str, String)],
    unset: &[&str],
) -> std::process::Output {
    let mut cmd = ProcessCommand::new(env!("CARGO_BIN_EXE_arvine"));
    cmd.args(args).env("ARVINE_HOME", home);
    for (k, v) in env {
        cmd.env(k, v);
    }
    for k in unset {
        cmd.env_remove(k);
    }
    cmd.output().await.unwrap()
}

fn ok_text(out: &std::process::Output) -> String {
    assert!(
        out.status.success(),
        "failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn json(out: &std::process::Output) -> serde_json::Value {
    serde_json::from_str(&ok_text(out)).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn board_cli_end_to_end() {
    let home = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws1, p1, ws2, p2b, p2) = {
        let mut g = mgr.lock().unwrap();
        let (w1, pane1) = g.create_workspace("alpha", PathBuf::from("."));
        let (w2, pane2) = g.create_workspace("beta", PathBuf::from("."));
        let pane3 = g.split_pane(w1, pane1, SplitAxis::Horizontal).unwrap();
        (w1, pane1, w2, pane2, pane3)
    };
    let server = IpcServer::start(home.path(), mgr.clone()).await.unwrap();
    let h = home.path();
    let (w1s, p1s, p2s, w2s) = (
        ws1.to_string(),
        p1.to_string(),
        p2.to_string(),
        ws2.to_string(),
    );
    let c1 = [
        ("ARVINE_WORKSPACE", w1s.clone()),
        ("ARVINE_PANE", p1s.clone()),
    ];
    let c2 = [
        ("ARVINE_WORKSPACE", w1s.clone()),
        ("ARVINE_PANE", p2s.clone()),
    ];

    // set, then ls --json shows the author from ARVINE_PANE
    let out = arvine(h, &["board", "set", "plan", "ship", "it"], &c1, &[]).await;
    let s = ok_text(&out);
    assert!(
        s.contains("set note 'plan' (r1)") && s.contains(&format!("workspace {ws1}")),
        "{s}"
    );
    let v = json(&arvine(h, &["board", "ls", "--json"], &c1, &[]).await);
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["key"], "plan");
    assert_eq!(v[0]["text"], "ship it");
    assert_eq!(v[0]["author_pane"], p1);

    // ls text format
    let s = ok_text(&arvine(h, &["board", "ls"], &c1, &[]).await);
    assert!(s.contains("plan (r1, 0 replies): ship it"), "{s}");
    assert!(!s.contains("[pin]"), "{s}");

    // reply from pane 2, then show --json has the reply
    let s = ok_text(&arvine(h, &["board", "reply", "plan", "agreed"], &c2, &[]).await);
    assert!(s.contains("replied to 'plan' (1 replies)"), "{s}");
    let v = json(&arvine(h, &["board", "show", "--json", "plan"], &c1, &[]).await);
    assert_eq!(v["replies"][0]["text"], "agreed");
    assert_eq!(v["replies"][0]["author_pane"], p2);
    let s = ok_text(&arvine(h, &["board", "show", "plan"], &c1, &[]).await);
    assert!(s.contains(&format!("reply from pane {p2}: agreed")), "{s}");

    // pinned shows [pin] in ls text
    ok_text(
        &arvine(
            h,
            &["board", "set", "--pin", "rule", "be", "kind"],
            &c1,
            &[],
        )
        .await,
    );
    let s = ok_text(&arvine(h, &["board", "ls"], &c1, &[]).await);
    assert!(s.contains("[pin] rule"), "{s}");

    // digest contains the key
    let s = ok_text(&arvine(h, &["board", "digest"], &c1, &[]).await);
    assert!(s.contains("plan") && s.contains("rule"), "{s}");

    // a secret is masked on the server
    let secret = "sk-abcdefghijklmnop1234";
    ok_text(&arvine(h, &["board", "set", "leak", "token", secret], &c1, &[]).await);
    let v = json(&arvine(h, &["board", "show", "--json", "leak"], &c1, &[]).await);
    let text = v["text"].as_str().unwrap();
    assert!(!text.contains(secret), "{text}");
    assert!(text.contains("[redacted]"), "{text}");

    // rm, then a missing key is an error containing "not found"
    let s = ok_text(&arvine(h, &["board", "rm", "leak"], &c1, &[]).await);
    assert!(s.contains("removed note 'leak'"), "{s}");
    let out = arvine(h, &["board", "rm", "leak"], &c1, &[]).await;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not found"));

    // cross-workspace --workspace ignores the caller env
    ok_text(
        &arvine(
            h,
            &["board", "set", "--workspace", &w2s, "beta-note", "hi"],
            &c1,
            &[],
        )
        .await,
    );
    let v = json(&arvine(h, &["board", "ls", "--workspace", &w2s, "--json"], &c1, &[]).await);
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["key"], "beta-note");
    let v = json(&arvine(h, &["board", "ls", "--json"], &c1, &[]).await);
    assert!(v
        .as_array()
        .unwrap()
        .iter()
        .all(|n| n["key"] != "beta-note"));
    let _ = p2b;

    // clear reports the count, then ls is empty
    let s = ok_text(&arvine(h, &["board", "clear"], &c1, &[]).await);
    assert!(
        s.contains("cleared 2 notes") && s.contains(&format!("workspace {ws1}")),
        "{s}"
    );
    let v = json(&arvine(h, &["board", "ls", "--json"], &c1, &[]).await);
    assert!(v.as_array().unwrap().is_empty());

    server.shutdown();
}
