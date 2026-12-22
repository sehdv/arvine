use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use arvine_mux::git::inspect_git;
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse};
use arvine_mux::mailbox::{MailRecipient, MessageId};
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId};

const USAGE: &str = "usage: arvine | arvine new [name] [--worktree <slug>] [--cwd <dir>] | arvine split [--right|--down] | arvine ls [--json] | arvine focus <ws> <pane> | arvine close <ws> <pane> | arvine move <ws> <pane> --to <ws> | arvine detach <ws> <pane> [--name <n>] | arvine rename <ws> <name> | arvine notify [--workspace <ws>] [--pane <pane>] [--title <t>] <body> | arvine mail send [--workspace <ws>] [--from|--pane <pane>] --to <pane|all> [--subject <t>] <body> | arvine mail inbox [--workspace <ws>] [--pane <pane>] [--unread] [--json] | arvine mail ack [--workspace <ws>] [--pane <pane>] <id> | arvine barn ls [--workspace <ws>] [--json] | arvine barn rm [--workspace <ws>] <key> | arvine barn clear [--workspace <ws>] | arvine board set [--workspace <ws>] [--pane <pane>] [--pin] <key> <text> | arvine board reply [--workspace <ws>] [--pane <pane>] <key> <text> | arvine board show [--workspace <ws>] [--json] <key> | arvine board ls [--workspace <ws>] [--json] | arvine board rm [--workspace <ws>] <key> | arvine board clear [--workspace <ws>] | arvine board digest [--workspace <ws>] | arvine pane run [--workspace <ws>] [--pane <pane>] [--right|--down] [--keep-open] [--env K=V]... -- <program> [args...] | arvine pane send [--workspace <ws>] [--enter] <pane> <text>... | arvine pane wake [--workspace <ws>] <pane> <on|off> | arvine pane tail [--workspace <ws>] [--lines <n>] [--json] <pane> | arvine diff [path] | arvine hook [--json] | arvine hook --gate --check <command> [--wait <t>] [--json] | arvine hook --mail | arvine hook --digest | arvine mcp [--tools base|read|layout] [--max-panes N] [--max-depth N] | arvine skill | arvine shell-init <bash|zsh|fish|powershell>";

pub const AGENT_SKILL_MARKDOWN: &str = r#"---
name: arvine-tools
description: Coordinate multi-pane agent work inside arvine using the workspace barn, whiteboard, pane mailbox, split controls, and git diff tools.
---

# arvine Agent Tools

Every pane spawned by `arvine` receives `ARVINE_HOME`, `ARVINE_WORKSPACE`, and `ARVINE_PANE`. Use the `arvine` CLI directly from your shell to coordinate with sibling panes in the same workspace (the barn and mailbox are in-memory and are lost when arvine exits).

## Workspace Barn (tool-use log, written by the agent hooks)
- Read what the agents in this workspace have done: `arvine barn ls --json`
- Remove a stale entry: `arvine barn rm <key>`
- Clear the barn: `arvine barn clear`

## Workspace Whiteboard (shared notes and discussion)
- Read the shared notes: `arvine board ls` (add `--json` for scripts), one note with its thread: `arvine board show <key>`
- Write a decision, path or handoff note (use `--pin` for decisions that must stay): `arvine board set --pin plan "1. parser 2. tests"`
- Discuss: reply to an existing topic instead of starting a duplicate: `arvine board reply plan "use the queue"`
- Remove or clear: `arvine board rm <key>`, `arvine board clear`

## Pane Mailbox (directed handoffs & broadcasts)
- Send to a specific sibling pane: `arvine mail send --to <pane_id> --subject review "ready for checks"`
- Broadcast to all sibling panes in this workspace: `arvine mail send --to all "build is green"`
- Check unread messages: `arvine mail inbox --unread --json`
- Acknowledge a message: `arvine mail ack <msg_id>`

## Workspace & Git Overview
- List workspaces and panes: `arvine ls --json`
- Split active pane: `arvine split --right` or `arvine split --down`
- Notify user with unread ring: `arvine notify --title Done "Tests passed"`
- Inspect staged + unstaged git diff: `arvine diff`
- Or use the arvine MCP tools (`arvine mcp`, optional `--tools base|read|layout` tiers) if your agent has them registered
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Gui,
    New {
        name: String,
        worktree: Option<String>,
        cwd: Option<PathBuf>,
    },
    Split {
        axis: SplitAxis,
    },
    Ls {
        json: bool,
    },
    Focus {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
    },
    Close {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
    },
    Move {
        workspace: WorkspaceId,
        pane: PaneId,
        to: WorkspaceId,
    },
    Detach {
        workspace: WorkspaceId,
        pane: PaneId,
        name: Option<String>,
    },
    Rename {
        workspace_id: WorkspaceId,
        name: String,
    },
    Notify {
        workspace_id: Option<WorkspaceId>,
        pane_id: Option<PaneId>,
        title: Option<String>,
        body: String,
    },
    MailSend {
        workspace_id: Option<WorkspaceId>,
        from_pane: Option<PaneId>,
        to: MailRecipient,
        subject: Option<String>,
        body: String,
    },
    MailInbox {
        workspace_id: Option<WorkspaceId>,
        pane_id: Option<PaneId>,
        unread_only: bool,
        json: bool,
    },
    MailAck {
        workspace_id: Option<WorkspaceId>,
        pane_id: Option<PaneId>,
        message_id: MessageId,
    },
    BarnLs {
        workspace_id: Option<WorkspaceId>,
        json: bool,
    },
    BarnRm {
        workspace_id: Option<WorkspaceId>,
        key: String,
    },
    BarnClear {
        workspace_id: Option<WorkspaceId>,
    },
    PaneRun {
        workspace_id: Option<WorkspaceId>,
        pane_id: Option<PaneId>,
        axis: SplitAxis,
        keep_open: bool,
        env: BTreeMap<String, String>,
        program: String,
        args: Vec<String>,
    },
    PaneSend {
        workspace_id: Option<WorkspaceId>,
        pane_id: PaneId,
        enter: bool,
        text: String,
    },
    PaneWake {
        workspace_id: Option<WorkspaceId>,
        pane_id: PaneId,
        on: bool,
    },
    PaneTail {
        workspace_id: Option<WorkspaceId>,
        pane_id: PaneId,
        lines: usize,
        json: bool,
    },
    Diff {
        path: Option<PathBuf>,
    },
    Hook {
        json: bool,
    },
    HookMail,
    HookDigest,
    Mcp(crate::mcp::McpOptions),
    Board(crate::board_cli::BoardCommand),
    HookGate {
        json: bool,
        wait_ms: Option<u64>,
        check: String,
    },
    Skill,
    ShellInit {
        shell: String,
    },
}

