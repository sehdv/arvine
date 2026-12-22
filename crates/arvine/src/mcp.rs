//! `arvine mcp`: a stdio MCP server exposing the mailbox, whiteboard and pane tail as tools.
//! Identity comes from ARVINE_WORKSPACE/ARVINE_PANE (the existing CLI resolution); stdout carries
//! only JSON-RPC lines.

use std::path::Path;
use std::time::Duration;

use arvine_mux::ipc::{AgentRun, AgentSend, IpcClient, IpcCommand, IpcResponse};
use arvine_mux::mailbox::MailRecipient;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt};

use crate::board_cli::BoardCommand;
use crate::cli::{resolve_ws, run_ipc_command, Command};
use arvine_mux::workspace::{AgentLimits, SplitAxis};

pub const TOOLS: [&str; 8] = [
    "mail_send",
    "mail_inbox",
    "mail_ack",
    "board_set",
    "board_reply",
    "board_list",
    "board_digest",
    "pane_tail",
];

pub const READ_TOOLS: [&str; 2] = ["ws_list", "pane_list"];
pub const LAYOUT_TOOLS: [&str; 5] = [
    "ws_new",
    "pane_split",
    "pane_focus",
    "ws_rename",
    "pane_close",
];

pub const LAUNCH_TOOLS: [&str; 2] = ["pane_run", "pane_send"];

/// Tool level chosen at registration; each level includes the ones before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Tier {
    #[default]
    Base,
    Read,
    Layout,
    Launch,
}

impl Tier {
    pub fn parse(s: &str) -> Result<Tier, String> {
        match s {
            "base" => Ok(Tier::Base),
            "read" => Ok(Tier::Read),
            "layout" => Ok(Tier::Layout),
            "launch" | "all" => Ok(Tier::Launch),
            _ => Err(format!(
                "unknown tier '{s}': use base, read, layout, launch or all"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOptions {
    pub tools: Tier,
    pub max_panes: usize,
    pub max_depth: usize,
    /// Programs pane_run may start; without any, pane_run and pane_send are not offered.
    pub allow: Vec<AllowEntry>,
}

impl Default for McpOptions {
    fn default() -> Self {
        McpOptions {
            tools: Tier::default(),
            max_panes: AgentLimits::DEFAULT.max_panes,
            max_depth: AgentLimits::DEFAULT.max_depth,
            allow: Vec::new(),
        }
    }
}

const MCP_USAGE: &str = "usage: arvine mcp [--tools base|read|layout|launch|all] [--max-panes N] [--max-depth N] [--allow '<program> [fixed args] [{prompt}]']...";

const PROMPT_SLOT: &str = "{prompt}";
const PROMPT_MAX: usize = 8192;
const SHOWN_PROMPT: usize = 80;
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(90);

/// One allowlisted program: fixed words, with at most one whole-word `{prompt}` slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowEntry {
    pub text: String,
    pub words: Vec<String>,
}

impl AllowEntry {
    pub fn name(&self) -> &str {
        &self.words[0]
    }
    pub fn has_prompt(&self) -> bool {
        self.words.iter().any(|w| w == PROMPT_SLOT)
    }
}

/// Shell-style words: single or double quotes group, no escapes, no expansion.
/// shortcut: a quote char inside a word needs the other quote kind, upgrade if escapes are asked for.
pub fn split_words(s: &str) -> Result<Vec<String>, String> {
    let (mut words, mut cur, mut quote, mut open) = (Vec::new(), String::new(), None, false);
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => (quote, open) = (Some(c), true),
            (None, c) if c.is_whitespace() => {
                if open {
                    words.push(std::mem::take(&mut cur));
                    open = false;
                }
            }
            (None, c) => (cur.push(c), open = true).0,
        }
    }
    if quote.is_some() {
        return Err(format!("unterminated quote in allow entry: {s}"));
    }
    if open {
        words.push(cur);
    }
    Ok(words)
}

pub fn parse_entry(s: &str) -> Result<AllowEntry, String> {
    let words = split_words(s)?;
    if words
        .first()
        .is_none_or(|w| w.is_empty() || w == PROMPT_SLOT)
    {
        return Err(format!("allow entry needs a program name first: {s}"));
    }
    if words
        .iter()
        .any(|w| w != PROMPT_SLOT && w.contains(PROMPT_SLOT))
    {
        return Err(format!("{PROMPT_SLOT} must be a whole word: {s}"));
    }
    if words.iter().filter(|w| *w == PROMPT_SLOT).count() > 1 {
        return Err(format!("at most one {PROMPT_SLOT} per allow entry: {s}"));
    }
    Ok(AllowEntry {
        text: s.trim().to_string(),
        words,
    })
}

/// What pane_run sends: the program, its arguments and the text shown to the human.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPlan {
    pub program: String,
    pub args: Vec<String>,
    pub entry: String,
    pub command: String,
}

fn show_words(words: &[String]) -> String {
    let w = |w: &String| {
        if w.is_empty() || w.contains(char::is_whitespace) {
            format!("\"{w}\"")
        } else {
            w.clone()
        }
    };
    words.iter().map(w).collect::<Vec<_>>().join(" ")
}

/// argv for a launch: the entry's words, the prompt as exactly one argument in the slot.
pub fn plan_run(
    allow: &[AllowEntry],
    program: &str,
    prompt: Option<&str>,
) -> Result<RunPlan, String> {
    let Some(e) = allow.iter().find(|e| e.name() == program) else {
        let names: Vec<&str> = allow.iter().map(AllowEntry::name).collect();
        return Err(format!(
            "program not allowed: {program}; allowed: {}",
            names.join(", ")
        ));
    };
    let prompt = match (e.has_prompt(), prompt) {
        (true, None) => return Err(format!("{program} needs a prompt")),
        (false, Some(_)) => return Err(format!("{program} takes no prompt")),
        (_, p) => p,
    };
    if prompt.is_some_and(|p| p.len() > PROMPT_MAX) {
        return Err(format!("prompt too large (max {PROMPT_MAX} bytes)"));
    }
    if prompt.is_some_and(|p| p.starts_with('-')) {
        return Err("prompt must not start with '-', it would be read as an option".into());
    }
    let prompt = prompt.map(arvine_feed::redact);
    let fill = |shown: Option<String>| -> Vec<String> {
        e.words[1..]
            .iter()
            .map(|w| match (w == PROMPT_SLOT, &shown) {
                (true, Some(p)) => p.clone(),
                _ => w.clone(),
            })
            .collect()
    };
    let cut = prompt.as_deref().map(|p| {
        let mut s: String = p.chars().take(SHOWN_PROMPT).collect();
        if s.len() < p.len() {
            s.push_str("...");
        }
        s
    });
    let shown = [vec![program.to_string()], fill(cut)].concat();
    Ok(RunPlan {
        program: program.to_string(),
        args: fill(prompt),
        entry: e.text.clone(),
        command: show_words(&shown),
    })
}

pub fn parse_flags(args: &[&str]) -> Result<McpOptions, String> {
    let mut o = McpOptions::default();
    let (mut tools, mut panes, mut depth) = (false, false, false);
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let v = it.next().ok_or_else(|| MCP_USAGE.to_string())?;
        if *flag == "--allow" {
            let e = parse_entry(v)?;
            if o.allow.iter().any(|x| x.name() == e.name()) {
                return Err(format!("duplicate allow entry for {}", e.name()));
            }
            o.allow.push(e);
            continue;
        }
        let seen = match *flag {
            "--tools" => &mut tools,
            "--max-panes" => &mut panes,
            "--max-depth" => &mut depth,
            _ => return Err(MCP_USAGE.to_string()),
        };
        if std::mem::replace(seen, true) {
            return Err(MCP_USAGE.to_string());
        }
        let n = || {
            v.parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| MCP_USAGE.to_string())
        };
        match *flag {
            "--tools" => o.tools = Tier::parse(v)?,
            "--max-panes" => o.max_panes = n()?,
            _ => o.max_depth = n()?,
        }
    }
    if !o.allow.is_empty() && o.tools < Tier::Launch {
        return Err("--allow needs --tools launch or all".to_string());
    }
    Ok(o)
}

