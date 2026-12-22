use arvine_feed::{entry_key, parse_hook, redact, to_value, Outcome};
use serde_json::{json, Value};

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn body(&mut self, len: usize) -> String {
        const A: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
        (0..len)
            .map(|_| A[(self.next() as usize) % A.len()] as char)
            .collect()
    }
}

fn shaped_secrets(r: &mut Lcg) -> Vec<String> {
    // Prefixes are split so this file does not trip the repo secret scanner.
    let ant = ["sk-", "ant-api03-"].concat();
    let sk = ["sk-", ""].concat();
    let gh = ["gh", "p_"].concat();
    let ai = ["AI", "za"].concat();
    vec![
        format!("{ant}{}", r.body(40)),
        format!("{sk}{}", r.body(32)),
        format!("{gh}{}", r.body(36)),
        format!("{ai}{}", r.body(35)),
        format!("eyJ{}.eyJ{}.{}", r.body(20), r.body(30), r.body(43)),
    ]
}

fn named_contexts() -> Vec<&'static str> {
    vec![
        "curl -H \"Authorization: Bearer {S}\" https://x.test/a",
        "curl -H 'x-api-key: {S}' https://x.test/a",
        "curl -H \"X-Api-Key: {S}\" https://x.test/a",
        "API_KEY={S} ./run.sh",
        "export GH_TOKEN={S} && git status",
        "MY_SECRET=\"{S}\" make",
        "curl 'https://x.test/v1?token={S}&a=1'",
        "curl https://x.test/v1?a=1&api_key={S}",
        "tool --token {S} run",
        "tool --api-key {S} run",
        "tool --password={S} run",
        "tool --password {S} run",
        "DB_PASSWD: {S}",
        "run --arg '{\"password\":\"{S}\",\"x\":1}'",
        "echo {\"auth\":{\"v\":\"{S}\"}}",
    ]
}

fn assert_clean(secret: &str, ctx: &str, command: &str) {
    let r = redact(command);
    assert!(!r.contains(secret), "redact leaked {secret} in {ctx}: {r}");
    for input in [
        json!({"command": command}),
        json!({"url": command}),
        json!({"unknown": {"nested": command}}),
        json!({"api_key": secret, "other": 1}),
    ] {
        let raw = json!({"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":input,"tool_response":{"stdout":"ok"}})
            .to_string();
        let ev = parse_hook(&raw).expect("event");
        assert!(!ev.summary.contains(secret), "summary leaked in {ctx}");
        assert!(!to_value(&ev).contains(secret), "value leaked in {ctx}");
    }
}

#[test]
fn secrets_of_every_shape_never_survive() {
    let mut r = Lcg(7);
    for round in 0..8 {
        let mut secrets = shaped_secrets(&mut r);
        secrets.push(r.body(24 + round));
        for s in &secrets {
            for ctx in named_contexts() {
                assert_clean(s, ctx, &ctx.replace("{S}", s));
            }
        }
        for s in shaped_secrets(&mut r) {
            for ctx in ["echo {S}", "cat f | grep {S}", "x={S}y"] {
                assert_clean(&s, ctx, &ctx.replace("{S}", &s));
            }
        }
    }
}