fn parse_hook_gate(rest: &[&str]) -> Result<Command, String> {
    let value = |flag: &str| {
        rest.iter()
            .position(|a| *a == flag)
            .map(|i| rest.get(i + 1).copied())
    };
    let check = value("--check")
        .flatten()
        .ok_or("hook --gate needs --check <command>")?
        .to_string();
    let wait_ms = match value("--wait") {
        None => None,
        Some(v) => Some(parse_wait_ms(v.unwrap_or(""))?),
    };
    Ok(Command::HookGate {
        json: rest.contains(&"--json"),
        wait_ms,
        check,
    })
}

/// N, Ns, Nms or Nm (digits only) to milliseconds; a bare N is seconds.
fn parse_wait_ms(s: &str) -> Result<u64, String> {
    let bad = || format!("bad --wait value {s:?}: use N, Ns, Nms or Nm");
    let (digits, unit) = if let Some(d) = s.strip_suffix("ms") {
        (d, 1)
    } else if let Some(d) = s.strip_suffix('m') {
        (d, 60_000)
    } else {
        (s.strip_suffix('s').unwrap_or(s), 1000)
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(unit))
        .ok_or_else(bad)
}

pub fn parse_args(args: &[String]) -> Result<Command, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] => Ok(Command::Gui),
        ["new", rest @ ..] => parse_new(rest),
        ["split"] | ["split", "--right"] => Ok(Command::Split {
            axis: SplitAxis::Horizontal,
        }),
        ["split", "--down"] => Ok(Command::Split {
            axis: SplitAxis::Vertical,
        }),
        ["ls"] => Ok(Command::Ls { json: false }),
        ["ls", "--json"] => Ok(Command::Ls { json: true }),
        ["focus", ws, pane] => Ok(Command::Focus {
            workspace_id: ws.parse().map_err(|_| USAGE.to_string())?,
            pane_id: pane.parse().map_err(|_| USAGE.to_string())?,
        }),
        ["close", ws, pane] => Ok(Command::Close {
            workspace_id: ws.parse().map_err(|_| USAGE.to_string())?,
            pane_id: pane.parse().map_err(|_| USAGE.to_string())?,
        }),
        ["move", ws, pane, "--to", to] => Ok(Command::Move {
            workspace: ws.parse().map_err(|_| USAGE.to_string())?,
            pane: pane.parse().map_err(|_| USAGE.to_string())?,
            to: to.parse().map_err(|_| USAGE.to_string())?,
        }),
        ["detach", ws, pane] => Ok(Command::Detach {
            workspace: ws.parse().map_err(|_| USAGE.to_string())?,
            pane: pane.parse().map_err(|_| USAGE.to_string())?,
            name: None,
        }),
        ["detach", ws, pane, "--name", name] => Ok(Command::Detach {
            workspace: ws.parse().map_err(|_| USAGE.to_string())?,
            pane: pane.parse().map_err(|_| USAGE.to_string())?,
            name: Some((*name).to_string()),
        }),
        ["rename", ws, name @ ..] if !name.is_empty() => Ok(Command::Rename {
            workspace_id: ws.parse().map_err(|_| USAGE.to_string())?,
            name: name.join(" "),
        }),
        ["notify", rest @ ..] => parse_notify(rest),
        ["mail", "send", rest @ ..] => parse_mail_send(rest),
        ["mail", "inbox", rest @ ..] => parse_mail_inbox(rest),
        ["mail", "ack", rest @ ..] => parse_mail_ack(rest),
        ["barn", "ls", rest @ ..] => parse_barn_ls(rest),
        ["barn", "rm", rest @ ..] => parse_barn_rm(rest),
        ["barn", "clear", rest @ ..] => parse_barn_clear(rest),
        ["board", rest @ ..] => crate::board_cli::parse(rest).map(Command::Board),
        ["pane", "run", rest @ ..] => parse_pane_run(rest),
        ["pane", "send", rest @ ..] => parse_pane_send(rest),
        ["pane", "wake", rest @ ..] => parse_pane_wake(rest),
        ["pane", "tail", rest @ ..] => parse_pane_tail(rest),
        ["diff"] => Ok(Command::Diff { path: None }),
        ["diff", p] if !p.starts_with("--") => Ok(Command::Diff {
            path: Some(PathBuf::from(p)),
        }),
        ["hook", rest @ ..] if rest.contains(&"--gate") => parse_hook_gate(rest),
        ["hook", rest @ ..] if rest.contains(&"--mail") => Ok(Command::HookMail),
        ["hook", rest @ ..] if rest.contains(&"--digest") => Ok(Command::HookDigest),
        // Lenient on purpose: a hook must never fail an agent over extra arguments.
        ["hook", rest @ ..] => Ok(Command::Hook {
            json: rest.contains(&"--json"),
        }),
        ["mcp", rest @ ..] => Ok(Command::Mcp(crate::mcp::parse_flags(rest)?)),
        ["skill"] => Ok(Command::Skill),
        ["shell-init", shell] => {
            crate::shell_init::snippet(shell)?;
            Ok(Command::ShellInit {
                shell: (*shell).to_string(),
            })
        }
        _ => Err(USAGE.to_string()),
    }
}

