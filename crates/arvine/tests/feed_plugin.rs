use std::path::PathBuf;

use serde_json::Value;

const ALL_FILES: [&str; 4] = [
    ".claude-plugin/plugin.json",
    "hooks/hooks.json",
    "codex/hooks.json",
    "agy/hooks.json",
];

fn plugin_file(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../plugins/arvine-feed")
        .join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn json(rel: &str) -> Value {
    serde_json::from_str(&plugin_file(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn manifest_names_the_plugin() {
    let m = json(".claude-plugin/plugin.json");
    assert_eq!(m["name"], "arvine-feed");
    assert_eq!(m["version"], "0.1.0");
    assert!(m["description"].as_str().is_some_and(|d| !d.is_empty()));
}

#[test]
fn hooks_run_arvine_hook_for_both_events() {
    let h = json("hooks/hooks.json");
    for event in ["PreToolUse", "PostToolUse"] {
        let groups = h["hooks"][event]
            .as_array()
            .unwrap_or_else(|| panic!("{event} missing"));
        assert_eq!(groups.len(), 1, "{event}");
        assert_eq!(groups[0]["matcher"], "*", "{event}");
        let cmds = groups[0]["hooks"]
            .as_array()
            .unwrap_or_else(|| panic!("{event} hooks"));
        assert_eq!(cmds.len(), 1, "{event}");
        assert_eq!(cmds[0]["type"], "command", "{event}");
        assert_eq!(cmds[0]["command"], "arvine hook", "{event}");
    }
}

#[test]
fn plugin_files_hold_no_secret_looking_strings() {
    let needles = [
        "sk-ant-",
        "AIza",
        "ghp_",
        "gho_",
        "PRIVATE KEY",
        "Bearer ",
        "password",
    ];
    for rel in ALL_FILES {
        let text = plugin_file(rel);
        for n in needles {
            assert!(!text.contains(n), "{rel} contains {n}");
        }
    }
}

fn commands(groups: &Value, event: &str) -> Vec<(String, String)> {
    groups[event]
        .as_array()
        .unwrap_or_else(|| panic!("{event} missing"))
        .iter()
        .flat_map(|g| {
            let m = g["matcher"].as_str().unwrap_or("").to_string();
            g["hooks"]
                .as_array()
                .unwrap_or_else(|| panic!("{event} hooks"))
                .iter()
                .map(move |h| (m.clone(), h["command"].as_str().unwrap_or("").to_string()))
        })
        .collect()
}

#[test]
fn codex_template_runs_arvine_hook_for_both_events() {
    let h = json("codex/hooks.json");
    for event in ["PreToolUse", "PostToolUse"] {
        assert_eq!(
            commands(&h["hooks"], event),
            [("*".to_string(), "arvine hook".to_string())],
            "{event}"
        );
    }
}

#[test]
fn agy_template_runs_arvine_hook_json_for_both_events() {
    let h = json("agy/hooks.json");
    for event in ["PreToolUse", "PostToolUse"] {
        assert_eq!(
            commands(&h["arvine-feed"], event),
            [("*".to_string(), "arvine hook --json".to_string())],
            "{event}"
        );
    }
}

fn assert_mail_hooks(groups: &Value) {
    for event in ["UserPromptSubmit", "Stop"] {
        let gs = groups[event]
            .as_array()
            .unwrap_or_else(|| panic!("{event} missing"));
        assert_eq!(gs.len(), 1, "{event}");
        let cmds = gs[0]["hooks"]
            .as_array()
            .unwrap_or_else(|| panic!("{event} hooks"));
        assert_eq!(cmds.len(), 1, "{event}");
        assert_eq!(cmds[0]["type"], "command", "{event}");
        assert_eq!(cmds[0]["command"], "arvine hook --mail", "{event}");
    }
}

#[test]
fn claude_template_delivers_mail_on_prompt_and_stop() {
    assert_mail_hooks(&json("hooks/hooks.json")["hooks"]);
}

#[test]
fn codex_template_delivers_mail_on_prompt_and_stop() {
    assert_mail_hooks(&json("codex/hooks.json")["hooks"]);
}

#[test]
fn agy_template_has_no_mail_events() {
    let h = json("agy/hooks.json");
    for event in ["UserPromptSubmit", "Stop"] {
        assert!(h["arvine-feed"].get(event).is_none(), "{event}");
    }
}

fn assert_digest_hook(groups: &Value) {
    let gs = groups["SessionStart"]
        .as_array()
        .unwrap_or_else(|| panic!("SessionStart missing"));
    assert_eq!(gs.len(), 1);
    let cmds = gs[0]["hooks"]
        .as_array()
        .unwrap_or_else(|| panic!("SessionStart hooks"));
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0]["type"], "command");
    assert_eq!(cmds[0]["command"], "arvine hook --digest");
}

#[test]
fn claude_template_injects_digest_on_session_start() {
    assert_digest_hook(&json("hooks/hooks.json")["hooks"]);
}

#[test]
fn codex_template_injects_digest_on_session_start() {
    assert_digest_hook(&json("codex/hooks.json")["hooks"]);
}

#[test]
fn agy_template_has_no_session_start() {
    let h = json("agy/hooks.json");
    assert!(h["arvine-feed"].get("SessionStart").is_none());
}