/// The tier at which a tool first appears; None for an unknown name.
fn tool_tier(name: &str) -> Option<Tier> {
    if TOOLS.contains(&name) {
        Some(Tier::Base)
    } else if READ_TOOLS.contains(&name) {
        Some(Tier::Read)
    } else if LAYOUT_TOOLS.contains(&name) {
        Some(Tier::Layout)
    } else if LAUNCH_TOOLS.contains(&name) {
        Some(Tier::Launch)
    } else {
        None
    }
}

const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const MAX_LINE: usize = 1024 * 1024;
const MAX_OUT: usize = 32768;

fn tool_table() -> Vec<(&'static str, &'static str, Value)> {
    let s = |d: &str| json!({"type": "string", "description": d});
    let obj =
        |props: Value, req: Value| json!({"type": "object", "properties": props, "required": req});
    vec![
        (
            "mail_send",
            "Send a mail to a pane of this workspace, or to all.",
            obj(
                json!({
                    "to": s("pane number or \"all\""), "body": s("message body"), "subject": s("optional subject")
                }),
                json!(["to", "body"]),
            ),
        ),
        (
            "mail_inbox",
            "List this pane's mail.",
            obj(
                json!({
                    "unread_only": {"type": "boolean", "description": "only unread messages"}
                }),
                json!([]),
            ),
        ),
        (
            "mail_ack",
            "Acknowledge a mail message.",
            obj(
                json!({
                    "message_id": {"type": "integer", "description": "message id"}
                }),
                json!(["message_id"]),
            ),
        ),
        (
            "board_set",
            "Write a note on the workspace whiteboard.",
            obj(
                json!({
                    "topic": s("topic (the note key)"), "text": s("note text"),
                    "pin": {"type": "boolean", "description": "keep the note pinned"}
                }),
                json!(["topic", "text"]),
            ),
        ),
        (
            "board_reply",
            "Reply to a whiteboard note.",
            obj(
                json!({
                    "topic": s("topic (the note key)"), "text": s("reply text")
                }),
                json!(["topic", "text"]),
            ),
        ),
        (
            "board_list",
            "List whiteboard notes, or show one note with its thread.",
            obj(
                json!({
                    "topic": s("topic (the note key) to show")
                }),
                json!([]),
            ),
        ),
        (
            "board_digest",
            "Summarize the whiteboard.",
            obj(json!({}), json!([])),
        ),
        (
            "pane_tail",
            "Read the last lines of a pane's output.",
            obj(
                json!({
                    "pane": {"type": "integer", "description": "pane number"},
                    "lines": {"type": "integer", "description": "line count, default 40"}
                }),
                json!(["pane"]),
            ),
        ),
        (
            "ws_list",
            "List all workspaces as JSON.",
            obj(json!({}), json!([])),
        ),
        (
            "pane_list",
            "List the panes of this workspace as JSON.",
            obj(json!({}), json!([])),
        ),
        (
            "ws_new",
            "Create a workspace, optionally on a new git worktree.",
            obj(
                json!({
                    "name": s("workspace name"),
                    "cwd": s("existing directory to start in"),
                    "worktree": s("worktree slug")
                }),
                json!(["name"]),
            ),
        ),
        (
            "pane_split",
            "Split this pane.",
            obj(json!({"axis": s("right (default) or down")}), json!([])),
        ),
        (
            "pane_focus",
            "Focus a pane of this workspace.",
            obj(
                json!({"pane": {"type": "integer", "description": "pane number"}}),
                json!(["pane"]),
            ),
        ),
        (
            "ws_rename",
            "Rename this workspace.",
            obj(json!({"name": s("new name")}), json!(["name"])),
        ),
        (
            "pane_close",
            "Close a pane this pane launched (or a descendant of one).",
            obj(
                json!({"pane": {"type": "integer", "description": "pane number"}}),
                json!(["pane"]),
            ),
        ),
        (
            "pane_run",
            "Launch an allowlisted program in a new pane. The human confirms every launch in the arvine GUI (and may deny it); only programs on the allowlist can run, with their fixed arguments.",
            obj(
                json!({
                    "program": s("allowlisted program name"),
                    "prompt": s("text passed as one argument, only for programs that take a prompt"),
                    "direction": s("right (default) or down"),
                    "from_pane": {"type": "integer", "description": "pane to split: this pane (default) or one it launched"}
                }),
                json!(["program"]),
            ),
        ),
        (
            "pane_send",
            "Type text into a pane this pane launched, as a bracketed paste. Secrets are redacted; the human is notified in the GUI.",
            obj(
                json!({
                    "pane": {"type": "integer", "description": "pane number"},
                    "text": s("text to type (max 8192 bytes)"),
                    "enter": {"type": "boolean", "description": "press Enter afterwards"}
                }),
                json!(["pane", "text"]),
            ),
        ),
    ]
}