fn parse_new(rest: &[&str]) -> Result<Command, String> {
    let mut name: Option<String> = None;
    let mut worktree: Option<String> = None;
    let mut cwd: Option<PathBuf> = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--worktree" => {
                i += 1;
                worktree = Some(rest.get(i).ok_or_else(|| USAGE.to_string())?.to_string());
            }
            "--cwd" => {
                i += 1;
                cwd = Some(PathBuf::from(rest.get(i).ok_or_else(|| USAGE.to_string())?));
            }
            other if other.starts_with('-') => return Err(USAGE.to_string()),
            word if name.is_none() => name = Some(word.to_string()),
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    Ok(Command::New {
        name: name.unwrap_or_else(|| "workspace".to_string()),
        worktree,
        cwd,
    })
}

fn parse_notify(rest: &[&str]) -> Result<Command, String> {
    let mut workspace_id = None;
    let mut pane_id = None;
    let mut title = None;
    let mut body_parts = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                i += 1;
                workspace_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--pane" => {
                i += 1;
                pane_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--title" => {
                i += 1;
                title = Some(rest.get(i).ok_or_else(|| USAGE.to_string())?.to_string());
            }
            other if other.starts_with('-') => return Err(USAGE.to_string()),
            word => body_parts.push(word),
        }
        i += 1;
    }
    let body = body_parts.join(" ");
    if body.trim().is_empty() {
        return Err(USAGE.to_string());
    }
    Ok(Command::Notify {
        workspace_id,
        pane_id,
        title,
        body,
    })
}

fn parse_mail_send(rest: &[&str]) -> Result<Command, String> {
    let mut workspace_id = None;
    let mut from_pane = None;
    let mut to = None;
    let mut subject = None;
    let mut body_parts = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                i += 1;
                workspace_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--from" | "--pane" => {
                if from_pane.is_some() {
                    return Err(USAGE.to_string());
                }
                i += 1;
                from_pane = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--to" => {
                i += 1;
                let raw = *rest.get(i).ok_or_else(|| USAGE.to_string())?;
                to = Some(if raw.eq_ignore_ascii_case("all") {
                    MailRecipient::All
                } else {
                    MailRecipient::Pane(raw.parse().map_err(|_| USAGE.to_string())?)
                });
            }
            "--subject" => {
                i += 1;
                subject = Some(rest.get(i).ok_or_else(|| USAGE.to_string())?.to_string());
            }
            other if other.starts_with('-') => return Err(USAGE.to_string()),
            word => body_parts.push(word),
        }
        i += 1;
    }
    let Some(to) = to else {
        return Err(USAGE.to_string());
    };
    let body = body_parts.join(" ");
    if body.trim().is_empty() {
        return Err(USAGE.to_string());
    }
    Ok(Command::MailSend {
        workspace_id,
        from_pane,
        to,
        subject,
        body,
    })
}

fn parse_mail_inbox(rest: &[&str]) -> Result<Command, String> {
    let mut workspace_id = None;
    let mut pane_id = None;
    let mut unread_only = false;
    let mut json = false;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                i += 1;
                workspace_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--pane" => {
                i += 1;
                pane_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--unread" => unread_only = true,
            "--json" => json = true,
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    Ok(Command::MailInbox {
        workspace_id,
        pane_id,
        unread_only,
        json,
    })
}

fn parse_mail_ack(rest: &[&str]) -> Result<Command, String> {
    let mut workspace_id = None;
    let mut pane_id = None;
    let mut message_id = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                i += 1;
                workspace_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--pane" => {
                i += 1;
                pane_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            other if other.starts_with('-') => return Err(USAGE.to_string()),
            word if message_id.is_none() => {
                message_id = Some(word.parse().map_err(|_| USAGE.to_string())?);
            }
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    let Some(message_id) = message_id else {
        return Err(USAGE.to_string());
    };
    Ok(Command::MailAck {
        workspace_id,
        pane_id,
        message_id,
    })
}

pub(crate) fn resolve_ws(workspace_id: Option<WorkspaceId>) -> Result<WorkspaceId, String> {
    workspace_id
        .or_else(|| {
            std::env::var("ARVINE_WORKSPACE")
                .ok()
                .and_then(|s| s.parse().ok())
        })
        .ok_or_else(|| "specify --workspace or set ARVINE_WORKSPACE".to_string())
}

fn parse_barn_ls(rest: &[&str]) -> Result<Command, String> {
    let mut workspace_id = None;
    let mut json = false;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                i += 1;
                workspace_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--json" => json = true,
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    Ok(Command::BarnLs { workspace_id, json })
}