#[test]
fn credential_files_redact_the_whole_summary() {
    for cmd in [
        "cat ~/.codex/auth.json",
        "type C:\\Users\\a\\.claude\\.credentials.json",
        "head -c 10 /home/u/.CREDENTIALS.JSON",
    ] {
        assert_eq!(redact(cmd), "[redacted]");
    }
    let ev =
        parse_hook(r#"{"tool_name":"Read","tool_input":{"file_path":"/home/u/.codex/auth.json"}}"#)
            .expect("event");
    assert_eq!(ev.summary, "[redacted]");
}

#[test]
fn ordinary_text_is_left_alone_and_redact_is_idempotent() {
    for s in [
        "ls -la /tmp",
        "git log --oneline -n 5",
        "cargo test --workspace",
        "risk-assessment-2024.md",
        "https://example.test/path?page=2",
    ] {
        assert_eq!(redact(s), s);
    }
    let once = redact("API_KEY=abc123def456 run --token zzz999");
    assert!(once.contains("[redacted]"));
    assert_eq!(redact(&once), once);
}

#[test]
fn claude_post_and_pre_tool_use() {
    let post = r#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"ls -la"},"tool_response":{"stdout":"a","stderr":"","interrupted":false}}"#;
    let ev = parse_hook(post).unwrap();
    assert_eq!(
        (ev.tool.as_str(), ev.summary.as_str(), ev.outcome),
        ("Bash", "ls -la", Outcome::Ok)
    );
    assert!(ev.at_ms > 0);

    let pre = r#"{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"src/main.rs"}}"#;
    let ev = parse_hook(pre).unwrap();
    assert_eq!(
        (ev.tool.as_str(), ev.summary.as_str(), ev.outcome),
        ("Read", "src/main.rs", Outcome::Requested)
    );
}

#[test]
fn failure_signals_map_to_failed() {
    for resp in [
        json!({"is_error": true}),
        json!({"isError": true}),
        json!({"exit_code": 1}),
        json!({"exitCode": 127}),
        json!({"success": false}),
        json!({"error": "boom"}),
    ] {
        let raw = json!({"tool_name":"Bash","tool_input":{"command":"x"},"tool_response":resp})
            .to_string();
        assert_eq!(parse_hook(&raw).unwrap().outcome, Outcome::Failed, "{raw}");
    }
    for resp in [
        json!({"exit_code": 0}),
        json!("done"),
        json!({"stdout": ""}),
    ] {
        let raw = json!({"tool_name":"Bash","tool_input":{"command":"x"},"tool_response":resp})
            .to_string();
        assert_eq!(parse_hook(&raw).unwrap().outcome, Outcome::Ok, "{raw}");
    }
}

#[test]
fn codex_and_agy_style_variants() {
    let codex = r#"{"event":"PreToolUse","toolName":"shell","toolInput":{"cmd":"cargo test"}}"#;
    let ev = parse_hook(codex).unwrap();
    assert_eq!(
        (ev.tool.as_str(), ev.summary.as_str(), ev.outcome),
        ("shell", "cargo test", Outcome::Requested)
    );
    let agy = r#"{"name":"run_command","arguments":{"command":"npm i"},"result":{"exitCode":2}}"#;
    let ev = parse_hook(agy).unwrap();
    assert_eq!(
        (ev.tool.as_str(), ev.summary.as_str(), ev.outcome),
        ("run_command", "npm i", Outcome::Failed)
    );
    let bare = r#"{"tool_name":"Grep","input":{"pattern":"foo"}}"#;
    let ev = parse_hook(bare).unwrap();
    assert_eq!((ev.summary.as_str(), ev.outcome), ("foo", Outcome::Unknown));
}

#[test]
fn summary_falls_back_to_decoded_key_value_text() {
    let ev = parse_hook(r#"{"tool_name":"Custom","tool_input":{"foo":1,"bar":"x"}}"#).unwrap();
    assert_eq!(ev.summary, "foo=1 bar=x");
}

#[test]
fn bad_input_is_none() {
    for raw in [
        "",
        "not json",
        "{",
        "{}",
        "[]",
        "null",
        "42",
        r#"{"tool_input":{"command":"ls"}}"#,
        r#"{"tool_name":""}"#,
    ] {
        assert!(parse_hook(raw).is_none(), "{raw}");
    }
}

#[test]
fn summary_is_bounded_single_line_and_char_safe() {
    let big = "a".repeat(1_000_000);
    let raw = json!({"tool_name":"Bash","tool_input":{"command":big}}).to_string();
    let ev = parse_hook(&raw).unwrap();
    assert!(ev.summary.len() <= 200);
    assert!(to_value(&ev).len() <= 4096);

    let ev =
        parse_hook(r#"{"tool_name":"Bash","tool_input":{"command":"a\n\nb\t c\r\nd"}}"#).unwrap();
    assert_eq!(ev.summary, "a b c d");

    for unit in ["é", "日", "😀"] {
        let raw = json!({"tool_name":"Bash","tool_input":{"command":unit.repeat(500)}}).to_string();
        let ev = parse_hook(&raw).unwrap();
        assert!(!ev.summary.is_empty() && ev.summary.len() <= 200);
        assert!(ev.summary.chars().all(|c| unit.starts_with(c)));
    }
    let long_tool =
        json!({"tool_name":"T".repeat(10_000),"tool_input":{"command":"x"}}).to_string();
    assert!(to_value(&parse_hook(&long_tool).unwrap()).len() <= 4096);
}

#[test]
fn value_is_compact_json_and_key_is_padded() {
    let ev = parse_hook(r#"{"tool_name":"Bash","tool_input":{"command":"ls"},"tool_response":{}}"#)
        .unwrap();
    let v: Value = serde_json::from_str(&to_value(&ev)).unwrap();
    assert_eq!(v["tool"], "Bash");
    assert_eq!(v["summary"], "ls");
    assert_eq!(v["outcome"], "ok");
    assert!(v["at_ms"].is_u64());
    assert_eq!(entry_key("3", 7), "feed/3/0000000007");
    assert!(entry_key("3", 1) < entry_key("3", 2));
}

fn id_of(payload: Value) -> Option<String> {
    parse_hook(&payload.to_string()).and_then(|e| e.call_id)
}

#[test]
fn call_id_is_read_from_every_known_key() {
    for key in [
        "tool_use_id",
        "toolUseId",
        "call_id",
        "callId",
        "tool_call_id",
        "toolCallId",
        "id",
    ] {
        let got = id_of(json!({"tool_name": "Bash", key: "abc_1"}));
        assert_eq!(got.as_deref(), Some("abc_1"), "{key}");
    }
}

#[test]
fn call_id_accepts_numbers_and_ignores_other_types() {
    assert_eq!(
        id_of(json!({"tool_name": "Bash", "call_id": 42})).as_deref(),
        Some("42")
    );
    for bad in [
        json!(null),
        json!(true),
        json!([1]),
        json!({"a": 1}),
        json!(""),
    ] {
        assert_eq!(
            id_of(json!({"tool_name": "Bash", "tool_use_id": bad})),
            None
        );
    }
    assert_eq!(id_of(json!({"tool_name": "Bash"})), None);
}

#[test]
fn call_id_is_cut_to_128_bytes_on_a_char_boundary() {
    let long = "é".repeat(200);
    let id = id_of(json!({"tool_name": "Bash", "tool_use_id": long})).unwrap();
    assert!(id.len() <= 128 && !id.is_empty());
    assert!(long.starts_with(&id));
}

#[test]
fn id_is_in_the_value_only_when_present() {
    let with = parse_hook(r#"{"tool_name":"Bash","tool_use_id":"t1"}"#).unwrap();
    let v: Value = serde_json::from_str(&to_value(&with)).unwrap();
    assert_eq!(v["id"], "t1");
    let without = parse_hook(r#"{"tool_name":"Bash"}"#).unwrap();
    let v: Value = serde_json::from_str(&to_value(&without)).unwrap();
    assert!(v.get("id").is_none());
}

const CODEX_PRE: &str = r#"{"session_id":"01a2","turn_id":"01a2-b","transcript_path":"C:\\x\\rollout.jsonl","cwd":"C:\\x","hook_event_name":"PreToolUse","model":"gpt-6.3-astra","permission_mode":"bypassPermissions","tool_name":"Bash","tool_input":{"command":"echo arvine-probe"},"tool_use_id":"exec-d10e2935-b44d-43e8-9e1d-77f3a5f8ffe9"}"#;
const AGY_PRE: &str = r#"{"conversationId":"73e2","cwd":"C:\\x","hookEventName":"PreToolUse","modelName":"gemini-4-neon-high","rootConversationId":"73e2","stepIdx":2,"toolCall":{"args":{"CommandLine":"echo arvine-probe","WaitMsBeforeAsync":5000,"toolSummary":"Echo arvine-probe"},"id":"call_12698742865729411551","name":"run_command"}}"#;
const AGY_POST: &str = r#"{"conversationId":"73e2","cwd":"C:\\x","hookEventName":"PostToolUse","modelName":"gemini-4-neon-high","rootConversationId":"73e2","stepIdx":2,"toolCall":{"args":{"CommandLine":"echo arvine-probe","WaitMsBeforeAsync":5000,"toolSummary":"Echo arvine-probe"},"id":"call_12698742865729411551","name":"run_command"},"error":"","result":"Command exited with code 0.\n\nCommand output:\n...arvine-probe\r\n"}"#;

#[test]
fn real_codex_pre_payload() {
    let e = parse_hook(CODEX_PRE).unwrap();
    assert_eq!(e.tool, "Bash");
    assert_eq!(e.summary, "echo arvine-probe");
    assert_eq!(e.outcome, Outcome::Requested);
    assert_eq!(
        e.call_id.as_deref(),
        Some("exec-d10e2935-b44d-43e8-9e1d-77f3a5f8ffe9")
    );
}

#[test]
fn codex_post_with_string_and_object_responses_is_ok() {
    for resp in [json!("done: exit 0"), json!({"output": "x"}), json!([1, 2])] {
        let v = json!({"hook_event_name":"PostToolUse","tool_name":"Bash",
            "tool_input":{"command":"ls"},"tool_use_id":"t","tool_response":resp});
        let e = parse_hook(&v.to_string()).unwrap();
        assert_eq!(e.outcome, Outcome::Ok);
        assert!(!to_value(&e).contains("done: exit"));
    }
}

#[test]
fn real_agy_pre_payload() {
    let e = parse_hook(AGY_PRE).unwrap();
    assert_eq!(e.tool, "run_command");
    assert_eq!(e.summary, "echo arvine-probe");
    assert_eq!(e.outcome, Outcome::Requested);
    assert_eq!(e.call_id.as_deref(), Some("call_12698742865729411551"));
}

#[test]
fn real_agy_post_payload_is_ok_and_never_copies_result_text() {
    let e = parse_hook(AGY_POST).unwrap();
    assert_eq!(e.tool, "run_command");
    assert_eq!(e.outcome, Outcome::Ok);
    assert_eq!(e.call_id.as_deref(), Some("call_12698742865729411551"));
    assert!(!to_value(&e).contains("Command output"));
}

#[test]
fn agy_failure_is_a_non_empty_error_string() {
    let mut v: Value = serde_json::from_str(AGY_POST).unwrap();
    v["error"] = json!("exit status 1");
    assert_eq!(parse_hook(&v.to_string()).unwrap().outcome, Outcome::Failed);
    v.as_object_mut().unwrap().remove("error");
    assert_eq!(parse_hook(&v.to_string()).unwrap().outcome, Outcome::Ok);
}

#[test]
fn agy_secret_in_command_line_is_redacted() {
    let key = ["sk-", "ant-api03-", "abcdefghijklmnop1234"].concat();
    let mut v: Value = serde_json::from_str(AGY_PRE).unwrap();
    v["toolCall"]["args"]["CommandLine"] =
        json!(format!("curl -H 'x-api-key: {key}' https://e.test"));
    let e = parse_hook(&v.to_string()).unwrap();
    assert!(!to_value(&e).contains("abcdefghijklmnop"), "{}", e.summary);
}

#[test]
fn agy_other_arg_names_summarize_and_generic_fallback_drops_noise() {
    for (k, want) in [
        ("TargetFile", "/a/b.rs"),
        ("AbsolutePath", "/a/c.rs"),
        ("SearchPath", "/s"),
        ("Query", "needle"),
        ("Url", "https://e.test"),
        ("File", "f.txt"),
        ("DirectoryPath", "/d"),
        ("Pattern", "*.rs"),
    ] {
        let v =
            json!({"hookEventName":"PreToolUse","toolCall":{"name":"t","id":"i","args":{k: want}}});
        assert_eq!(parse_hook(&v.to_string()).unwrap().summary, want, "{k}");
    }
    let v = json!({"hookEventName":"PreToolUse","toolCall":{"name":"t","id":"i",
        "args":{"Zed":"z","toolSummary":"NOISE","WaitMsBeforeAsync":5000}}});
    let s = parse_hook(&v.to_string()).unwrap().summary;
    assert!(
        s.contains("Zed") && !s.contains("NOISE") && !s.contains("5000"),
        "{s}"
    );
}

#[test]
fn malformed_tool_call_never_panics() {
    for tc in [
        json!([1]),
        json!(null),
        json!("x"),
        json!(5),
        json!({}),
        json!({"id":"i"}),
        json!({"name":5}),
    ] {
        let v = json!({"hookEventName":"PreToolUse","toolCall":tc});
        assert!(parse_hook(&v.to_string()).is_none(), "{tc}");
    }
    let v = json!({"hookEventName":"PreToolUse","tool_name":"Bash","toolCall":[1]});
    assert_eq!(parse_hook(&v.to_string()).unwrap().tool, "Bash");
}

#[test]
fn claude_outcomes_are_unchanged() {
    let pre =
        json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"ls"}});
    assert_eq!(
        parse_hook(&pre.to_string()).unwrap().outcome,
        Outcome::Requested
    );
    let bad = json!({"hook_event_name":"PostToolUse","tool_name":"Bash","tool_response":{"is_error":true}});
    assert_eq!(
        parse_hook(&bad.to_string()).unwrap().outcome,
        Outcome::Failed
    );
    let none = json!({"hook_event_name":"PostToolUse","tool_name":"Bash"});
    assert_eq!(
        parse_hook(&none.to_string()).unwrap().outcome,
        Outcome::Unknown
    );
}

#[test]
fn mcp_board_tool_topic_is_shown_not_masked() {
    let sum = |input: Value| {
        let raw = json!({"hook_event_name":"PostToolUse","tool_name":"mcp__arvine__board_set","tool_input":input,"tool_response":{}})
            .to_string();
        parse_hook(&raw).expect("event").summary
    };
    let ok = sum(json!({"topic":"live-test","text":"written by claude"}));
    assert!(ok.contains("topic=live-test"), "{ok}");
    assert!(!ok.contains("[redacted]"), "{ok}");
    let masked = sum(json!({"key":"live-test","text":"x"}));
    assert!(masked.contains("key=[redacted]"), "{masked}");
}
