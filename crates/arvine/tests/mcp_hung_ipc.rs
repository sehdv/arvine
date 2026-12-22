//! A arvine IPC peer that accepts but never answers must not hang the MCP server:
//! every tool call gets a one-line isError result in bounded time, and the loop keeps serving.

use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::process::Command;

#[tokio::test]
async fn hung_ipc_peer_yields_bounded_tool_errors_for_every_tool() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    std::fs::write(
        home.path().join("ipc.json"),
        json!({"addr": addr.to_string(), "key": "k"}).to_string(),
    )
    .unwrap();
    // Accept and hold every connection open, never replying.
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s);
        }
    });

    let mut child = Command::new(env!("CARGO_BIN_EXE_arvine"))
        .arg("mcp")
        .env("ARVINE_HOME", home.path())
        .env("ARVINE_WORKSPACE", "1")
        .env("ARVINE_PANE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap()).lines();

    let calls = [
        ("mail_send", json!({"to": "all", "body": "b"})),
        ("mail_inbox", json!({})),
        ("mail_ack", json!({"message_id": 1})),
        ("board_set", json!({"topic": "k", "text": "t"})),
        ("board_reply", json!({"topic": "k", "text": "t"})),
        ("board_list", json!({})),
        ("board_digest", json!({})),
        ("pane_tail", json!({"pane": 1})),
    ];
    for (i, (name, args)) in calls.iter().enumerate() {
        let req = json!({"jsonrpc":"2.0","id":i,"method":"tools/call",
            "params":{"name":name,"arguments":args}});
        stdin
            .write_all(format!("{req}\n").as_bytes())
            .await
            .unwrap();
        stdin.flush().await.unwrap();
        let l = tokio::time::timeout(Duration::from_secs(15), out.next_line())
            .await
            .unwrap_or_else(|_| panic!("{name}: server blocked on a hung ipc peer"))
            .unwrap()
            .unwrap();
        let v: Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["id"], i, "{v}");
        assert_eq!(v["result"]["isError"], true, "{name}: {v}");
        let text = v["result"]["content"][0]["text"].as_str().unwrap();
        assert!(!text.is_empty() && !text.contains('\n'), "{text:?}");
    }
}