fn parse_barn_rm(rest: &[&str]) -> Result<Command, String> {
    let mut workspace_id = None;
    let mut key = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                i += 1;
                workspace_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            other if other.starts_with('-') => return Err(USAGE.to_string()),
            word if key.is_none() => key = Some(word.to_string()),
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    let Some(key) = key else {
        return Err(USAGE.to_string());
    };
    Ok(Command::BarnRm { workspace_id, key })
}

fn parse_barn_clear(rest: &[&str]) -> Result<Command, String> {
    let mut workspace_id = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                i += 1;
                workspace_id = Some(
                    rest.get(i)
                        .ok_or_else(|| USAGE.to_string())?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    Ok(Command::BarnClear { workspace_id })
}

fn flag_value<'a>(rest: &[&'a str], i: &mut usize) -> Result<&'a str, String> {
    *i += 1;
    rest.get(*i).copied().ok_or_else(|| USAGE.to_string())
}

fn parse_pane_run(rest: &[&str]) -> Result<Command, String> {
    let split = rest
        .iter()
        .position(|w| *w == "--")
        .ok_or_else(|| USAGE.to_string())?;
    let (flags, tail) = (&rest[..split], &rest[split + 1..]);
    let (program, args) = tail.split_first().ok_or_else(|| USAGE.to_string())?;
    let mut workspace_id = None;
    let mut pane_id = None;
    let mut axis = SplitAxis::Horizontal;
    let mut keep_open = false;
    let mut env = BTreeMap::new();
    let mut i = 0;
    while i < flags.len() {
        match flags[i] {
            "--workspace" => {
                workspace_id = Some(
                    flag_value(flags, &mut i)?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--pane" => {
                pane_id = Some(
                    flag_value(flags, &mut i)?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--right" => axis = SplitAxis::Horizontal,
            "--down" => axis = SplitAxis::Vertical,
            "--keep-open" => keep_open = true,
            "--env" => {
                let (k, v) = flag_value(flags, &mut i)?
                    .split_once('=')
                    .ok_or_else(|| USAGE.to_string())?;
                env.insert(k.to_string(), v.to_string());
            }
            _ => return Err(USAGE.to_string()),
        }
        i += 1;
    }
    Ok(Command::PaneRun {
        workspace_id,
        pane_id,
        axis,
        keep_open,
        env,
        program: (*program).to_string(),
        args: args.iter().map(|a| a.to_string()).collect(),
    })
}

fn parse_pane_wake(rest: &[&str]) -> Result<Command, String> {
    let (mut workspace_id, mut words, mut i) = (None, Vec::new(), 0);
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                workspace_id = Some(
                    flag_value(rest, &mut i)?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                )
            }
            word => words.push(word),
        }
        i += 1;
    }
    let [pane, state] = words[..] else {
        return Err(USAGE.to_string());
    };
    let on = match state {
        "on" => true,
        "off" => false,
        _ => return Err(USAGE.to_string()),
    };
    Ok(Command::PaneWake {
        workspace_id,
        pane_id: pane.parse().map_err(|_| USAGE.to_string())?,
        on,
    })
}

fn parse_pane_send(rest: &[&str]) -> Result<Command, String> {
    let mut workspace_id = None;
    let mut enter = false;
    let mut words = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                workspace_id = Some(
                    flag_value(rest, &mut i)?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--enter" => enter = true,
            other if words.is_empty() && other.starts_with('-') => return Err(USAGE.to_string()),
            word => words.push(word),
        }
        i += 1;
    }
    let (pane, text) = words.split_first().ok_or_else(|| USAGE.to_string())?;
    Ok(Command::PaneSend {
        workspace_id,
        pane_id: pane.parse().map_err(|_| USAGE.to_string())?,
        enter,
        text: text.join(" "),
    })
}

fn parse_pane_tail(rest: &[&str]) -> Result<Command, String> {
    let mut workspace_id = None;
    let mut lines = 40;
    let mut json = false;
    let mut pane_id = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                workspace_id = Some(
                    flag_value(rest, &mut i)?
                        .parse()
                        .map_err(|_| USAGE.to_string())?,
                );
            }
            "--lines" => {
                lines = flag_value(rest, &mut i)?
                    .parse()
                    .map_err(|_| USAGE.to_string())?
            }
            "--json" => json = true,
            other if other.starts_with('-') || pane_id.is_some() => return Err(USAGE.to_string()),
            word => pane_id = Some(word.parse().map_err(|_| USAGE.to_string())?),
        }
        i += 1;
    }
    Ok(Command::PaneTail {
        workspace_id,
        pane_id: pane_id.ok_or_else(|| USAGE.to_string())?,
        lines,
        json,
    })
}

/// Plain tail output: the lines as is, then an ended marker when the pane exited.
fn format_tail(lines: &[String], alive: bool, exit: Option<i32>) -> String {
    let mut out = lines.join("\n");
    if !alive {
        if !out.is_empty() {
            out.push('\n');
        }
        let code = exit.map_or_else(|| "?".to_string(), |c| c.to_string());
        out.push_str(&format!("[ended: exit {code}]"));
    }
    out
}

fn resolve_ws_pane(
    workspace_id: Option<WorkspaceId>,
    pane_id: Option<PaneId>,
) -> Result<(WorkspaceId, PaneId), String> {
    let ws_id = resolve_ws(workspace_id)?;
    let p_id = pane_id
        .or_else(|| {
            std::env::var("ARVINE_PANE")
                .ok()
                .and_then(|s| s.parse().ok())
        })
        .ok_or_else(|| "specify --pane/--from or set ARVINE_PANE".to_string())?;
    Ok((ws_id, p_id))
}

