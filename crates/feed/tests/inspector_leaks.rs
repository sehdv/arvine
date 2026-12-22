//! Every field a hook payload can reach the feed through must be free of credentials.
use arvine_feed::{parse_hook, redact, to_value};

const SECRET: &str = "zz998877qq";

fn gh_pat() -> String {
    [
        "github",
        "_pat_11ABCDEFG0",
        SECRET,
        "_abcdefghijklmnopqrstuvwxyz",
    ]
    .concat()
}

#[test]
fn fine_grained_github_tokens_are_redacted_everywhere() {
    let pat = gh_pat();
    for cmd in [
        format!("echo {pat}"),
        format!("git clone https://{pat}@github.com/o/r"),
        format!("gh api -H x {pat}"),
    ] {
        let out = redact(&cmd);
        assert!(!out.contains(SECRET), "{cmd:?} -> {out:?}");
    }
}

#[test]
fn escaped_quotes_and_newlines_do_not_end_a_secret_value_early() {
    for cmd in [
        format!(r#"TOKEN="abc\"{SECRET}""#),
        format!(r#"{{"content":"password:\n  {SECRET}"}}"#),
        format!(r#"{{"content":"{{\"password\":\"x\\\"{SECRET}\"}}"}}"#),
    ] {
        let out = redact(&cmd);
        assert!(!out.contains(SECRET), "{cmd:?} -> {out:?}");
    }
    let payload =
        format!(r#"{{"tool_name":"Write","tool_input":{{"content":"password:\n  {SECRET}"}}}}"#);
    let v = to_value(&parse_hook(&payload).unwrap());
    assert!(!v.contains(SECRET), "{v}");
}

#[test]
fn call_ids_are_redacted_like_every_other_copied_field() {
    let sk = format!("sk-ant-api03-{SECRET}");
    for payload in [
        format!(r#"{{"tool_name":"Bash","tool_input":{{"command":"ls"}},"tool_use_id":"{sk}"}}"#),
        format!(r#"{{"tool_name":"Bash","id":"{sk}"}}"#),
        format!(
            r#"{{"hookEventName":"PreToolUse","toolCall":{{"id":"{sk}","name":"run","args":{{}}}}}}"#
        ),
    ] {
        let v = to_value(&parse_hook(&payload).unwrap());
        assert!(!v.contains(SECRET), "{v}");
    }
}
