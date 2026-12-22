//! Class-level leak tests: token shapes, every copied field, escapes and multi-line values.
use arvine_feed::{parse_hook, redact, to_value};
use serde_json::{json, Value};

const S: &str = "Zq81xY07wV93uT55rQ29pN41mL63kJ87";

fn shapes() -> Vec<(&'static str, String)> {
    let c = |parts: &[&str]| parts.concat();
    vec![
        ("github_pat", c(&["github", "_pat_11AB", S, "_tail"])),
        ("ghp", c(&["gh", "p_", S])),
        ("ghs", c(&["gh", "s_", S])),
        ("gitlab", c(&["glp", "at-", S])),
        ("npm", c(&["np", "m_", S])),
        ("pypi", c(&["py", "pi-AgEIcHlwaS5vcmc", S])),
        ("sk-proj", c(&["s", "k-proj-", S])),
        ("sk-ant", c(&["s", "k-ant-api03-", S])),
        ("sk_live", c(&["s", "k_live_", S])),
        ("pk_test", c(&["p", "k_test_", S])),
        ("rk_live", c(&["r", "k_live_", S])),
        ("sendgrid", c(&["S", "G.", S, ".", S])),
        ("slack-app", c(&["xa", "pp-1-A0123-", S])),
        ("slack-bot", c(&["xo", "xb-123456-", S])),
        ("hf", c(&["h", "f_", S])),
        ("do", c(&["do", "p_v1_", S])),
        ("aws", c(&["AK", "IA", "ABCDEFGHIJ123456"])),
        ("google", c(&["AI", "za", S])),
        ("oauth", c(&["ya", "29.", S])),
        (
            "jwt",
            c(&["ey", "JhbGciOiJIUzI1NiJ9.eyJzdWIiOiIx", S, ".sig", S]),
        ),
    ]
}

#[test]
fn provider_token_shapes_are_redacted_as_bare_words_and_userinfo() {
    for (name, tok) in shapes() {
        for text in [
            format!("echo {tok}"),
            format!("echo \"{tok}\" done"),
            format!("git clone https://{tok}@host.test/o/r"),
            format!("git clone https://x-access:{tok}@host.test/o/r"),
        ] {
            let out = redact(&text);
            assert!(
                !out.contains(&tok[tok.len() - 12..]),
                "{name}: {text:?} -> {out:?}"
            );
        }
    }
}

#[test]
fn long_secret_words_after_an_auth_word_are_redacted_but_plain_hashes_are_not() {
    let hex = "0123456789abcdef0123456789abcdef01234567";
    for text in [
        format!("curl --header authorization {hex}"),
        format!("use token {hex} now"),
        format!("apikey {hex}"),
    ] {
        assert!(!redact(&text).contains(&hex[8..]), "{text}");
    }
    let sha = format!("git checkout {hex}");
    assert_eq!(redact(&sha), sha);
}

#[test]
fn colonless_userinfo_keeps_plain_usernames() {
    for keep in [
        "git clone git@github.com:o/r.git",
        "git clone https://git@github.com/o/r",
        "ssh://git@host/x",
        "open https://example.test/a@b",
    ] {
        assert_eq!(redact(keep), keep);
    }
}

#[test]
fn positional_and_flag_secrets_are_redacted() {
    for text in [
        format!("sshpass -p {S} ssh h"),
        format!("sshpass -p{S} ssh h"),
        format!("aws configure set aws_secret_access_key {S}"),
        format!("aws configure set aws_session_token {S}"),
        format!("mysql -u root -p{S} db"),
        format!("psql \"host=h user=u password={S} dbname=d\""),
        format!("psql 'host=h password={S}'"),
        format!("curl --oauth2-bearer {S} https://e.test"),
        format!("curl -H \"X-Auth-Token: {S}\" https://e.test"),
        format!("curl -H \"X-Custom-Secret: {S}\" https://e.test"),
        format!("curl -H 'X-Api-Key: {S}' https://e.test"),
        format!("curl https://e.test/p?access_token={S}&x=1"),
        format!("curl https://e.test/p?x=1&api_key={S}"),
    ] {
        let out = redact(&text);
        assert!(!out.contains(&S[6..]), "{text:?} -> {out:?}");
    }
}

