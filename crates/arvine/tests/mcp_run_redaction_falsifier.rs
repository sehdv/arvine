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

// UTF-16 text (what `>` writes in Windows PowerShell) is decoded as UTF-8 before redaction, so a
// NUL sits between all letters and no secret name is recognised.

fn utf16(text: &str, order: fn(u16) -> [u8; 2]) -> Vec<u8> {
    format!("\u{feff}{text}")
        .encode_utf16()
        .flat_map(order)
        .collect()
}

fn reveals(shown: &str) -> bool {
    shown.replace('\0', "").contains("orchidlantern")
}

#[tokio::test]
async fn cat_hides_a_secret_in_a_utf16_env_file() {
    let dir = tempfile::tempdir().unwrap();
    let env = "API_KEY=orchidlantern\r\n";
    std::fs::write(dir.path().join(".env"), env).unwrap();
    assert!(!reveals(&run(dir.path(), "cat", &[".env"]).await), "utf-8");
    std::fs::write(dir.path().join(".env"), utf16(env, u16::to_le_bytes)).unwrap();
    let shown = run(dir.path(), "cat", &[".env"]).await;
    assert!(!reveals(&shown), "secret shown: {shown:?}");
}

#[tokio::test]
async fn no_command_reveals_a_secret_because_the_text_is_utf16() {
    let git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git").args(args).current_dir(dir).output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    let mut leaks = Vec::new();
    for (order, encode) in [
        ("le", u16::to_le_bytes as fn(u16) -> [u8; 2]),
        ("be", u16::to_be_bytes),
    ] {
        for secret in [
            "API_KEY=orchidlantern\r\n",
            "\"password\": \"orchidlantern\"\r\n",
            "db://bob:orchidlantern@db.example/x\r\n",
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("f"), utf16(secret, encode)).unwrap();
            git(dir.path(), &["init", "-q"]);
            let blob = git(dir.path(), &["hash-object", "-w", "--no-filters", "f"]);
            let calls: [(&str, &[&str]); 5] = [
                ("cat", &["f"]),
                ("slice", &["f", "1", "1"]),
                ("outline", &["f"]),
                ("rg", &["orchid", "f"]),
                ("git", &["cat-file", "blob", blob.trim()]),
            ];
            for (program, args) in calls {
                if reveals(&run(dir.path(), program, args).await) {
                    leaks.push(format!("{program} {order} {}", secret.trim()));
                }
            }
        }
    }
    assert!(leaks.is_empty(), "secret shown: {leaks:#?}");
}

// The runner cuts its output before the reply is redacted. A secret marked only by what follows
// it (the `@` of a url) loses that mark, and the end of the cut text is shown.

/// Lines of 100 bytes up to `cap`, with the cut `keep` bytes into the url.
fn url_across(cap: usize, keep: usize) -> String {
    let before = cap - keep;
    let line = format!("{}\n", "p".repeat(99));
    let mut text = line.repeat(before / 100);
    text.push_str(&" ".repeat(before % 100));
    text.push_str("db://bob:orchidlantern@db.example/x\n");
    text.push_str(&line.repeat(50));
    text
}

#[tokio::test]
async fn cat_hides_a_url_password_at_its_output_limit() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("f"), url_across(100_000, 22)).unwrap();
    let shown = run(dir.path(), "cat", &["f"]).await;
    assert!(!shown.contains("orchid"), "password shown at the cut");
}

#[tokio::test]
async fn no_output_limit_of_the_runner_reveals_a_url_password() {
    let mut leaks = Vec::new();
    for keep in 15..=22 {
        for (label, cap) in [("cat", 100_000), ("slice", 100_000), ("program", 1 << 20)] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("f"), url_across(cap, keep)).unwrap();
            let shown = match label {
                "cat" => run(dir.path(), "cat", &["f"]).await,
                "slice" => run(dir.path(), "slice", &["f", "1", "5000"]).await,
                _ if cfg!(windows) => run(dir.path(), "cmd", &["/d", "/c", "type f"]).await,
                _ => run(dir.path(), "sh", &["-c", "cat f"]).await,
            };
            if shown.contains("orchid") {
                leaks.push(format!("{label}, cut {keep} bytes into the url"));
            }
        }
    }
    assert!(leaks.is_empty(), "password shown: {leaks:#?}");
}

// A secret name is only seen when it touches the `=`, but ini, toml and source files put a space.

#[tokio::test]
async fn cat_hides_the_secret_in_an_aws_credentials_file() {
    let dir = tempfile::tempdir().unwrap();
    let ini = "[default]\naws_secret_access_key = orchidlantern\n";
    std::fs::write(dir.path().join("f"), ini).unwrap();
    let shown = run(dir.path(), "cat", &["f"]).await;
    assert!(!reveals(&shown), "secret shown: {shown:?}");
}

#[tokio::test]
async fn spaces_before_the_separator_never_reveal_a_secret() {
    let mut leaks = Vec::new();
    for name in ["password", "api_key", "\"auth_token\"", "client-secret"] {
        for gap in [" ", "  ", "\t"] {
            for separator in ["=", ":"] {
                for value in ["orchidlantern", "\"orchidlantern\"", "'orchidlantern'"] {
                    let line = format!("{name}{gap}{separator} {value}\n");
                    let dir = tempfile::tempdir().unwrap();
                    std::fs::write(dir.path().join("f"), &line).unwrap();
                    for args in [&["cat", "f"][..], &["rg", "orchid", "f"]] {
                        if reveals(&run(dir.path(), args[0], &args[1..]).await) {
                            leaks.push(format!("{} {line:?}", args[0]));
                        }
                    }
                }
            }
        }
    }
    assert!(leaks.is_empty(), "{} shown: {leaks:#?}", leaks.len());
}

// One mention of a credentials file name anywhere replaces the whole output, not just its line.

#[tokio::test]
async fn fd_still_lists_a_project_that_has_an_auth_json_translation() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("locales/en")).unwrap();
    std::fs::write(dir.path().join("locales/en/auth.json"), "{}\n").unwrap();
    std::fs::write(dir.path().join("main.rs"), "fn main() {}\n").unwrap();
    let shown = run(dir.path(), "fd", &[]).await;
    assert!(shown.contains("main.rs"), "whole listing gone: {shown:?}");
}

#[tokio::test]
async fn a_credentials_file_name_never_hides_the_unrelated_lines() {
    let mut lost = Vec::new();
    for name in ["auth.json", "oauth.json", ".credentials.json"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(name), "{}\n").unwrap();
        let notes = format!("fn keepme() {{}}\n// see {name}\nfn keepme2() {{}}\n");
        std::fs::write(dir.path().join("keepme.rs"), &notes).unwrap();
        std::fs::write(dir.path().join("old"), format!("// {name}\n")).unwrap();
        let program: &[&str] = if cfg!(windows) {
            &["cmd", "/d", "/c", "type keepme.rs"]
        } else {
            &["sh", "-c", "cat keepme.rs"]
        };
        let calls: [&[&str]; 8] = [
            &["fd"],
            &["ls"],
            &["rg", "keepme|see", "keepme.rs"],
            &["cat", "keepme.rs"],
            &["slice", "keepme.rs", "1", "3"],
            &["diff", "old", "keepme.rs"],
            &["cat", "keepme.rs", "old"],
            program,
        ];
        for args in calls {
            if !run(dir.path(), args[0], &args[1..])
                .await
                .contains("keepme")
            {
                lost.push(format!("{name}: {}", args.join(" ")));
            }
        }
    }
    assert!(lost.is_empty(), "whole output replaced: {lost:#?}");
}