/// Both ids or neither: a half-set or unparsable env keeps the active-pane behaviour.
fn split_target(ws: Option<&str>, pane: Option<&str>) -> (Option<u64>, Option<u64>) {
    match (
        ws.and_then(|s| s.parse().ok()),
        pane.and_then(|s| s.parse().ok()),
    ) {
        (Some(w), Some(p)) => (Some(w), Some(p)),
        _ => (None, None),
    }
}

/// The GUI resolves paths against its own directory, so make them absolute first.
fn abs_path(p: &Path) -> Result<PathBuf, String> {
    std::path::absolute(p).map_err(|e| format!("path {}: {e}", p.display()))
}

pub async fn run_ipc_command(home: &Path, cmd: &Command) -> Result<String, String> {
    if let Command::ShellInit { shell } = cmd {
        return crate::shell_init::snippet(shell).map(str::to_string);
    }
    if matches!(cmd, Command::Skill) {
        return Ok(AGENT_SKILL_MARKDOWN.to_string());
    }
    if let Command::Diff { path } = cmd {
        let dir = match path {
            Some(p) => p.clone(),
            None => std::env::current_dir().map_err(|e| format!("current dir: {e}"))?,
        };
        let summary = inspect_git(&dir)?;
        let branch = summary.branch.as_deref().unwrap_or("(detached)");
        return Ok(format!(
            "branch: {branch} (+{} / -{}, {} files)\n{}",
            summary.insertions,
            summary.deletions,
            summary.files.len(),
            summary.unified_diff
        ));
    }

    let client = IpcClient::from_home(home)?;
    match cmd {
        Command::New {
            name,
            worktree,
            cwd,
        } => {
            let dir = match cwd {
                Some(p) => abs_path(p)?,
                None => std::env::current_dir().map_err(|e| format!("current dir: {e}"))?,
            };
            match client
                .send(&IpcCommand::NewWorkspace {
                    name: name.clone(),
                    cwd: dir,
                    worktree: worktree.clone(),
                })
                .await?
            {
                IpcResponse::WorkspaceCreated {
                    workspace_id,
                    pane_id,
                } => Ok(format!("created workspace {workspace_id} (pane {pane_id})")),
                other => Err(format!("unexpected response: {other:?}")),
            }
        }
        Command::Split { axis } => {
            let (workspace_id, pane_id) = split_target(
                std::env::var("ARVINE_WORKSPACE").ok().as_deref(),
                std::env::var("ARVINE_PANE").ok().as_deref(),
            );
            match client
                .send(&IpcCommand::SplitPane {
                    workspace_id,
                    pane_id,
                    axis: *axis,
                    limits: None,
                })
                .await?
            {
                IpcResponse::PaneCreated {
                    workspace_id,
                    pane_id,
                } => Ok(format!("split workspace {workspace_id} -> pane {pane_id}")),
                other => Err(format!("unexpected response: {other:?}")),
            }
        }
        Command::Ls { json } => match client.send(&IpcCommand::ListWorkspaces).await? {
            IpcResponse::Workspaces { workspaces: list } => {
                if *json {
                    serde_json::to_string_pretty(&list).map_err(|e| e.to_string())
                } else {
                    let mut out = String::new();
                    for ws in list {
                        let branch = ws.worktree_branch.as_deref().unwrap_or("-");
                        let unread = ws
                            .panes
                            .values()
                            .filter(|p| p.notification.is_some())
                            .count();
                        out.push_str(&format!(
                            "[{}] {} (panes: {}, branch: {}, unread: {})\n",
                            ws.id,
                            ws.name,
                            ws.panes.len(),
                            branch,
                            unread
                        ));
                    }
                    Ok(out)
                }
            }
            other => Err(format!("unexpected response: {other:?}")),
        },
        Command::Focus {
            workspace_id,
            pane_id,
        } => {
            client
                .send(&IpcCommand::FocusPane {
                    workspace_id: *workspace_id,
                    pane_id: *pane_id,
                })
                .await?;
            Ok(format!("focused workspace {workspace_id} pane {pane_id}"))
        }
        Command::Close {
            workspace_id,
            pane_id,
        } => {
            client
                .send(&IpcCommand::ClosePane {
                    workspace_id: *workspace_id,
                    pane_id: *pane_id,
                    as_pane: None,
                })
                .await?;
            Ok(format!("closed workspace {workspace_id} pane {pane_id}"))
        }
        Command::Move {
            workspace,
            pane,
            to,
        } => {
            client
                .send(&IpcCommand::MovePane {
                    workspace_id: *workspace,
                    pane_id: *pane,
                    to_workspace: Some(*to),
                    name: None,
                })
                .await?;
            Ok(format!("moved pane {pane} to workspace {to}"))
        }
        Command::Detach {
            workspace,
            pane,
            name,
        } => {
            client
                .send(&IpcCommand::MovePane {
                    workspace_id: *workspace,
                    pane_id: *pane,
                    to_workspace: None,
                    name: name.clone(),
                })
                .await?;
            Ok(format!("detached pane {pane} from workspace {workspace}"))
        }
        Command::Rename { workspace_id, name } => {
            client
                .send(&IpcCommand::RenameWorkspace {
                    workspace_id: *workspace_id,
                    name: name.clone(),
                })
                .await?;
            Ok(format!("renamed workspace {workspace_id}"))
        }
        Command::Notify {
            workspace_id,
            pane_id,
            title,
            body,
        } => {
            let (ws_id, p_id) = resolve_ws_pane(*workspace_id, *pane_id)?;
            client
                .send(&IpcCommand::Notify {
                    workspace_id: ws_id,
                    pane_id: p_id,
                    title: title.clone(),
                    body: body.clone(),
                })
                .await?;
            Ok(format!("notified workspace {ws_id} pane {p_id}"))
        }
        Command::MailSend {
            workspace_id,
            from_pane,
            to,
            subject,
            body,
        } => {
            let (ws_id, from_id) = resolve_ws_pane(*workspace_id, *from_pane)?;
            match client
                .send(&IpcCommand::SendMail {
                    workspace_id: ws_id,
                    from_pane: from_id,
                    to: *to,
                    subject: subject.clone(),
                    body: body.clone(),
                })
                .await?
            {
                IpcResponse::MailSent { message } => {
                    Ok(format!("sent mail #{} in workspace {ws_id}", message.id))
                }
                other => Err(format!("unexpected response: {other:?}")),
            }
        }
        Command::MailInbox {
            workspace_id,
            pane_id,
            unread_only,
            json,
        } => {
            let (ws_id, p_id) = resolve_ws_pane(*workspace_id, *pane_id)?;
            match client
                .send(&IpcCommand::ReadInbox {
                    workspace_id: ws_id,
                    pane_id: p_id,
                    unread_only: *unread_only,
                })
                .await?
            {
                IpcResponse::MailInbox { messages } => {
                    if *json {
                        serde_json::to_string_pretty(&messages).map_err(|e| e.to_string())
                    } else {
                        let mut out = String::new();
                        for msg in messages {
                            let subj = msg.subject.as_deref().unwrap_or("-");
                            out.push_str(&format!(
                                "#{} from:{} [{}] {}\n",
                                msg.id, msg.from_pane, subj, msg.body
                            ));
                        }
                        Ok(out)
                    }
                }
                other => Err(format!("unexpected response: {other:?}")),
            }
        }
        Command::MailAck {
            workspace_id,
            pane_id,
            message_id,
        } => {
            let (ws_id, p_id) = resolve_ws_pane(*workspace_id, *pane_id)?;
            client
                .send(&IpcCommand::AckMail {
                    workspace_id: ws_id,
                    pane_id: p_id,
                    message_id: *message_id,
                })
                .await?;
            Ok(format!("acked mail #{message_id} for pane {p_id}"))
        }
        Command::BarnLs { workspace_id, json } => {
            let ws_id = resolve_ws(*workspace_id)?;
            match client
                .send(&IpcCommand::BarnList {
                    workspace_id: ws_id,
                })
                .await?
            {
                IpcResponse::BarnEntries { entries } => {
                    if *json {
                        serde_json::to_string_pretty(&entries).map_err(|e| e.to_string())
                    } else {
                        let mut out = String::new();
                        for e in entries {
                            out.push_str(&format!("{} (r{}): {}\n", e.key, e.revision, e.value));
                        }
                        Ok(out)
                    }
                }
                other => Err(format!("unexpected response: {other:?}")),
            }
        }
        Command::BarnRm { workspace_id, key } => {
            let ws_id = resolve_ws(*workspace_id)?;
            client
                .send(&IpcCommand::BarnDelete {
                    workspace_id: ws_id,
                    key: key.clone(),
                })
                .await?;
            Ok(format!("removed barn '{key}' in workspace {ws_id}"))
        }
        Command::BarnClear { workspace_id } => {
            let ws_id = resolve_ws(*workspace_id)?;
            match client
                .send(&IpcCommand::BarnClear {
                    workspace_id: ws_id,
                })
                .await?
            {
                IpcResponse::BarnCleared { removed } => Ok(format!(
                    "cleared {removed} barn entries in workspace {ws_id}"
                )),
                other => Err(format!("unexpected response: {other:?}")),
            }
        }
        Command::Board(b) => crate::board_cli::run(&client, b).await,
        Command::PaneRun {
            workspace_id,
            pane_id,
            axis,
            keep_open,
            env,
            program,
            args,
        } => match client
            .send(&IpcCommand::PaneRun {
                workspace_id: *workspace_id,
                pane_id: *pane_id,
                axis: *axis,
                program: program.clone(),
                args: args.clone(),
                env: env.clone(),
                keep_open: *keep_open,
                agent: None,
            })
            .await?
        {
            IpcResponse::PaneCreated {
                workspace_id,
                pane_id,
            } => Ok(format!("ran in workspace {workspace_id} -> pane {pane_id}")),
            other => Err(format!("unexpected response: {other:?}")),
        },
        Command::PaneSend {
            workspace_id,
            pane_id,
            enter,
            text,
        } => match client
            .send(&IpcCommand::PaneSend {
                workspace_id: *workspace_id,
                pane_id: *pane_id,
                text: text.clone(),
                enter: *enter,
                agent: None,
            })
            .await?
        {
            IpcResponse::Ok => Ok(format!("sent to pane {pane_id}")),
            other => Err(format!("unexpected response: {other:?}")),
        },
        Command::PaneWake {
            workspace_id,
            pane_id,
            on,
        } => match client
            .send(&IpcCommand::PaneWake {
                workspace_id: *workspace_id,
                pane_id: *pane_id,
                on: *on,
            })
            .await?
        {
            IpcResponse::Ok => Ok(format!(
                "wake {} for pane {pane_id}",
                if *on { "on" } else { "off" }
            )),
            other => Err(format!("unexpected response: {other:?}")),
        },
        Command::PaneTail {
            workspace_id,
            pane_id,
            lines,
            json,
        } => match client
            .send(&IpcCommand::PaneTail {
                workspace_id: *workspace_id,
                pane_id: *pane_id,
                lines: *lines,
            })
            .await?
        {
            IpcResponse::PaneTail {
                lines,
                alive,
                exit_code,
            } => {
                if *json {
                    serde_json::to_string(&serde_json::json!({
                        "lines": lines, "alive": alive, "exit_code": exit_code
                    }))
                    .map_err(|e| e.to_string())
                } else {
                    Ok(format_tail(&lines, alive, exit_code))
                }
            }
            other => Err(format!("unexpected response: {other:?}")),
        },
        _ => Err("not an IPC command".to_string()),
    }
}