#[test]
fn ordinary_commands_survive() {
    for keep in [
        "ls -la /tmp",
        "cargo test -p arvine --test hook",
        "git commit -m fix",
        "npm run build",
        "docker run -p 8080:80 nginx",
        "ssh -p 2222 host",
    ] {
        assert_eq!(redact(keep), keep);
    }
}

/// A secret planted in every key a payload can be read from never reaches the value.
#[test]
fn every_source_key_goes_through_the_one_finalizer() {
    let tok = ["gh", "p_", S].concat();
    let probe = &S[6..];
    let mut payloads: Vec<Value> = Vec::new();
    for k in ["tool_name", "toolName", "name"] {
        payloads.push(json!({k: tok}));
    }
    for k in [
        "tool_use_id",
        "toolUseId",
        "call_id",
        "callId",
        "tool_call_id",
        "toolCallId",
        "id",
    ] {
        payloads.push(json!({"tool_name": "Bash", k: tok}));
        payloads.push(json!({"tool_name": "Bash", k: format!("id-{tok}")}));
    }
    for k in ["tool_input", "toolInput", "input", "arguments", "args"] {
        for sk in [
            "command",
            "cmd",
            "file_path",
            "path",
            "pattern",
            "url",
            "query",
            "description",
            "CommandLine",
            "TargetFile",
            "AbsolutePath",
            "SearchPath",
            "Query",
            "Url",
            "File",
            "DirectoryPath",
            "Pattern",
            "unknown_key",
        ] {
            payloads.push(json!({"tool_name": "Bash", k: {sk: format!("run {tok}")}}));
        }
        payloads.push(json!({"tool_name": "Bash", k: format!("raw {tok}")}));
    }
    payloads.push(json!({"toolCall": {"name": tok, "id": "i"}}));
    payloads.push(json!({"toolCall": {"name": "n", "id": tok}}));
    payloads.push(json!({"toolCall": {"name": "n", "id": "i", "args": {"CommandLine": tok}}}));
    payloads
        .push(json!({"toolCall": {"name": "n", "id": "i", "args": {"other": {"deep": [tok]}}}}));
    for p in payloads {
        let Some(e) = parse_hook(&p.to_string()) else {
            continue;
        };
        let v = to_value(&e);
        assert!(!v.contains(probe), "{p} -> {v}");
        assert!(!e.tool.contains(probe) && !e.summary.contains(probe));
        assert!(!e.call_id.as_deref().unwrap_or("").contains(probe));
    }
}

