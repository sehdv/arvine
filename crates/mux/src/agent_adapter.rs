//! Read-only discovery of agent CLI sessions stored under the user's home directory.
//! Every function here does blocking file IO; call it off the UI thread.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::barn::{cap_utf8, flatten_line};

/// Newest sessions kept per adapter.
const MAX_SESSIONS: usize = 200;
/// Directory entries visited per scan.
const MAX_ENTRIES: usize = 20_000;
/// Bytes read per file while listing sessions.
const HEAD_BYTES: u64 = 256 * 1024;
/// Bytes read per file while totalling tokens.
// shortcut: longer logs are undercounted; stream incrementally if that matters.
const TOTAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TITLE_BYTES: usize = 160;
const MAX_ID_BYTES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentKind {
    Claude,
    Codex,
    Antigravity,
    OpenCode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSession {
    pub agent: AgentKind,
    /// Always passes the resume charset check.
    pub id: String,
    /// `None` when the CLI does not record it.
    pub cwd: Option<PathBuf>,
    /// Title or first prompt, one line, truncated. May be empty.
    pub title: String,
    pub updated: SystemTime,
    /// Transcript (or session record) file.
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenTotals {
    /// Uncached input, including cache writes.
    pub input: u64,
    /// Input served from cache.
    pub cached: u64,
    pub output: u64,
}

pub trait AgentAdapter: Send + Sync {
    fn kind(&self) -> AgentKind;

    /// Sessions under `home`, newest first. Missing or unreadable data yields nothing.
    fn sessions(&self, home: &Path) -> Vec<AgentSession>;

    /// Token totals, read on demand. `None` when the log records none.
    fn token_totals(&self, home: &Path, session: &AgentSession) -> Option<TokenTotals>;

    /// The command and its leading arguments, ahead of the session id.
    fn resume_prefix(&self) -> &'static [&'static str];

    /// Argv that resumes session `id`; `None` for an id outside the safe charset.
    fn resume_argv(&self, id: &str) -> Option<Vec<String>> {
        valid_id(id).then(|| {
            let prefix = self.resume_prefix().iter();
            prefix.copied().chain([id]).map(String::from).collect()
        })
    }
}

pub fn adapter(kind: AgentKind) -> &'static dyn AgentAdapter {
    match kind {
        AgentKind::Claude => &ClaudeAdapter,
        AgentKind::Codex => &CodexAdapter,
        AgentKind::Antigravity => &AgyAdapter,
        AgentKind::OpenCode => &OpenCodeAdapter,
    }
}

/// Every adapter's sessions, newest first.
pub fn discover_sessions(home: &Path) -> Vec<AgentSession> {
    use AgentKind::*;
    let mut all: Vec<_> = [Claude, Codex, Antigravity, OpenCode]
        .into_iter()
        .flat_map(|kind| adapter(kind).sessions(home))
        .collect();
    all.sort_by_key(|s| std::cmp::Reverse(s.updated));
    all
}

/// ASCII alphanumerics, `-` and `_`, not starting with punctuation (no option injection).
fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID_BYTES
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Files `depth` directory levels below `root` accepted by `keep`. Symlinks are skipped.
fn walk(root: &Path, depth: usize, keep: impl Fn(&str) -> bool) -> Vec<(SystemTime, PathBuf)> {
    let mut found = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), depth)];
    let mut budget = MAX_ENTRIES;
    while let Some((dir, depth)) = dirs.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if budget == 0 {
                return found;
            }
            budget -= 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && depth > 0 {
                dirs.push((entry.path(), depth - 1));
            } else if kind.is_file() && depth == 0 && keep(&entry.file_name().to_string_lossy()) {
                if let Ok(updated) = entry.metadata().and_then(|m| m.modified()) {
                    found.push((updated, entry.path()));
                }
            }
        }
    }
    found
}

/// Turns the newest files into sessions; `read` returns `(id, cwd, title)`.
fn collect(
    agent: AgentKind,
    mut files: Vec<(SystemTime, PathBuf)>,
    read: impl Fn(&Path) -> Option<(String, Option<PathBuf>, String)>,
) -> Vec<AgentSession> {
    files.sort_by(|a, b| b.cmp(a));
    files
        .into_iter()
        .filter_map(|(updated, path)| {
            let (id, cwd, title) = read(&path)?;
            valid_id(&id).then(|| AgentSession {
                agent,
                id,
                cwd,
                title: cap_utf8(flatten_line(title.trim()), MAX_TITLE_BYTES),
                updated,
                path,
            })
        })
        .take(MAX_SESSIONS)
        .collect()
}

