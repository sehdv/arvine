use std::path::Path;

use arvine::mcp::{handle_line_with, McpOptions, Tier};
use serde_json::{json, Value};

/// Context lines of `git grep` carry a file prefix, which must not uncover a bracketed secret.
#[tokio::test]
async fn git_grep_context_keeps_a_bracketed_secret_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let text = "\"tokens\": [\n    \"hunter2a\",\n    \"hunter2b\",\n]\n";
    std::fs::write(dir.path().join("config.json"), text).unwrap();
    let o = McpOptions {
        tools: Tier::All,
        ..McpOptions::default()
    };
    let mut leaked = Vec::new();
    for flags in ["-A3", "-nA3", "-hnA3"] {
        let args = ["grep", "--no-index", flags, "tokens"];
        let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "run",
            "arguments": {"program": "git", "args": args, "cwd": dir.path().to_str().unwrap()}}})
        .to_string();
        let r = handle_line_with(Path::new("."), &line, &o).await.unwrap();
        let v: Value = serde_json::from_str(&r).unwrap();
        let shown = v["result"]["content"][0]["text"].as_str().unwrap();
        assert!(shown.contains("tokens"), "{flags}: {shown:?}");
        if shown.contains("hunter2") {
            leaked.push(format!("{flags}: {shown:?}"));
        }
    }
    assert!(leaked.is_empty(), "{leaked:#?}");
}
