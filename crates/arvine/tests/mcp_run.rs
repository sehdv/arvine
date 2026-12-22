use std::path::Path;

use arvine::mcp::{handle_line_with, parse_flags, McpOptions, Tier};
use serde_json::{json, Value};

async fn rpc(tools: Tier, method: &str, params: Value) -> Value {
    let o = McpOptions {
        tools,
        ..McpOptions::default()
    };
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
    let r = handle_line_with(Path::new("."), &line, &o).await.unwrap();
    serde_json::from_str(&r).unwrap()
}

async fn call(name: &str, args: Value) -> Value {
    rpc(
        Tier::All,
        "tools/call",
        json!({"name": name, "arguments": args}),
    )
    .await
}

fn text(v: &Value) -> &str {
    v["result"]["content"][0]["text"].as_str().unwrap()
}

#[tokio::test]
async fn only_the_all_tier_offers_run_tools() {
    for t in [
        Tier::Base,
        Tier::Read,
        Tier::Layout,
        Tier::Launch,
        Tier::All,
    ] {
        let list = rpc(t, "tools/list", json!({})).await.to_string();
        assert_eq!(list.contains("\"run\""), t == Tier::All, "{t:?}");
        assert_eq!(list.contains("\"run_batch\""), t == Tier::All, "{t:?}");
        if t != Tier::All {
            let r = rpc(
                t,
                "tools/call",
                json!({"name": "run", "arguments": {"program": "ls"}}),
            )
            .await;
            assert_eq!(r["error"]["code"], -32602, "{t:?}");
        }
    }
    let o = parse_flags(&["--tools", "all", "--allow", "claude"]).unwrap();
    assert_eq!(o.tools, Tier::All);
}

#[tokio::test]
async fn builtin_runs_in_process_and_external_by_argv() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
    let cwd = dir.path().to_str().unwrap();
    let r = call(
        "run",
        json!({"program": "cat", "args": ["a.txt"], "cwd": cwd}),
    )
    .await;
    assert_eq!(r["result"]["isError"], false);
    assert!(text(&r).contains("hello"));
    let r = call("run", json!({"program": "cargo", "args": ["--version"]})).await;
    assert!(text(&r).starts_with("cargo "), "{r}");
    // a shell would expand this; argv passes it through and cargo rejects it
    let r = call("run", json!({"program": "cargo", "args": ["&& echo x"]})).await;
    assert_eq!(r["result"]["isError"], true);
    assert!(text(&r).contains("[exit "), "{r}");
    let r = call("run", json!({"program": "arvine-no-such-program"})).await;
    assert!(text(&r).starts_with("could not run"));
}

#[tokio::test]
async fn batch_keeps_input_order_and_flags_failure() {
    let r = call(
        "run_batch",
        json!({"commands": [
            {"program": "cargo", "args": ["--version"]},
            {"program": "arvine-no-such-program"},
            {"program": "ls"},
        ]}),
    )
    .await;
    let t = text(&r);
    let at = |s: &str| t.find(s).unwrap_or_else(|| panic!("{s} missing: {t}"));
    assert!(at("## 1 cargo") < at("## 2 arvine-no-such-program"));
    assert!(at("## 2 arvine-no-such-program") < at("## 3 ls"));
    assert_eq!(r["result"]["isError"], true);
}

#[tokio::test]
async fn bad_params_are_rejected() {
    for (name, args) in [
        ("run", json!({})),
        ("run", json!({"program": ""})),
        ("run", json!({"program": "ls", "args": "-l"})),
        ("run", json!({"program": "ls", "args": [1]})),
        ("run", json!({"program": "ls", "cwd": "zz_no_such_dir"})),
        ("run", json!({"program": "ls", "timeout_ms": 0})),
        ("run", json!({"program": "ls", "timeout_ms": 600_001})),
        ("run_batch", json!({})),
        ("run_batch", json!({"commands": []})),
        ("run_batch", json!({"commands": ["ls"]})),
        (
            "run_batch",
            json!({"commands": vec![json!({"program": "ls"}); 65]}),
        ),
    ] {
        let r = call(name, args.clone()).await;
        assert_eq!(r["error"]["code"], -32602, "{name} {args}");
    }
}