/// JSON values of the lines within the first `limit` bytes; bad or cut lines are skipped.
fn json_lines(path: &Path, limit: u64) -> impl Iterator<Item = Value> {
    File::open(path)
        .ok()
        .into_iter()
        .flat_map(move |file| BufReader::new(file.take(limit)).split(b'\n'))
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_slice(&line).ok())
}

fn json_file(path: &Path) -> Option<Value> {
    let mut bytes = Vec::new();
    let file = File::open(path).ok()?;
    file.take(HEAD_BYTES).read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn count(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

fn sum(items: impl Iterator<Item = TokenTotals>) -> Option<TokenTotals> {
    items.reduce(|a, b| TokenTotals {
        input: a.input.saturating_add(b.input),
        cached: a.cached.saturating_add(b.cached),
        output: a.output.saturating_add(b.output),
    })
}

fn file_stem(path: &Path) -> Option<String> {
    Some(path.file_stem()?.to_str()?.to_string())
}

/// `~/.claude/projects/<project>/<id>.jsonl`
pub struct ClaudeAdapter;

/// Text of a typed prompt; `None` for tool results and injected `<...>` wrappers.
fn claude_prompt(line: &Value) -> Option<&str> {
    if line["type"] != "user" || line["isMeta"] == true || line["isSidechain"] == true {
        return None;
    }
    let content = &line["message"]["content"];
    let text = content.as_str().or_else(|| {
        let blocks = content.as_array()?;
        blocks.iter().find_map(|b| b["text"].as_str())
    })?;
    (!text.trim_start().starts_with('<')).then_some(text)
}

impl AgentAdapter for ClaudeAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }

    fn sessions(&self, home: &Path) -> Vec<AgentSession> {
        let files = walk(&home.join(".claude/projects"), 1, |n| n.ends_with(".jsonl"));
        collect(self.kind(), files, |path| {
            let (mut cwd, mut title, mut prompt) = (None, None, None);
            for line in json_lines(path, HEAD_BYTES) {
                cwd = cwd.or_else(|| line["cwd"].as_str().map(PathBuf::from));
                title = title.or_else(|| line["aiTitle"].as_str().map(String::from));
                prompt = prompt.or_else(|| claude_prompt(&line).map(String::from));
                if cwd.is_some() && title.is_some() {
                    break;
                }
            }
            // Files holding only bookkeeping records have no cwd and cannot be resumed.
            cwd.as_ref()?;
            Some((file_stem(path)?, cwd, title.or(prompt).unwrap_or_default()))
        })
    }

    fn token_totals(&self, _home: &Path, session: &AgentSession) -> Option<TokenTotals> {
        // One reply spans several lines repeating its usage; the last one per id wins.
        let mut replies = HashMap::new();
        for line in json_lines(&session.path, TOTAL_BYTES) {
            let usage = &line["message"]["usage"];
            if let (Some(id), true) = (line["message"]["id"].as_str(), usage.is_object()) {
                let totals = TokenTotals {
                    input: count(usage, "input_tokens")
                        .saturating_add(count(usage, "cache_creation_input_tokens")),
                    cached: count(usage, "cache_read_input_tokens"),
                    output: count(usage, "output_tokens"),
                };
                replies.insert(id.to_string(), totals);
            }
        }
        sum(replies.into_values())
    }

    fn resume_prefix(&self) -> &'static [&'static str] {
        &["claude", "--resume"]
    }
}

/// `~/.codex/sessions/<year>/<month>/<day>/rollout-*.jsonl`
pub struct CodexAdapter;

