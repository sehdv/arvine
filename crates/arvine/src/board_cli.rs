//! `arvine board` commands: shared notes and discussion for a workspace.

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardCommand {
    Set {
        workspace_id: Option<u64>,
        author_pane: Option<u64>,
        pinned: bool,
        key: String,
        text: String,
    },
    Reply {
        workspace_id: Option<u64>,
        author_pane: Option<u64>,
        key: String,
        text: String,
    },
    Show {
        workspace_id: Option<u64>,
        json: bool,
        key: String,
    },
    Ls {
        workspace_id: Option<u64>,
        json: bool,
    },
    Rm {
        workspace_id: Option<u64>,
        key: String,
    },
    Clear {
        workspace_id: Option<u64>,
    },
    Digest {
        workspace_id: Option<u64>,
    },
}

fn usage(verb: &str) -> String {
    match verb {
        "set" => "usage: arvine board set [--workspace <ws>] [--pane <pane>] [--pin] <key> <text>",
        "reply" => "usage: arvine board reply [--workspace <ws>] [--pane <pane>] <key> <text>",
        "show" => "usage: arvine board show [--workspace <ws>] [--json] <key>",
        "ls" => "usage: arvine board ls [--workspace <ws>] [--json]",
        "rm" => "usage: arvine board rm [--workspace <ws>] <key>",
        "clear" => "usage: arvine board clear [--workspace <ws>]",
        "digest" => "usage: arvine board digest [--workspace <ws>]",
        _ => "usage: arvine board <set|reply|show|ls|rm|clear|digest> ...",
    }
    .to_string()
}