fn pick_version(client: Option<&str>) -> &'static str {
    VERSIONS
        .iter()
        .copied()
        .find(|v| Some(*v) == client)
        .unwrap_or(VERSIONS[0])
}

/// The longest prefix of s that fits max bytes and ends on a char boundary.
fn cap_bytes(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn reply(id: &Value, body: (&str, Value)) -> String {
    json!({"jsonrpc": "2.0", "id": id, body.0: body.1}).to_string()
}

fn rpc_err(id: &Value, code: i64, msg: &str) -> String {
    reply(id, ("error", json!({"code": code, "message": msg})))
}

fn req_str(a: &Map<String, Value>, k: &str) -> Result<String, String> {
    a.get(k)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("{k} must be a string"))
}
fn opt_str(a: &Map<String, Value>, k: &str) -> Result<Option<String>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(format!("{k} must be a string")),
    }
}
fn opt_bool(a: &Map<String, Value>, k: &str) -> Result<bool, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(format!("{k} must be a boolean")),
    }
}
fn req_u64(a: &Map<String, Value>, k: &str) -> Result<u64, String> {
    a.get(k)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("{k} must be a non-negative integer"))
}

/// Err is an invalid-params message (-32602).
/// Absolute form of `c` against the server's cwd; must be an existing directory.
fn abs_dir(c: &str) -> Result<std::path::PathBuf, String> {
    let p = std::path::absolute(c).map_err(|e| format!("cwd is not usable: {e}"))?;
    if p.is_dir() {
        Ok(p)
    } else {
        Err(format!("cwd is not an existing directory: {}", p.display()))
    }
}