impl AgentAdapter for CodexAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::Codex
    }

    fn sessions(&self, home: &Path) -> Vec<AgentSession> {
        let files = walk(&home.join(".codex/sessions"), 3, |n| n.ends_with(".jsonl"));
        collect(self.kind(), files, |path| {
            let mut lines = json_lines(path, HEAD_BYTES);
            let meta = lines.find(|l| l["type"] == "session_meta")?;
            let id = meta["payload"]["id"].as_str()?.to_string();
            let cwd = meta["payload"]["cwd"].as_str().map(PathBuf::from);
            let prompt = lines
                .find(|l| l["payload"]["type"] == "user_message")
                .and_then(|l| l["payload"]["message"].as_str().map(String::from));
            Some((id, cwd, prompt.unwrap_or_default()))
        })
    }

    fn token_totals(&self, _home: &Path, session: &AgentSession) -> Option<TokenTotals> {
        // Each token_count event carries the running total.
        let last = json_lines(&session.path, TOTAL_BYTES)
            .filter(|l| l["payload"]["type"] == "token_count")
            .filter(|l| l["payload"]["info"]["total_token_usage"].is_object())
            .last()?;
        let usage = &last["payload"]["info"]["total_token_usage"];
        let cached = count(usage, "cached_input_tokens");
        Some(TokenTotals {
            input: count(usage, "input_tokens").saturating_sub(cached),
            cached,
            output: count(usage, "output_tokens"),
        })
    }

    fn resume_prefix(&self) -> &'static [&'static str] {
        &["codex", "resume"]
    }
}

/// Antigravity CLI: `~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl`.
/// The working directory is only recorded for the latest conversation of each workspace.
pub struct AgyAdapter;

impl AgentAdapter for AgyAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::Antigravity
    }

    fn sessions(&self, home: &Path) -> Vec<AgentSession> {
        let root = home.join(".gemini/antigravity-cli");
        // `{ "<workspace path>": "<conversation id>" }`
        let latest = json_file(&root.join("cache/last_conversations.json"));
        let brain = root.join("brain");
        // <id>/.system_generated/logs/transcript.jsonl
        let files = walk(&brain, 3, |n| n == "transcript.jsonl");
        collect(self.kind(), files, |path| {
            let id = path.ancestors().nth(3)?.file_name()?.to_str()?.to_string();
            let cwd = latest
                .as_ref()
                .and_then(Value::as_object)
                .and_then(|map| map.iter().find(|(_, v)| v.as_str() == Some(&id)))
                .map(|(workspace, _)| PathBuf::from(workspace));
            let prompt = json_lines(path, HEAD_BYTES)
                .find(|l| l["type"] == "USER_INPUT")
                .and_then(|l| l["content"].as_str().map(String::from))
                .unwrap_or_default();
            let request = prompt
                .split_once("<USER_REQUEST>")
                .map_or(prompt.as_str(), |(_, rest)| {
                    rest.split("</USER_REQUEST>").next().unwrap_or(rest)
                });
            Some((id, cwd, request.to_string()))
        })
    }

    fn token_totals(&self, _home: &Path, session: &AgentSession) -> Option<TokenTotals> {
        sum(json_lines(&session.path, TOTAL_BYTES)
            .filter(|l| l["output_tokens"].is_u64())
            .map(|l| TokenTotals {
                input: count(&l, "input_tokens"),
                cached: count(&l, "cache_read_tokens"),
                output: count(&l, "output_tokens"),
            }))
    }

    fn resume_prefix(&self) -> &'static [&'static str] {
        &["agy", "--conversation"]
    }
}

/// `~/.local/share/opencode/storage/session/<project>/<id>.json`, with messages in
/// `storage/message/<id>/`.
// shortcut: the JSON layout only; installs that moved to SQLite list nothing.
pub struct OpenCodeAdapter;

impl AgentAdapter for OpenCodeAdapter {
    fn kind(&self) -> AgentKind {
        AgentKind::OpenCode
    }

    fn sessions(&self, home: &Path) -> Vec<AgentSession> {
        let root = home.join(".local/share/opencode/storage/session");
        let files = walk(&root, 1, |n| n.ends_with(".json"));
        collect(self.kind(), files, |path| {
            let info = json_file(path)?;
            Some((
                info["id"].as_str()?.to_string(),
                info["directory"].as_str().map(PathBuf::from),
                info["title"].as_str().unwrap_or_default().to_string(),
            ))
        })
    }

    fn token_totals(&self, home: &Path, session: &AgentSession) -> Option<TokenTotals> {
        if !valid_id(&session.id) {
            return None;
        }
        let root = home.join(".local/share/opencode/storage/message");
        let messages = walk(&root.join(&session.id), 0, |n| n.ends_with(".json"));
        sum(messages.into_iter().filter_map(|(_, path)| {
            let message = json_file(&path)?;
            let tokens = &message["tokens"];
            tokens.is_object().then(|| TokenTotals {
                input: count(tokens, "input").saturating_add(count(&tokens["cache"], "write")),
                cached: count(&tokens["cache"], "read"),
                output: count(tokens, "output").saturating_add(count(tokens, "reasoning")),
            })
        }))
    }

