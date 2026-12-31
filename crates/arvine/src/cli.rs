use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use arvine_mux::git::inspect_git;
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, Place};
use arvine_mux::workspace::{NoticeKind, PaneId, SplitAxis, WorkspaceId};

use crate::repo_files::split_line;

const USAGE: &str = "usage: arvine | arvine new [name] [--worktree <slug>] [--cwd <dir>] | arvine split [--right|--down] | arvine ls [--json] | arvine focus <ws> <pane> | arvine close <ws> <pane> | arvine move <ws> <pane> --to <ws> | arvine move <ws> <pane> --left-of|--right-of|--above|--below|--swap-with <pane> | arvine detach <ws> <pane> [--name <n>] | arvine rename <ws> <name> | arvine notify [--workspace <ws>] [--pane <pane>] [--title <t>] [--kind needs-input|finished] <body> | arvine pane run [--workspace <ws>] [--pane <pane>] [--right|--down] [--keep-open] [--env K=V]... -- <program> [args...] | arvine pane send [--workspace <ws>] [--enter] <pane> <text>... | arvine pane tail [--workspace <ws>] [--lines <n>] [--json] <pane> | arvine pane wait [--workspace <ws>] (--ended | --text <text> | --quiet <seconds>) [--timeout <seconds>] <pane> | arvine pane key [--workspace <ws>] <pane> <key>... | arvine events [--pane <pane>] | arvine diff [path] | arvine open [--] <file>[:<line>] | arvine hook [--json] | arvine hook --gate --check <command> [--wait <t>] [--json] | arvine mcp [--tools base|read|layout|launch|all] [--max-panes N] [--max-depth N] [--allow <program>]... | arvine skill | arvine shell-init <bash|zsh|fish|powershell>";

pub const AGENT_SKILL_MARKDOWN: &str = r#"---
name: arvine-tools
description: Coordinate multi-pane agent work inside arvine using split controls, notifications, pane tail and git diff tools.
---

# arvine Agent Tools

Every pane spawned by `arvine` receives `ARVINE_HOME`, `ARVINE_WORKSPACE`, and `ARVINE_PANE`. Use the `arvine` CLI directly from your shell to coordinate with sibling panes in the same workspace.