pub fn parse(rest: &[&str]) -> Result<BoardCommand, String> {
    let verb = *rest.first().ok_or_else(|| usage(""))?;
    if !["set", "reply", "show", "ls", "rm", "clear", "digest"].contains(&verb) {
        return Err(usage(""));
    }
    let u = || usage(verb);
    let mut workspace_id = None;
    let mut author_pane = None;
    let mut pinned = false;
    let mut json = false;
    let mut i = 1;
    let mut key = None;
    while i < rest.len() {
        match rest[i] {
            "--workspace" => {
                i += 1;
                workspace_id = Some(rest.get(i).and_then(|s| s.parse().ok()).ok_or_else(u)?);
            }
            "--pane" => {
                i += 1;
                author_pane = Some(rest.get(i).and_then(|s| s.parse().ok()).ok_or_else(u)?);
            }
            "--pin" => pinned = true,
            "--json" => json = true,
            o if o.starts_with('-') => return Err(u()),
            k => {
                key = Some(k.to_string());
                i += 1;
                break;
            }
        }
        i += 1;
    }
    let text = rest.get(i..).unwrap_or(&[]).join(" ");
    let need_key = || key.clone().ok_or_else(u);
    let need_text = || {
        if text.trim().is_empty() {
            Err(u())
        } else {
            Ok(text.clone())
        }
    };
    match verb {
        "set" => Ok(BoardCommand::Set {
            workspace_id,
            author_pane,
            pinned,
            key: need_key()?,
            text: need_text()?,
        }),
        "reply" => Ok(BoardCommand::Reply {
            workspace_id,
            author_pane,
            key: need_key()?,
            text: need_text()?,
        }),
        "show" if text.is_empty() => Ok(BoardCommand::Show {
            workspace_id,
            json,
            key: need_key()?,
        }),
        "rm" if text.is_empty() => Ok(BoardCommand::Rm {
            workspace_id,
            key: need_key()?,
        }),
        "ls" if key.is_none() => Ok(BoardCommand::Ls { workspace_id, json }),
        "clear" if key.is_none() => Ok(BoardCommand::Clear { workspace_id }),
        "digest" if key.is_none() => Ok(BoardCommand::Digest { workspace_id }),
        _ => Err(u()),
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("")
}

fn pane_str(p: Option<u64>) -> String {
    p.map_or("?".to_string(), |p| p.to_string())
}

pub async fn run(client: &IpcClient, cmd: &BoardCommand) -> Result<String, String> {
    // ARVINE_PANE only counts when the caller's workspace is the target one.
    let env_pane = |ws: u64| {
        let env_ws = std::env::var("ARVINE_WORKSPACE")
            .ok()
            .and_then(|s| s.parse::<u64>().ok());
        if env_ws != Some(ws) {
            return None;
        }
        std::env::var("ARVINE_PANE")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
    };
    let unexpected = |other: IpcResponse| Err(format!("unexpected response: {other:?}"));
    match cmd {
        BoardCommand::Set {
            workspace_id,
            author_pane,
            pinned,
            key,
            text,
        } => {
            let ws = crate::cli::resolve_ws(*workspace_id)?;
            let resp = client
                .send(&IpcCommand::WhiteboardSet {
                    workspace_id: ws,
                    key: key.clone(),
                    text: arvine_feed::redact(text),
                    author_pane: author_pane.or_else(|| env_pane(ws)),
                    pinned: *pinned,
                })
                .await?;
            match resp {
                IpcResponse::WhiteboardNote { note } => Ok(format!(
                    "set note '{}' (r{}) in workspace {ws}",
                    note.key, note.revision
                )),
                other => unexpected(other),
            }
        }
        BoardCommand::Reply {
            workspace_id,
            author_pane,
            key,
            text,
        } => {
            let ws = crate::cli::resolve_ws(*workspace_id)?;
            let resp = client
                .send(&IpcCommand::WhiteboardReply {
                    workspace_id: ws,
                    key: key.clone(),
                    text: arvine_feed::redact(text),
                    author_pane: author_pane.or_else(|| env_pane(ws)),
                })
                .await?;
            match resp {
                IpcResponse::WhiteboardNote { note } => Ok(format!(
                    "replied to '{}' ({} replies) in workspace {ws}",
                    note.key,
                    note.replies.len()
                )),
                other => unexpected(other),
            }
        }
        BoardCommand::Show {
            workspace_id,
            json,
            key,
        } => {
            let ws = crate::cli::resolve_ws(*workspace_id)?;
            let resp = client
                .send(&IpcCommand::WhiteboardGet {
                    workspace_id: ws,
                    key: key.clone(),
                })
                .await?;
            match resp {
                IpcResponse::WhiteboardNote { note } => {
                    if *json {
                        return serde_json::to_string(&note).map_err(|e| e.to_string());
                    }
                    let mut out = format!(
                        "{} (r{}, pane {})\n{}",
                        note.key,
                        note.revision,
                        pane_str(note.author_pane),
                        note.text
                    );
                    for r in &note.replies {
                        out.push_str(&format!(
                            "\n  reply from pane {}: {}",
                            pane_str(r.author_pane),
                            r.text
                        ));
                    }
                    Ok(out)
                }
                other => unexpected(other),
            }
        }
        BoardCommand::Ls { workspace_id, json } => {
            let ws = crate::cli::resolve_ws(*workspace_id)?;
            let resp = client
                .send(&IpcCommand::WhiteboardList { workspace_id: ws })
                .await?;
            match resp {
                IpcResponse::WhiteboardNotes { notes } => {
                    if *json {
                        return serde_json::to_string(&notes).map_err(|e| e.to_string());
                    }
                    let lines: Vec<String> = notes
                        .iter()
                        .map(|n| {
                            format!(
                                "{}{} (r{}, {} replies): {}",
                                if n.pinned { "[pin] " } else { "" },
                                n.key,
                                n.revision,
                                n.replies.len(),
                                first_line(&n.text)
                            )
                        })
                        .collect();
                    Ok(lines.join("\n"))
                }
                other => unexpected(other),
            }
        }
        BoardCommand::Rm { workspace_id, key } => {
            let ws = crate::cli::resolve_ws(*workspace_id)?;
            match client
                .send(&IpcCommand::WhiteboardDelete {
                    workspace_id: ws,
                    key: key.clone(),
                })
                .await?
            {
                IpcResponse::Ok => Ok(format!("removed note '{key}' in workspace {ws}")),
                other => unexpected(other),
            }
        }
        BoardCommand::Clear { workspace_id } => {
            let ws = crate::cli::resolve_ws(*workspace_id)?;
            match client
                .send(&IpcCommand::WhiteboardClear { workspace_id: ws })
                .await?
            {
                IpcResponse::WhiteboardCleared { removed } => {
                    Ok(format!("cleared {removed} notes in workspace {ws}"))
                }
                other => unexpected(other),
            }
        }
        BoardCommand::Digest { workspace_id } => {
            let ws = crate::cli::resolve_ws(*workspace_id)?;
            match client
                .send(&IpcCommand::WhiteboardDigest { workspace_id: ws })
                .await?
            {
                IpcResponse::WhiteboardDigest { text } => Ok(text),
                other => unexpected(other),
            }
        }
    }
}