#[test]
fn escaped_values_are_redacted_whole() {
    for text in [
        format!(r#"TOKEN="abc\"{S}""#),
        format!(r#"TOKEN='abc\'{S}'"#),
        format!(r#"TOKEN=abc\ {S}"#),
        format!(r#"{{"content":"password:\n  {S}"}}"#),
        format!(r#"{{"content":"api_key:\r\n\t{S}"}}"#),
        format!(r#"{{"content":"{{\"password\":\"x\\\"{S}\"}}"}}"#),
        format!("password:\n  {S}\nnext: 1"),
        format!("cat <<EOF\nTOKEN={S}\nEOF"),
    ] {
        let out = redact(&text);
        assert!(!out.contains(&S[6..]), "{text:?} -> {out:?}");
    }
}

#[test]
fn unknown_args_are_rendered_as_decoded_text_not_json() {
    let p = json!({"tool_name": "Write", "tool_input": {
        "file_path": "/a/b.yml",
        "content": format!("db:\n  password:\n    {S}\n  api_key:\n    {S}\nname: x"),
        "mode": 7
    }});
    let e = parse_hook(&p.to_string()).unwrap();
    assert!(!to_value(&e).contains(&S[6..]), "{}", e.summary);
    assert!(
        !e.summary.contains("\\n") && !e.summary.contains("\\\""),
        "{}",
        e.summary
    );
    let p = json!({"tool_name": "X", "tool_input": {"a": {"token": format!("q\"{S}")}, "n": 1}});
    let e = parse_hook(&p.to_string()).unwrap();
    assert!(!e.summary.contains(&S[6..]), "{}", e.summary);
    assert!(e.summary.contains("n=1"), "{}", e.summary);
}

fn pem() -> String {
    let b = ["-----BEGIN RSA PRIV", "ATE KEY-----"].concat();
    let e = ["-----END RSA PRIV", "ATE KEY-----"].concat();
    format!("{b}\nMIIEowIBAAKCAQEA9x8y7\nQWERTYbody123\n{e}")
}

fn assert_clean(v: &str) {
    for leak in ["MIIEow", "QWERTYbody", "BEGIN RSA"] {
        assert!(!v.contains(leak), "{leak} in {v}");
    }
}

#[test]
fn write_content_is_size_only_with_or_without_file_path() {
    for input in [
        json!({"content": pem()}),
        json!({"file_path": "/k.pem", "content": pem()}),
        json!({"file_path": "/k.pem", "new_string": pem(), "old_string": pem()}),
    ] {
        let p = json!({"tool_name": "Write", "tool_input": input});
        let e = parse_hook(&p.to_string()).unwrap();
        assert_clean(&to_value(&e));
    }
    let p = json!({"tool_name": "Write", "tool_input": {"content": "hello world"}});
    assert_eq!(
        parse_hook(&p.to_string()).unwrap().summary,
        "content=<11 bytes>"
    );
}

#[test]
fn free_text_keys_in_nested_edits_arrays_never_show_text() {
    let p = json!({"tool_name": "MultiEdit", "tool_input": {"file_path": "/a",
        "edits": [{"old_string": "plain old", "new_string": pem()},
                  {"oldString": "x", "newString": "visible?"}]}});
    let e = parse_hook(&p.to_string()).unwrap();
    assert_clean(&e.summary);
    assert!(
        !e.summary.contains("plain old") && !e.summary.contains("visible"),
        "{}",
        e.summary
    );
}

#[test]
fn long_values_show_length_only_and_short_args_are_unchanged() {
    let big = "A1".repeat(5000);
    let p = json!({"tool_name": "X", "tool_input": {"blob": big, "n": 1}});
    let e = parse_hook(&p.to_string()).unwrap();
    assert!(
        e.summary.contains("blob=<10000 bytes>") && e.summary.contains("n=1"),
        "{}",
        e.summary
    );
    assert!(!e.summary.contains("A1A1"));
    let p = json!({"tool_name": "Custom", "tool_input": {"foo": 1, "bar": "x"}});
    assert_eq!(parse_hook(&p.to_string()).unwrap().summary, "foo=1 bar=x");
}

#[test]
fn pem_blocks_are_masked_in_any_text() {
    let flat = pem().replace('\n', " ");
    let unterminated = pem().split("-----END").next().unwrap().to_string();
    for text in [
        pem(),
        flat,
        unterminated,
        format!("cat > k.pem <<EOF\n{}\nEOF\necho done", pem()),
        format!("a {} b {} c", pem(), pem()),
    ] {
        assert_clean(&redact(&text));
    }
    let out = redact(&format!("before {} after", pem()));
    assert!(
        out.starts_with("before ") && out.ends_with(" after"),
        "{out}"
    );
    let cmd = format!("cat > k.pem <<EOF\n{}\nEOF", pem());
    let p = json!({"tool_name": "Bash", "tool_input": {"command": cmd}});
    assert_clean(&to_value(&parse_hook(&p.to_string()).unwrap()));
}