#[cfg(test)]
mod consistency_tests {
    use super::*;

    #[test]
    fn abs_path_makes_relative_absolute() {
        let rel = abs_path(Path::new("sub/dir")).unwrap();
        assert!(rel.is_absolute());
        assert_eq!(rel, std::env::current_dir().unwrap().join("sub/dir"));
        let abs = std::env::current_dir().unwrap();
        assert_eq!(abs_path(&abs).unwrap(), abs);
    }

    #[test]
    fn split_target_needs_both_valid_ids() {
        assert_eq!(split_target(Some("2"), Some("5")), (Some(2), Some(5)));
        assert_eq!(split_target(Some("2"), None), (None, None));
        assert_eq!(split_target(None, Some("5")), (None, None));
        assert_eq!(split_target(Some("x"), Some("5")), (None, None));
    }

    fn p(s: &[&str]) -> Result<Command, String> {
        parse_args(&s.iter().map(|x| x.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn move_and_detach_parse() {
        assert_eq!(
            p(&["move", "1", "2", "--to", "3"]),
            Ok(Command::Move {
                workspace: 1,
                pane: 2,
                to: 3
            })
        );
        assert_eq!(
            p(&["detach", "1", "2"]),
            Ok(Command::Detach {
                workspace: 1,
                pane: 2,
                name: None
            })
        );
        assert_eq!(
            p(&["detach", "1", "2", "--name", "my work"]),
            Ok(Command::Detach {
                workspace: 1,
                pane: 2,
                name: Some("my work".to_string())
            })
        );
    }

    #[test]
    fn move_and_detach_errors() {
        for bad in [
            &["move", "1", "2"][..],
            &["move", "1", "2", "--to"],
            &["move", "1", "2", "--to", "x"],
            &["move", "a", "2", "--to", "3"],
            &["detach", "1"],
            &["detach", "1", "x"],
            &["detach", "1", "2", "--name"],
        ] {
            assert_eq!(p(bad), Err(USAGE.to_string()), "{bad:?}");
        }
    }

    #[test]
    fn hook_gate_routing() {
        assert_eq!(p(&["hook"]), Ok(Command::Hook { json: false }));
        assert_eq!(p(&["hook", "--json"]), Ok(Command::Hook { json: true }));
        let g = |json, wait_ms| {
            Ok(Command::HookGate {
                json,
                wait_ms,
                check: "cargo test".to_string(),
            })
        };
        let c = "cargo test";
        assert_eq!(p(&["hook", "--gate", "--check", c]), g(false, None));
        assert_eq!(
            p(&["hook", "--gate", "--check", c, "--json"]),
            g(true, None)
        );
        assert_eq!(
            p(&["hook", "--gate", "--check", c, "--wait", "45s"]),
            g(false, Some(45000))
        );
        assert_eq!(
            p(&["hook", "--wait", "2m", "--gate", "--json", "--check", c]),
            g(true, Some(120000))
        );
    }

    #[test]
    fn mcp_routing() {
        use crate::mcp::{McpOptions, Tier};
        assert_eq!(p(&["mcp"]), Ok(Command::Mcp(McpOptions::default())));
        assert_eq!(
            p(&["mcp", "--tools", "layout"]),
            Ok(Command::Mcp(McpOptions {
                tools: Tier::Layout,
                ..McpOptions::default()
            }))
        );
        assert!(p(&["mcp", "--tools", "launch"]).is_ok());
        assert!(p(&["mcp", "--tools", "all", "--allow", "claude {prompt}"]).is_ok());
        assert!(p(&["mcp", "--allow", "claude"]).is_err());
        assert!(p(&["mcp", "x"]).is_err());
    }

    #[test]
    fn board_and_digest_routing() {
        assert!(matches!(p(&["board", "ls"]), Ok(Command::Board(_))));
        assert_eq!(p(&["hook", "--digest"]), Ok(Command::HookDigest));
        assert!(p(&["barn", "set", "k", "v"]).is_err());
    }

    #[test]
    fn hook_mail_routing() {
        assert_eq!(p(&["hook", "--mail"]), Ok(Command::HookMail));
        assert_eq!(p(&["hook", "--mail", "--json"]), Ok(Command::HookMail));
        assert_eq!(p(&["hook"]), Ok(Command::Hook { json: false }));
    }

    #[test]
    fn hook_gate_errors() {
        let need = Err("hook --gate needs --check <command>".to_string());
        assert_eq!(p(&["hook", "--gate"]), need);
        assert_eq!(p(&["hook", "--gate", "--check"]), need);
        assert!(p(&["hook", "--gate", "--check", "x", "--wait", "bogus"]).is_err());
        assert!(p(&["hook", "--gate", "--check", "x", "--wait"]).is_err());
    }

    #[test]
    fn wait_duration_forms() {
        assert_eq!(parse_wait_ms("5"), Ok(5000));
        assert_eq!(parse_wait_ms("5s"), Ok(5000));
        assert_eq!(parse_wait_ms("250ms"), Ok(250));
        assert_eq!(parse_wait_ms("2m"), Ok(120_000));
        for bad in [
            "",
            "s",
            "ms",
            "1 s",
            "-1",
            "1h",
            "1.5s",
            "abc",
            "99999999999999999999s",
        ] {
            assert!(parse_wait_ms(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn mail_send_pane_alias_and_dup() {
        assert!(p(&["mail", "send", "--pane", "2", "--to", "3", "hi"]).is_ok());
        assert!(p(&["mail", "send", "--from", "2", "--pane", "2", "--to", "3", "hi"]).is_err());
    }

    fn pane_id(s: &str) -> PaneId {
        s.parse().unwrap()
    }

    #[test]
    fn pane_run_defaults_and_flags() {
        let Ok(Command::PaneRun {
            axis,
            keep_open,
            env,
            program,
            args,
            workspace_id,
            pane_id: pid,
        }) = p(&["pane", "run", "--", "cargo", "test", "-p", "x"])
        else {
            panic!("parse failed");
        };
        assert_eq!(axis, SplitAxis::Horizontal);
        assert!(!keep_open && env.is_empty() && workspace_id.is_none() && pid.is_none());
        assert_eq!(program, "cargo");
        assert_eq!(args, ["test", "-p", "x"]);

        let Ok(Command::PaneRun {
            axis,
            keep_open,
            env,
            pane_id: pid,
            ..
        }) = p(&[
            "pane",
            "run",
            "--down",
            "--keep-open",
            "--pane",
            "2",
            "--env",
            "A=1",
            "--env",
            "B=x=y",
            "--",
            "sh",
        ])
        else {
            panic!("parse failed");
        };
        assert_eq!(axis, SplitAxis::Vertical);
        assert!(keep_open);
        assert_eq!(pid, Some(pane_id("2")));
        assert_eq!(env.get("A").map(String::as_str), Some("1"));
        assert_eq!(env.get("B").map(String::as_str), Some("x=y"));
    }

    #[test]
    fn pane_run_rejects_bad_input() {
        assert!(p(&["pane", "run"]).is_err());
        assert!(p(&["pane", "run", "--"]).is_err());
        assert!(p(&["pane", "run", "cargo"]).is_err());
        assert!(p(&["pane", "run", "--env", "NOEQ", "--", "sh"]).is_err());
        assert!(p(&["pane", "run", "--env"]).is_err());
        assert!(p(&["pane", "run", "--bogus", "--", "sh"]).is_err());
        assert!(p(&["pane", "run", "--pane", "zz", "--", "sh"]).is_err());
    }

    #[test]
    fn pane_send_parses() {
        let Ok(Command::PaneSend {
            pane_id: pid,
            enter,
            text,
            ..
        }) = p(&["pane", "send", "3", "hello", "big", "world"])
        else {
            panic!("parse failed");
        };
        assert_eq!(
            (pid, enter, text.as_str()),
            (pane_id("3"), false, "hello big world")
        );
        let Ok(Command::PaneSend { enter, text, .. }) = p(&["pane", "send", "--enter", "3", "ls"])
        else {
            panic!("parse failed");
        };
        assert!(enter);
        assert_eq!(text, "ls");
        assert!(p(&["pane", "send"]).is_err());
        assert!(p(&["pane", "send", "x", "hi"]).is_err());
    }

    #[test]
    fn pane_wake_parses() {
        let Ok(Command::PaneWake {
            workspace_id,
            pane_id: pid,
            on,
        }) = p(&["pane", "wake", "--workspace", "2", "3", "on"])
        else {
            panic!("parse failed");
        };
        assert_eq!(
            (workspace_id.is_some(), pid, on),
            (true, pane_id("3"), true)
        );
        let Ok(Command::PaneWake { on, .. }) = p(&["pane", "wake", "3", "off"]) else {
            panic!("parse failed");
        };
        assert!(!on);
        assert!(p(&["pane", "wake", "3"]).is_err());
        assert!(p(&["pane", "wake", "3", "maybe"]).is_err());
        assert!(p(&["pane", "wake", "x", "on"]).is_err());
        assert!(p(&["pane", "wake", "3", "on", "extra"]).is_err());
    }

    #[test]
    fn pane_tail_parses() {
        let Ok(Command::PaneTail {
            lines,
            json,
            pane_id: pid,
            ..
        }) = p(&["pane", "tail", "4"])
        else {
            panic!("parse failed");
        };
        assert_eq!((lines, json, pid), (40, false, pane_id("4")));
        let Ok(Command::PaneTail { lines, json, .. }) =
            p(&["pane", "tail", "--lines", "5", "--json", "4"])
        else {
            panic!("parse failed");
        };
        assert_eq!((lines, json), (5, true));
        assert!(p(&["pane", "tail"]).is_err());
        assert!(p(&["pane", "tail", "bad"]).is_err());
        assert!(p(&["pane", "tail", "--lines", "x", "4"]).is_err());
    }

    #[test]
    fn format_tail_cases() {
        let l = vec!["a".to_string(), "b".to_string()];
        assert_eq!(format_tail(&l, true, None), "a\nb");
        assert_eq!(format_tail(&l, false, Some(2)), "a\nb\n[ended: exit 2]");
        assert_eq!(format_tail(&[], false, None), "[ended: exit ?]");
    }

    #[test]
    fn diff_rejects_flag_like_path() {
        assert!(p(&["diff", "--bogus"]).is_err());
        assert!(p(&["diff", "src"]).is_ok());
    }
}
