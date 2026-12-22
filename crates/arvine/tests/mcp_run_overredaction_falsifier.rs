use std::path::Path;
use std::process::Command;

use arvine::mcp::{handle_line_with, McpOptions, Tier};
use serde_json::{json, Value};

async fn run(dir: &Path, program: &str, args: &[&str]) -> String {
    let o = McpOptions {
        tools: Tier::All,
        ..McpOptions::default()
    };
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "run",
        "arguments": {"program": program, "args": args, "cwd": dir.to_str().unwrap()}}})
    .to_string();
    let r = handle_line_with(Path::new("."), &line, &o).await.unwrap();
    let v: Value = serde_json::from_str(&r).unwrap();
    v["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string()
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git").args(args).current_dir(dir).output();
    assert!(out.unwrap().status.success(), "git {args:?}");
}

// Search results and diff hunks show the line that opens a block without the line that closes
// it. `name = {` then hides everything that follows, other files included.

#[tokio::test]
async fn rg_keeps_the_matches_after_a_line_that_opens_a_block() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    write("a.ts", "export const authOptions = {\n  debug: true,\n};\n");
    write("b.ts", "import { authOptions } from './a';\n");
    write("c.ts", "serve(authOptions);\n");
    let shown = run(dir.path(), "rg", &["authOptions"]).await;
    assert!(shown.contains("c.ts:1:serve(authOptions);"), "{shown:?}");
}

#[tokio::test]
async fn an_opened_block_never_hides_the_output_of_other_files() {
    let mut lost = Vec::new();
    for open in [
        "export const authOptions = {",
        "const sessionRoutes = [",
        "tokens = [",
        "let keymap = {",
        "KEYWORDS := {",
        "let token_query = \"",
    ] {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        let write = |first: &str| {
            let a = format!("{first}\n{open}\n  one,\n  two,\n  three,\n  four,\n  five,\n");
            std::fs::write(dir.path().join("a.txt"), a).unwrap();
            std::fs::write(dir.path().join("b.txt"), format!("plain {first}\n")).unwrap();
        };
        write("before");
        git(dir.path(), &["add", "."]);
        write("after");
        let word = open.trim_end_matches(['{', '[', ' ', '=', ':']);
        let pattern = format!("{word}|plain");
        let calls: [(&str, &[&str]); 3] = [
            ("rg", &[&pattern]),
            ("git", &["grep", "-nE", &pattern]),
            ("git", &["diff"]),
        ];
        for (program, args) in calls {
            let shown = run(dir.path(), program, args).await;
            if !shown.contains("plain after") {
                lost.push(format!("{program} {args:?} -> {shown:?}"));
            }
        }
    }
    assert!(lost.is_empty(), "other file hidden: {lost:#?}");
}