fn build(name: &str, a: &Map<String, Value>) -> Result<Command, String> {
    Ok(match name {
        "mail_send" => {
            let to = req_str(a, "to")?;
            let to = if to == "all" {
                MailRecipient::All
            } else {
                MailRecipient::Pane(
                    to.parse()
                        .map_err(|_| "to must be a pane number or \"all\"".to_string())?,
                )
            };
            Command::MailSend {
                workspace_id: None,
                from_pane: None,
                to,
                subject: opt_str(a, "subject")?,
                body: req_str(a, "body")?,
            }
        }
        "mail_inbox" => Command::MailInbox {
            workspace_id: None,
            pane_id: None,
            unread_only: opt_bool(a, "unread_only")?,
            json: false,
        },
        "mail_ack" => Command::MailAck {
            workspace_id: None,
            pane_id: None,
            message_id: req_u64(a, "message_id")?,
        },
        "board_set" => Command::Board(BoardCommand::Set {
            workspace_id: None,
            author_pane: None,
            pinned: opt_bool(a, "pin")?,
            key: req_str(a, "topic")?,
            text: req_str(a, "text")?,
        }),
        "board_reply" => Command::Board(BoardCommand::Reply {
            workspace_id: None,
            author_pane: None,
            key: req_str(a, "topic")?,
            text: req_str(a, "text")?,
        }),
        "board_list" => Command::Board(match opt_str(a, "topic")? {
            Some(key) => BoardCommand::Show {
                workspace_id: None,
                json: false,
                key,
            },
            None => BoardCommand::Ls {
                workspace_id: None,
                json: false,
            },
        }),
        "board_digest" => Command::Board(BoardCommand::Digest { workspace_id: None }),
        "pane_tail" => Command::PaneTail {
            workspace_id: None,
            pane_id: req_u64(a, "pane")?,
            lines: match a.get("lines") {
                None | Some(Value::Null) => 40,
                Some(v) => v
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("lines must be a non-negative integer")?,
            },
            json: false,
        },
        "ws_list" => Command::Ls { json: true },
        "ws_new" => {
            let cwd = opt_str(a, "cwd")?.map(|c| abs_dir(&c)).transpose()?;
            Command::New {
                name: req_str(a, "name")?,
                worktree: opt_str(a, "worktree")?,
                cwd,
            }
        }
        "pane_split" => Command::Split {
            axis: match opt_str(a, "axis")?.as_deref() {
                None | Some("right") => SplitAxis::Horizontal,
                Some("down") => SplitAxis::Vertical,
                Some(_) => return Err("axis must be \"right\" or \"down\"".to_string()),
            },
        },
        "pane_focus" => Command::Focus {
            workspace_id: resolve_ws(None).unwrap_or(0), // identity checked in call_tool
            pane_id: req_u64(a, "pane")?,
        },
        "ws_rename" => Command::Rename {
            workspace_id: resolve_ws(None).unwrap_or(0), // identity checked in call_tool
            name: req_str(a, "name")?,
        },
        _ => return Err(format!("unknown tool: {name}")),
    })
}

/// Compact JSON of this workspace's panes, from the `ls --json` text.
fn panes_of(ls_json: &str, ws: Option<&str>) -> Result<String, String> {
    let ws = ws
        .and_then(|w| w.parse::<u64>().ok())
        .ok_or("ARVINE_WORKSPACE is not set")?;
    let list: Value = serde_json::from_str(ls_json).map_err(|e| e.to_string())?;
    list.as_array()
        .and_then(|l| l.iter().find(|w| w["id"].as_u64() == Some(ws)))
        .map(|w| w["panes"].to_string())
        .ok_or_else(|| "ARVINE_WORKSPACE not found".to_string())
}

