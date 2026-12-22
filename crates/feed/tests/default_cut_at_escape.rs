//! Text may stop anywhere, also right after a backslash inside a quoted part of a default.
use arvine_feed::{parse_hook, redact, redact_output};

#[test]
fn a_default_cut_after_a_backslash_does_not_panic() {
    let out = redact(r#"token: str = load("a\"#);
    assert!(out.starts_with("token: "), "{out:?}");
}

#[test]
fn text_cut_at_any_point_of_a_default_is_redacted_without_panic() {
    let mut failed = Vec::new();
    for whole in [
        r#"def f(token: str = load("s3cret\n", 'b\'c')) -> str:"#,
        r#"const key: string = env.key ?? "s3cret\"x";"#,
        r#"let password: String = format!("s3cret\\{}", 'x');"#,
        "var password string = load(\"s3cret\\n\")\n",
        "def f(\n    session: Session = open('s3cret\\\n    b\\t'),\n):\n    pass\n",
        "+    api_key: str = Field(default='s3cret\\\\')\r\n+    b: int = 1\r\n",
    ] {
        for (at, _) in whole.char_indices().chain([(whole.len(), ' ')]) {
            let text = &whole[..at];
            for (name, run) in [
                ("redact", redact as fn(&str) -> String),
                ("redact_output", redact_output),
            ] {
                match std::panic::catch_unwind(|| run(text)) {
                    Ok(out) if !out.contains("s3cret") => {}
                    Ok(out) => failed.push(format!("{name} shows {out:?}")),
                    Err(_) => failed.push(format!("{name} panics on {text:?}")),
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn a_hook_command_cut_at_its_size_limit_keeps_its_event() {
    // The command is cut at 8 KiB, here right after the backslash.
    let head = "def f(token: str = load(\"";
    let pad = "x\n".repeat(8 * 1024 / 2);
    let pad = &pad[..8 * 1024 - head.len() - 1];
    let command = format!("{pad}{head}\\n\"))");
    let hook = serde_json::json!({"tool_name": "Bash", "tool_input": {"command": command}});
    assert!(parse_hook(&hook.to_string()).is_some());
}

#[test]
fn a_go_default_ending_in_a_backslash_does_not_panic() {
    let out = redact(r#"var token string = load('x\"#);
    assert!(out.starts_with("var token "), "{out:?}");
}