    fn resume_prefix(&self) -> &'static [&'static str] {
        &["opencode", "--session"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{Duration, UNIX_EPOCH};
    use tempfile::TempDir;

    fn put(home: &Path, rel: &str, lines: &[Value], secs: u64) {
        let path = home.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        fs::write(&path, text.join("\n")).unwrap();
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    fn only(home: &Path, kind: AgentKind) -> (AgentSession, Option<TokenTotals>) {
        let mut found = adapter(kind).sessions(home);
        assert_eq!(found.len(), 1, "{found:?}");
        let session = found.remove(0);
        let totals = adapter(kind).token_totals(home, &session);
        (session, totals)
    }

    fn totals(input: u64, cached: u64, output: u64) -> Option<TokenTotals> {
        Some(TokenTotals {
            input,
            cached,
            output,
        })
    }

    fn check(s: &AgentSession, id: &str, cwd: &str, title: &str) {
        assert_eq!(
            (s.id.as_str(), s.cwd.as_deref(), s.title.as_str()),
            (id, Some(Path::new(cwd)), title)
        );
    }

    fn claude_user(content: Value) -> Value {
        json!({"type": "user", "cwd": "/work/a", "message": {"content": content}})
    }

    #[test]
    fn claude_session_and_deduplicated_totals() {
        let home = TempDir::new().unwrap();
        let reply = |id: &str, out: u64| {
            json!({"type": "assistant", "message": {"id": id, "usage": {
                "input_tokens": 1, "cache_creation_input_tokens": 2,
                "cache_read_input_tokens": 3, "output_tokens": out}}})
        };
        let lines = [
            claude_user(json!("<command-name>x</command-name>")),
            claude_user(json!([{"type": "text", "text": "fix\nthe bug"}])),
            reply("m1", 1),
            reply("m1", 5),
            reply("m2", 7),
        ];
        put(home.path(), ".claude/projects/p/abc-1.jsonl", &lines, 10);
        put(
            home.path(),
            ".claude/projects/p/empty.jsonl",
            &[json!({"type": "mode"})],
            11,
        );
        put(
            home.path(),
            ".claude/projects/p/abc-1/subagents/agent-x.jsonl",
            &lines,
            12,
        );

        let (session, sum) = only(home.path(), AgentKind::Claude);
        check(&session, "abc-1", "/work/a", "fix the bug");
        assert_eq!(session.updated, UNIX_EPOCH + Duration::from_secs(10));
        assert_eq!(sum, totals(6, 6, 12));
    }

    #[test]
    fn claude_generated_title_wins_over_prompt() {
        let home = TempDir::new().unwrap();
        let lines = [
            claude_user(json!("hello")),
            json!({"type": "ai-title", "aiTitle": "Greeting"}),
        ];
        put(home.path(), ".claude/projects/p/a.jsonl", &lines, 1);
        let (session, sum) = only(home.path(), AgentKind::Claude);
        assert_eq!((session.title.as_str(), sum), ("Greeting", None));
    }

    #[test]
    fn codex_session_and_running_total() {
        let home = TempDir::new().unwrap();
        let count = |n: u64| {
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": {
                "total_token_usage": {"input_tokens": n, "cached_input_tokens": 4,
                    "output_tokens": 2}}}})
        };
        let lines = [
            json!({"type": "session_meta", "payload": {"id": "cx-1", "cwd": "/work/b"}}),
            json!({"type": "event_msg", "payload": {"type": "user_message", "message": "hi"}}),
            count(10),
            count(30),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": null}}),
        ];
        put(
            home.path(),
            ".codex/sessions/2026/01/02/rollout-x.jsonl",
            &lines,
            1,
        );
        let (session, sum) = only(home.path(), AgentKind::Codex);
        check(&session, "cx-1", "/work/b", "hi");
        assert_eq!(sum, totals(26, 4, 2));
    }

    #[test]
    fn agy_session_with_and_without_known_cwd() {
        let home = TempDir::new().unwrap();
        let root = ".gemini/antigravity-cli";
        let lines = [
            json!({"type": "USER_INPUT",
                "content": "<USER_REQUEST>\ndo it\n</USER_REQUEST>\n<EXTRA>x</EXTRA>"}),
            json!({"type": "PLANNER_RESPONSE", "input_tokens": 5,
                "cache_read_tokens": 6, "output_tokens": 7}),
            json!({"type": "PLANNER_RESPONSE", "input_tokens": 1, "output_tokens": 1}),
        ];
        for (id, secs) in [("c-1", 2), ("c-2", 1)] {
            let rel = format!("{root}/brain/{id}/.system_generated/logs/transcript.jsonl");
            put(home.path(), &rel, &lines, secs);
        }
        let map = json!({"/work/c": "c-1"});
        put(
            home.path(),
            &format!("{root}/cache/last_conversations.json"),
            &[map],
            1,
        );

        let found = AgyAdapter.sessions(home.path());
        check(&found[0], "c-1", "/work/c", "do it");
        assert_eq!((found[1].id.as_str(), &found[1].cwd), ("c-2", &None));
        assert_eq!(
            AgyAdapter.token_totals(home.path(), &found[0]),
            totals(6, 6, 8)
        );
    }

    #[test]
    fn opencode_session_and_message_totals() {
        let home = TempDir::new().unwrap();
        let root = ".local/share/opencode/storage";
        let info = json!({"id": "ses_1", "directory": "/work/d", "title": "Add tests"});
        put(
            home.path(),
            &format!("{root}/session/proj/ses_1.json"),
            &[info],
            1,
        );
        let message = json!({"tokens": {"input": 1, "output": 2, "reasoning": 3,
            "cache": {"read": 4, "write": 5}}});
        for name in ["msg_1", "msg_2"] {
            let rel = format!("{root}/message/ses_1/{name}.json");
            put(home.path(), &rel, std::slice::from_ref(&message), 1);
        }
        let (session, sum) = only(home.path(), AgentKind::OpenCode);
        check(&session, "ses_1", "/work/d", "Add tests");
        assert_eq!(sum, totals(12, 8, 10));
    }

    #[test]
    fn resume_argv_per_agent_rejects_unsafe_ids() {
        let argv = |kind| adapter(kind).resume_argv("a-1_B").unwrap().join(" ");
        assert_eq!(argv(AgentKind::Claude), "claude --resume a-1_B");
        assert_eq!(argv(AgentKind::Codex), "codex resume a-1_B");
        assert_eq!(argv(AgentKind::Antigravity), "agy --conversation a-1_B");
        assert_eq!(argv(AgentKind::OpenCode), "opencode --session a-1_B");
        let long = "a".repeat(MAX_ID_BYTES + 1);
        for bad in [
            "", "-x", "_x", "a b", "a;rm", "a&b", "../a", "a\n", "é", &long,
        ] {
            assert_eq!(ClaudeAdapter.resume_argv(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn discovery_sorts_across_adapters() {
        let home = TempDir::new().unwrap();
        let older = [claude_user(json!("a"))];
        let newer = [json!({"type": "session_meta", "payload": {"id": "cx"}})];
        put(home.path(), ".claude/projects/p/cl.jsonl", &older, 1);
        put(home.path(), ".codex/sessions/1/1/1/a.jsonl", &newer, 2);
        let found = discover_sessions(home.path());
        let ids: Vec<_> = found.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["cx", "cl"]);
    }

    #[test]
    fn discovery_is_newest_first_bounded_and_tolerant() {
        let home = TempDir::new().unwrap();
        assert_eq!(discover_sessions(home.path()), []);
        let long = "é".repeat(MAX_TITLE_BYTES);
        for i in 0..=MAX_SESSIONS as u64 {
            let rel = format!(".claude/projects/p/s{i}.jsonl");
            put(home.path(), &rel, &[claude_user(json!(long))], 100 + i);
        }
        let meta = |id| [json!({"type": "session_meta", "payload": {"id": id}})];
        put(
            home.path(),
            ".codex/sessions/1/1/1/a.jsonl",
            &meta("new"),
            9000,
        );
        put(
            home.path(),
            ".codex/sessions/1/1/1/b.jsonl",
            &meta("x;y"),
            9001,
        );
        fs::write(
            home.path().join(".codex/sessions/1/1/1/c.jsonl"),
            b"\xff{not json",
        )
        .unwrap();

        let all = discover_sessions(home.path());
        assert_eq!(all.len(), MAX_SESSIONS + 1);
        assert_eq!((all[0].id.as_str(), all[1].id.as_str()), ("new", "s200"));
        assert!(all.iter().all(|s| s.title.len() <= MAX_TITLE_BYTES));
        assert!(all.iter().all(|s| s.id != "s0"));
    }
}