fn tool_result(text: &str, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

/// Names the unset or non-numeric identity variables pane_split needs, if any.
fn split_identity_error(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    let bad: Vec<&str> = ["ARVINE_WORKSPACE", "ARVINE_PANE"]
        .into_iter()
        .filter(|k| get(k).and_then(|v| v.parse::<u64>().ok()).is_none())
        .collect();
    (!bad.is_empty()).then(|| {
        format!(
            "pane_split needs ARVINE_WORKSPACE and ARVINE_PANE (unset: {})",
            bad.join(", ")
        )
    })
}

/// pane_split / pane_close: scoped to the caller pane's lineage and limits.
async fn agent_layout(
    home: &Path,
    name: &str,
    a: &Map<String, Value>,
    o: &McpOptions,
) -> Result<Value, String> {
    let Some(ids) = split_identity_error(|k| std::env::var(k).ok()) else {
        return agent_send(home, name, a, o).await;
    };
    Ok(tool_result(&ids.replacen("pane_split", name, 1), true))
}

async fn agent_send(
    home: &Path,
    name: &str,
    a: &Map<String, Value>,
    o: &McpOptions,
) -> Result<Value, String> {
    let id = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let (Some(ws), Some(me)) = (id("ARVINE_WORKSPACE"), id("ARVINE_PANE")) else {
        return Ok(tool_result("identity unset", true));
    };
    let (cmd, ok) = if name == "pane_split" {
        let Command::Split { axis } = build(name, a)? else {
            return Err("axis".to_string());
        };
        let limits = AgentLimits {
            max_panes: o.max_panes,
            max_depth: o.max_depth,
        };
        (
            IpcCommand::SplitPane {
                workspace_id: Some(ws),
                pane_id: Some(me),
                axis,
                limits: Some(limits),
            },
            None,
        )
    } else {
        let pane = req_u64(a, "pane")?;
        (
            IpcCommand::ClosePane {
                workspace_id: ws,
                pane_id: pane,
                as_pane: Some(me),
            },
            Some(format!("closed workspace {ws} pane {pane}")),
        )
    };
    let res = tokio::time::timeout(TOOL_TIMEOUT, async {
        match IpcClient::from_home(home)?.send(&cmd).await? {
            IpcResponse::PaneCreated {
                workspace_id,
                pane_id,
            } => Ok(format!("split workspace {workspace_id} -> pane {pane_id}")),
            IpcResponse::Ok => ok.ok_or_else(|| "unexpected response".to_string()),
            IpcResponse::Error { message } => Err(message),
            other => Err(format!("unexpected response: {other:?}")),
        }
    })
    .await
    .unwrap_or_else(|_| Err("arvine did not answer within 5s".to_string()));
    Ok(match res {
        Ok(out) => tool_result(cap_bytes(&arvine_feed::redact(&out), MAX_OUT), false),
        Err(e) => tool_result(
            cap_bytes(
                arvine_feed::redact(e.lines().next().unwrap_or("error")).as_str(),
                MAX_OUT,
            ),
            true,
        ),
    })
}

async fn call_tool(
    home: &Path,
    params: &Value,
    tier: Tier,
    opts: &McpOptions,
) -> Result<Value, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or("name must be a string")?;
    let empty = Map::new();
    let args = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(m)) => m,
        Some(_) => return Err("arguments must be an object".to_string()),
    };
    if !offered(name, tier, opts) {
        return Err(format!("unknown tool: {name}"));
    }
    if LAUNCH_TOOLS.contains(&name) {
        return launch_tool(home, name, args, opts).await;
    }
    if name == "pane_split" || name == "pane_close" {
        return agent_layout(home, name, args, opts).await;
    }
    let pane_list = name == "pane_list";
    let cmd = if pane_list {
        Command::Ls { json: true }
    } else {
        build(name, args)?
    };
    // identity problems are tool errors, not protocol errors
    if matches!(cmd, Command::Focus { .. } | Command::Rename { .. }) {
        if let Err(e) = resolve_ws(None) {
            return Ok(tool_result(&e, true));
        }
    }
    if name == "pane_split" {
        if let Some(e) = split_identity_error(|k| std::env::var(k).ok()) {
            return Ok(tool_result(&e, true));
        }
    }
    let mut res = tokio::time::timeout(TOOL_TIMEOUT, run_ipc_command(home, &cmd))
        .await
        .unwrap_or_else(|_| Err("arvine did not answer within 5s".to_string()));
    if pane_list {
        res = res.and_then(|t| panes_of(&t, std::env::var("ARVINE_WORKSPACE").ok().as_deref()));
    }
    Ok(match res {
        Ok(out) => tool_result(cap_bytes(&arvine_feed::redact(&out), MAX_OUT), false),
        Err(e) => tool_result(
            cap_bytes(
                arvine_feed::redact(e.lines().next().unwrap_or("error")).as_str(),
                MAX_OUT,
            ),
            true,
        ),
    })
}

const TOOL_TIMEOUT: Duration = Duration::from_secs(5);

/// Launch tools need the tier and at least one allowlist entry.
fn offered(name: &str, tier: Tier, opts: &McpOptions) -> bool {
    tool_tier(name).is_some_and(|t| t <= tier)
        && (!LAUNCH_TOOLS.contains(&name) || !opts.allow.is_empty())
}

fn finish(res: Result<String, String>) -> Value {
    match res {
        Ok(out) => tool_result(cap_bytes(&arvine_feed::redact(&out), MAX_OUT), false),
        Err(e) => tool_result(
            cap_bytes(
                arvine_feed::redact(e.lines().next().unwrap_or("error")).as_str(),
                MAX_OUT,
            ),
            true,
        ),
    }
}

async fn ipc_call(home: &Path, cmd: &IpcCommand) -> Result<IpcResponse, String> {
    tokio::time::timeout(LAUNCH_TIMEOUT, async {
        match IpcClient::from_home(home)?.send(cmd).await? {
            IpcResponse::Error { message } => Err(message),
            r => Ok(r),
        }
    })
    .await
    .unwrap_or_else(|_| Err("arvine did not answer within 90s".to_string()))
}