## Workspace & Git Overview
- List workspaces and panes: `arvine ls --json`
- Split active pane: `arvine split --right` or `arvine split --down`
- Notify user with unread ring: `arvine notify --title Done --kind finished "Tests passed"` (`--kind needs-input` when you are waiting on them)
- Inspect staged + unstaged git diff: `arvine diff`
- Or use the arvine MCP tools (`arvine mcp`, optional `--tools base|read|layout|launch|all` tiers) if your agent has them registered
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
    Place {
        workspace: WorkspaceId,
        pane: PaneId,
        target: PaneId,
        place: Place,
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
        kind: Option<NoticeKind>,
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
    PaneWait(crate::pane_wait::PaneWait),
    PaneKey(crate::pane_key::PaneKey),
    PaneTail {
        workspace_id: Option<WorkspaceId>,
        pane_id: PaneId,
        lines: usize,
        json: bool,
    },
    Events {
        pane: Option<PaneId>,
    },
    Diff {
        path: Option<PathBuf>,
    },
    /// `file` as typed; it may end in ":line".
    Open {
        file: String,
    },
    Hook {
        json: bool,
    },
    Mcp(crate::mcp::McpOptions),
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
        ["move", ws, pane, flag, target] => Ok(Command::Place {
            workspace: ws.parse().map_err(|_| USAGE.to_string())?,
            pane: pane.parse().map_err(|_| USAGE.to_string())?,
            target: target.parse().map_err(|_| USAGE.to_string())?,
            place: match *flag {
                "--left-of" => Place::LeftOf,
                "--right-of" => Place::RightOf,
                "--above" => Place::Above,
                "--below" => Place::Below,
                "--swap-with" => Place::SwapWith,
                _ => return Err(USAGE.to_string()),
            },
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
        ["pane", "run", rest @ ..] => parse_pane_run(rest),
        ["pane", "send", rest @ ..] => parse_pane_send(rest),
        ["pane", "tail", rest @ ..] => parse_pane_tail(rest),
        ["pane", "wait", rest @ ..] => crate::pane_wait::parse(rest)
            .map(Command::PaneWait)
            .ok_or_else(|| USAGE.to_string()),
        ["pane", "key", rest @ ..] => crate::pane_key::parse(rest)
            .map(Command::PaneKey)
            .map_err(|why| format!("{why}\n{USAGE}")),
        ["events"] => Ok(Command::Events { pane: None }),
        ["events", "--pane", pane] => Ok(Command::Events {
            pane: Some(pane.parse().map_err(|_| USAGE.to_string())?),
        }),
        ["diff"] => Ok(Command::Diff { path: None }),
        ["diff", p] if !p.starts_with("--") => Ok(Command::Diff {
            path: Some(PathBuf::from(p)),
        }),
        ["open", "--", file] if !file.is_empty() => Ok(Command::Open {
            file: (*file).to_string(),
        }),
        ["open", file] if !file.is_empty() && !file.starts_with('-') => Ok(Command::Open {
            file: (*file).to_string(),
        }),
        ["hook", rest @ ..] if rest.contains(&"--gate") => parse_hook_gate(rest),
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
    let mut kind = None;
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
            "--kind" => {
                kind = Some(match flag_value(rest, &mut i)? {
                    "needs-input" => NoticeKind::NeedsInput,
                    "finished" => NoticeKind::Finished,
                    _ => return Err(USAGE.to_string()),
                });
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
        kind,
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
        Command::Place {
            workspace,
            pane,
            target,
            place,
        } => {
            client
                .send(&IpcCommand::PlacePane {
                    workspace_id: *workspace,
                    pane_id: *pane,
                    target: *target,
                    place: *place,
                })
                .await?;
            let relation = match place {
                Place::LeftOf => "left of",
                Place::RightOf => "right of",
                Place::Above => "above",
                Place::Below => "below",
                Place::SwapWith => return Ok(format!("swapped pane {pane} and pane {target}")),
            };
            Ok(format!("pane {pane} is {relation} pane {target}"))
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
            kind,
        } => {
            let (ws_id, p_id) = resolve_ws_pane(*workspace_id, *pane_id)?;
            client
                .send(&IpcCommand::Notify {
                    workspace_id: ws_id,
                    pane_id: p_id,
                    title: title.clone(),
                    body: body.clone(),
                    kind: *kind,
                })
                .await?;
            Ok(format!("notified workspace {ws_id} pane {p_id}"))
        }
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
        Command::PaneWait(wait) => crate::pane_wait::run(&client, wait).await,
        Command::Events { pane } => crate::events::run(&client, *pane).await,
        Command::PaneKey(key) => crate::pane_key::run(&client, key).await,
        Command::Open { file } => {
            // A file whose own name ends in ":12" is that file, not line 12 of another.
            // Windows allows no ":" in a name: there it would read a stream, or "C:12" as a drive.
            let (name, line) = if !cfg!(windows) && Path::new(file).is_file() {
                (file.as_str(), None)
            } else {
                split_line(file)
            };
            let pane_id = std::env::var("ARVINE_PANE")
                .ok()
                .and_then(|s| s.parse().ok());
            match client
                .send(&IpcCommand::ShowFile {
                    path: abs_path(Path::new(name))?,
                    line,
                    pane_id,
                })
                .await?
            {
                IpcResponse::Ok => Ok(format!("opened {name}")),
                other => Err(format!("unexpected response: {other:?}")),
            }
        }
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
    fn mcp_usage_lists_every_tier() {
        let tiers = "base|read|layout|launch|all";
        for tier in tiers.split('|') {
            assert!(p(&["mcp", "--tools", tier]).is_ok(), "{tier}");
        }
        let readme = include_str!("../../../README.md");
        for text in [USAGE, AGENT_SKILL_MARKDOWN, readme] {
            assert!(text.contains(tiers));
        }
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
    fn removed_commands_are_rejected_or_lenient() {
        for gone in [
            &["board", "ls"][..],
            &["mail", "inbox"],
            &["barn", "ls"],
            &["pane", "wake", "3", "on"],
        ] {
            assert_eq!(p(gone), Err(USAGE.to_string()), "{gone:?}");
        }
        // hook stays lenient: the retired --mail and --digest flags are plain hook calls.
        for flags in [&["hook", "--mail"][..], &["hook", "--digest"]] {
            assert_eq!(p(flags), Ok(Command::Hook { json: false }), "{flags:?}");
        }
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