/// pane_run / pane_send: allowlisted launch (confirmed by the human in the GUI) and typing.
async fn launch_tool(
    home: &Path,
    name: &str,
    a: &Map<String, Value>,
    opts: &McpOptions,
) -> Result<Value, String> {
    let id = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let (Some(ws), Some(me)) = (id("ARVINE_WORKSPACE"), id("ARVINE_PANE")) else {
        let m = format!("{name} needs ARVINE_WORKSPACE and ARVINE_PANE");
        return Ok(tool_result(&m, true));
    };
    if name == "pane_send" {
        let (pane, enter) = (req_u64(a, "pane")?, opt_bool(a, "enter")?);
        let text = arvine_feed::redact(&req_str(a, "text")?);
        let cmd = IpcCommand::PaneSend {
            workspace_id: Some(ws),
            pane_id: pane,
            text: text.clone(),
            enter,
            agent: Some(AgentSend { as_pane: me }),
        };
        let mut res = ipc_call(home, &cmd).await;
        // the PTY of a just-launched pane starts asynchronously
        for _ in 0..10 {
            if !res.as_ref().is_err_and(|e| e.contains("no terminal")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
            res = ipc_call(home, &cmd).await;
        }
        return Ok(finish(
            res.map(|_| format!("sent {} bytes to pane {pane}", text.len())),
        ));
    }
    let program = req_str(a, "program")?;
    let prompt = opt_str(a, "prompt")?;
    let axis = match opt_str(a, "direction")?.as_deref() {
        None | Some("right") => SplitAxis::Horizontal,
        Some("down") => SplitAxis::Vertical,
        Some(_) => return Err("direction must be \"right\" or \"down\"".to_string()),
    };
    let from = match a.get("from_pane") {
        None | Some(Value::Null) => me,
        Some(v) => v
            .as_u64()
            .ok_or("from_pane must be a non-negative integer")?,
    };
    let plan = match plan_run(&opts.allow, &program, prompt.as_deref()) {
        Ok(p) => p,
        Err(e) => return Ok(tool_result(&e, true)),
    };
    let cmd = IpcCommand::PaneRun {
        workspace_id: Some(ws),
        pane_id: Some(from),
        axis,
        program: plan.program,
        args: plan.args,
        env: Default::default(),
        keep_open: false,
        agent: Some(AgentRun {
            limits: AgentLimits {
                max_panes: opts.max_panes,
                max_depth: opts.max_depth,
            },
            as_pane: me,
            entry: plan.entry,
            command: plan.command,
        }),
    };
    Ok(finish(match ipc_call(home, &cmd).await {
        Ok(IpcResponse::PaneCreated {
            workspace_id,
            pane_id,
        }) => Ok(format!(
            "launched {program} in pane {pane_id} (workspace {workspace_id})"
        )),
        Ok(other) => Err(format!("unexpected response: {other:?}")),
        Err(e) => Err(e),
    }))
}

/// One JSON-RPC message in, one response line out; None for notifications.
pub async fn handle_line(home: &Path, line: &str) -> Option<String> {
    handle_line_with(home, line, &McpOptions::default()).await
}

pub async fn handle_line_with(home: &Path, line: &str, opts: &McpOptions) -> Option<String> {
    let Ok(msg) = serde_json::from_str::<Value>(line) else {
        return Some(rpc_err(&Value::Null, -32700, "parse error"));
    };
    let Some(obj) = msg.as_object() else {
        return Some(rpc_err(&Value::Null, -32600, "invalid request"));
    };
    let id = obj.get("id")?; // no id: a notification, never answered
    if id.is_null() {
        return Some(rpc_err(&Value::Null, -32600, "invalid request"));
    }
    if !obj.get("method").is_some_and(Value::is_string) {
        return Some(rpc_err(id, -32600, "invalid request"));
    }
    let params = obj.get("params").unwrap_or(&Value::Null);
    Some(match obj.get("method").and_then(Value::as_str) {
        Some("initialize") => {
            let v = pick_version(params.get("protocolVersion").and_then(Value::as_str));
            reply(
                id,
                (
                    "result",
                    json!({
                        "protocolVersion": v,
                        "capabilities": {"tools": {}},
                        "serverInfo": {"name": "arvine", "version": env!("CARGO_PKG_VERSION")}
                    }),
                ),
            )
        }
        Some("ping") => reply(id, ("result", json!({}))),
        Some("tools/list") => {
            let tools: Vec<Value> = tool_table()
                .into_iter()
                .filter(|(n, _, _)| offered(n, opts.tools, opts))
                .map(|(n, d, s)| {
                    let d = match n {
                        "pane_run" => {
                            let names: Vec<&str> =
                                opts.allow.iter().map(AllowEntry::name).collect();
                            format!("{d} Allowed programs: {}.", names.join(", "))
                        }
                        _ => d.to_string(),
                    };
                    json!({"name": n, "description": d, "inputSchema": s})
                })
                .collect();
            reply(id, ("result", json!({"tools": tools})))
        }
        Some("tools/call") => match call_tool(home, params, opts.tools, opts).await {
            Ok(r) => reply(id, ("result", r)),
            Err(m) => rpc_err(id, -32602, &m),
        },
        _ => rpc_err(id, -32601, "method not found"),
    })
}

/// Next line without its newline; Some(None) means the line exceeded MAX_LINE and was dropped.
async fn read_line<R: AsyncBufRead + Unpin>(
    r: &mut R,
    cap: usize,
) -> std::io::Result<Option<Option<Vec<u8>>>> {
    let mut buf = Vec::new();
    let mut over = false;
    let mut any = false;
    loop {
        let chunk = r.fill_buf().await?;
        if chunk.is_empty() {
            break;
        }
        any = true;
        let nl = chunk.iter().position(|b| *b == b'\n');
        let take = nl.map_or(chunk.len(), |i| i + 1);
        if !over {
            buf.extend_from_slice(&chunk[..nl.unwrap_or(take)]);
            over = buf.len() > cap;
            if over {
                buf = Vec::new();
            }
        }
        r.consume(take);
        if nl.is_some() {
            break;
        }
    }
    Ok(if !any {
        None
    } else if over {
        Some(None)
    } else {
        Some(Some(buf))
    })
}

pub async fn serve(home: &Path, opts: McpOptions) -> Result<(), String> {
    let mut input = tokio::io::BufReader::new(tokio::io::stdin());
    let mut out = tokio::io::stdout();
    while let Some(line) = read_line(&mut input, MAX_LINE)
        .await
        .map_err(|e| format!("stdin: {e}"))?
    {
        let resp = match line {
            None => Some(rpc_err(&Value::Null, -32700, "request line too long")),
            Some(bytes) => match String::from_utf8(bytes) {
                Ok(s) if s.trim().is_empty() => None,
                Ok(s) => handle_line_with(home, s.trim_end_matches('\r'), &opts).await,
                Err(_) => Some(rpc_err(&Value::Null, -32700, "parse error")),
            },
        };
        if let Some(r) = resp {
            out.write_all(format!("{r}\n").as_bytes())
                .await
                .map_err(|e| format!("stdout: {e}"))?;
            out.flush().await.map_err(|e| format!("stdout: {e}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_tools() {
        let names: Vec<&str> = tool_table().iter().map(|t| t.0).collect();
        let all: Vec<&str> = TOOLS
            .iter()
            .chain(&READ_TOOLS)
            .chain(&LAYOUT_TOOLS)
            .chain(&LAUNCH_TOOLS)
            .copied()
            .collect();
        assert_eq!(names, all);
        assert_eq!(LAYOUT_TOOLS.len(), 5);
        for (_, _, s) in tool_table() {
            assert_eq!(s["type"], "object");
        }
    }

    #[test]
    fn board_args_use_topic() {
        let m = |v: Value| v.as_object().cloned().unwrap_or_default();
        assert!(build("board_set", &m(json!({"topic": "t", "text": "x"}))).is_ok());
        assert!(build("board_reply", &m(json!({"topic": "t", "text": "x"}))).is_ok());
        assert!(build("board_list", &m(json!({"topic": "t"}))).is_ok());
        assert!(build("board_set", &m(json!({"key": "t", "text": "x"}))).is_err());
        assert!(build("board_reply", &m(json!({"key": "t", "text": "x"}))).is_err());
    }

    #[test]
    fn tier_parse() {
        assert_eq!(Tier::parse("base"), Ok(Tier::Base));
        assert_eq!(Tier::parse("read"), Ok(Tier::Read));
        assert_eq!(Tier::parse("layout"), Ok(Tier::Layout));
        assert_eq!(Tier::parse("launch"), Ok(Tier::Launch));
        assert_eq!(Tier::parse("all"), Ok(Tier::Launch));
        assert!(Tier::parse("x").unwrap_err().contains("launch or all"));
        assert!(
            Tier::Base < Tier::Read && Tier::Read < Tier::Layout && Tier::Layout < Tier::Launch
        );
    }

    #[test]
    fn flags() {
        assert_eq!(parse_flags(&[]), Ok(McpOptions::default()));
        assert_eq!(
            parse_flags(&["--tools", "layout"]).map(|o| o.tools),
            Ok(Tier::Layout)
        );
        assert_eq!(parse_flags(&["x"]), Err(MCP_USAGE.to_string()));
        assert!(parse_flags(&["--tools"]).is_err());
        assert!(parse_flags(&["--tools", "read", "--tools", "read"]).is_err());
        assert_eq!(
            parse_flags(&["--tools", "all"]).map(|o| o.tools),
            Ok(Tier::Launch)
        );
    }

    #[test]
    fn limit_flags() {
        let o =
            parse_flags(&["--max-panes", "4", "--max-depth", "2", "--tools", "layout"]).unwrap();
        assert_eq!((o.max_panes, o.max_depth, o.tools), (4, 2, Tier::Layout));
        let d = parse_flags(&[]).unwrap();
        assert_eq!((d.max_panes, d.max_depth), (8, 3));
        for bad in [
            &["--max-panes", "0"][..],
            &["--max-depth", "x"],
            &["--max-panes", "-1"],
            &["--max-panes"],
            &["--max-panes", "1", "--max-panes", "2"],
            &["--max-depth", "1", "--max-depth", "2"],
        ] {
            assert_eq!(parse_flags(bad), Err(MCP_USAGE.to_string()), "{bad:?}");
        }
    }

    async fn listed(t: Tier) -> Vec<String> {
        let o = McpOptions {
            tools: t,
            ..McpOptions::default()
        };
        let r = handle_line_with(
            Path::new("."),
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            &o,
        )
        .await
        .unwrap();
        let v: Value = serde_json::from_str(&r).unwrap();
        v["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[tokio::test]
    async fn tool_lists_per_tier() {
        assert_eq!(listed(Tier::Base).await, TOOLS);
        let read = listed(Tier::Read).await;
        assert_eq!(read.len(), 10);
        assert!(read.contains(&"pane_list".to_string()) && !read.contains(&"ws_new".to_string()));
        assert_eq!(listed(Tier::Layout).await.len(), 15);
    }

    #[tokio::test]
    async fn higher_tier_tool_is_unknown() {
        let r = handle_line(
            Path::new("."),
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ws_list"}}"#,
        )
        .await
        .unwrap();
        assert!(r.contains("-32602") && r.contains("unknown tool"));
    }

    #[test]
    fn abs_dir_resolves_relative_and_rejects_missing() {
        let p = abs_dir(".").unwrap();
        assert!(p.is_absolute() && p.is_dir());
        let e = abs_dir("zz_no_such_dir").unwrap_err();
        assert!(e.starts_with("cwd is not an existing directory: ") && !e.contains('\n'));
    }

    #[test]
    fn layout_args() {
        let m = |v: Value| v.as_object().cloned().unwrap_or_default();
        assert_eq!(
            build("pane_split", &m(json!({"axis": "down"}))),
            Ok(Command::Split {
                axis: SplitAxis::Vertical
            })
        );
        assert!(build("pane_split", &m(json!({"axis": "up"}))).is_err());
        assert!(build("ws_new", &m(json!({"name": "a", "cwd": "/no/such/dir/zz"}))).is_err());
        assert!(build("ws_new", &m(json!({"cwd": "."}))).is_err());
        assert!(matches!(
            build("ws_new", &m(json!({"name": "a", "worktree": "s"}))),
            Ok(Command::New { .. })
        ));
    }

    #[test]
    fn split_needs_identity() {
        let env = |ws: Option<&'static str>, pane: Option<&'static str>| {
            move |k: &str| if k == "ARVINE_PANE" { pane } else { ws }.map(String::from)
        };
        assert_eq!(split_identity_error(env(Some("1"), Some("2"))), None);
        let e = split_identity_error(env(None, Some("2"))).unwrap();
        assert!(e.ends_with("(unset: ARVINE_WORKSPACE)"));
        let e = split_identity_error(env(Some("x"), None)).unwrap();
        assert!(e.ends_with("(unset: ARVINE_WORKSPACE, ARVINE_PANE)"));
    }

    #[test]
    fn panes_of_picks_caller_workspace() {
        let ls = r#"[{"id":1,"panes":{"1":{}}},{"id":2,"panes":{"3":{"x":1}}}]"#;
        assert_eq!(panes_of(ls, Some("2")).unwrap(), r#"{"3":{"x":1}}"#);
        assert!(panes_of(ls, None).unwrap_err().contains("ARVINE_WORKSPACE"));
        assert!(panes_of(ls, Some("9"))
            .unwrap_err()
            .contains("ARVINE_WORKSPACE"));
    }

    #[test]
    fn version_choice() {
        assert_eq!(pick_version(Some("2025-03-26")), "2025-03-26");
        assert_eq!(pick_version(Some("1999-01-01")), "2025-11-25");
        assert_eq!(pick_version(None), "2025-11-25");
    }

    #[test]
    fn cap_on_char_boundary() {
        assert_eq!(cap_bytes("aé", 2), "a");
        assert_eq!(cap_bytes("abc", 10), "abc");
    }

    #[tokio::test]
    async fn long_line_dropped_then_next_read() {
        let data = b"aaaaaaaaaa\nok\n".to_vec();
        let mut r = tokio::io::BufReader::with_capacity(4, &data[..]);
        assert_eq!(read_line(&mut r, 5).await.unwrap(), Some(None));
        assert_eq!(
            read_line(&mut r, 5).await.unwrap(),
            Some(Some(b"ok".to_vec()))
        );
        assert_eq!(read_line(&mut r, 5).await.unwrap(), None);
    }

    #[tokio::test]
    async fn protocol_basics() {
        let h = Path::new(".");
        assert!(handle_line(
            h,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        )
        .await
        .is_none());
        let r = handle_line(h, "{bad").await.unwrap();
        assert!(r.contains("-32700"));
        let r = handle_line(h, r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#)
            .await
            .unwrap();
        assert!(r.contains("-32600") && r.contains("\"id\":null"));
        let r = handle_line(h, r#"{"jsonrpc":"2.0","id":1}"#).await.unwrap();
        assert!(r.contains("-32600"));
        let r = handle_line(h, r#"{"jsonrpc":"2.0","id":1,"method":"nope"}"#)
            .await
            .unwrap();
        assert!(r.contains("-32601"));
        let r = handle_line(
            h,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"x"}}"#,
        )
        .await
        .unwrap();
        assert!(r.contains("-32602"));
        let r = handle_line(h, r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"mail_ack","arguments":{}}}"#).await.unwrap();
        assert!(r.contains("-32602"));
        let r = handle_line(h, r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"pane_focus","arguments":{}}}"#).await.unwrap();
        assert!(r.contains("-32602"));
    }
}
