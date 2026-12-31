//! `arvine events`: asks for all workspaces again and again and prints one JSON line per change.
//!
//! Known limit: a change that comes and goes between two looks is not seen.

use std::collections::BTreeMap;
use std::future::Future;
use std::io::{ErrorKind, Write};
use std::time::Duration;

use arvine_feed::redact;
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse};
use arvine_mux::workspace::{AgentKind, Notification, PaneId, Workspace, WorkspaceId};
use serde_json::{json, Value};

const POLL: Duration = Duration::from_millis(250);

/// What a line may show of a pane, already redacted.
struct Seen {
    workspace: WorkspaceId,
    title: String,
    agent: Option<AgentKind>,
    cwd: String,
    notification: Option<Notification>,
    alive: bool,
}

fn seen(list: &[Workspace], only: Option<PaneId>) -> BTreeMap<PaneId, Seen> {
    list.iter()
        .flat_map(|ws| ws.panes.values().map(move |p| (ws.id, p)))
        .filter(|(_, p)| only.is_none_or(|id| p.id == id))
        .map(|(workspace, p)| {
            let notification = p.notification.as_ref().map(|n| Notification {
                title: n.title.as_deref().map(redact),
                body: redact(&n.body),
                kind: n.kind,
            });
            let pane = Seen {
                workspace,
                title: redact(&p.title),
                agent: p.agent,
                cwd: redact(&p.cwd.to_string_lossy()),
                notification,
                alive: p.alive,
            };
            (p.id, pane)
        })
        .collect()
}

fn line(event: &str, pane: PaneId, workspace: WorkspaceId, mut fields: Value) -> Value {
    fields["event"] = json!(event);
    fields["pane"] = json!(pane);
    fields["workspace"] = json!(workspace);
    fields
}

/// The lines that lead from one look to the next: closed panes first, then by pane id.
pub fn changes(before: &[Workspace], after: &[Workspace], only: Option<PaneId>) -> Vec<Value> {
    let (old, new) = (seen(before, only), seen(after, only));
    let mut lines: Vec<Value> = old
        .iter()
        .filter(|(id, _)| !new.contains_key(id))
        .map(|(id, p)| line("closed", *id, p.workspace, json!({})))
        .collect();
    for (&id, p) in &new {
        let mut add = |event, fields| lines.push(line(event, id, p.workspace, fields));
        let Some(was) = old.get(&id) else {
            let fields = json!({"title": p.title, "agent": p.agent, "cwd": p.cwd,
                "notification": p.notification, "alive": p.alive});
            add("open", fields);
            continue;
        };
        if was.workspace != p.workspace {
            add("moved", json!({}));
        }
        if was.title != p.title {
            add("title", json!({"title": p.title}));
        }
        if was.agent != p.agent {
            add("agent", json!({"agent": p.agent}));
        }
        if was.cwd != p.cwd {
            add("folder", json!({"cwd": p.cwd}));
        }
        if was.notification != p.notification {
            let event = match p.notification {
                Some(_) => "notice",
                None => "notice_cleared",
            };
            add(event, json!({"notification": p.notification}));
        }
        if was.alive != p.alive {
            // A pane runs again when its ended program makes way for a shell.
            let event = if p.alive { "started" } else { "exited" };
            add(event, json!({"alive": p.alive}));
        }
    }
    lines
}

/// The loop. `ask` is one look at all workspaces. Ends with `Ok` when the reader closes or the one
/// pane asked for is gone, and with `Err` when two looks in a row fail.
pub async fn follow<A, S>(
    only: Option<PaneId>,
    mut ask: impl FnMut() -> A,
    mut sleep: impl FnMut(Duration) -> S,
    out: &mut impl Write,
) -> Result<(), String>
where
    A: Future<Output = Result<Vec<Workspace>, String>>,
    S: Future<Output = ()>,
{
    let mut before: Option<Vec<Workspace>> = None;
    let mut failed = false;
    loop {
        match ask().await {
            Err(why) if failed => return Err(why),
            Err(_) => failed = true,
            Ok(now) => {
                failed = false;
                let has = |id| now.iter().any(|ws| ws.panes.contains_key(&id));
                if let Some(id) = only.filter(|&id| before.is_none() && !has(id)) {
                    return Err(format!("pane {id} not found"));
                }
                for line in changes(before.as_deref().unwrap_or_default(), &now, only) {
                    // A closed reader is only noticed here, so a quiet app keeps the command
                    // running until the next change.
                    match writeln!(out, "{line}").and_then(|()| out.flush()) {
                        Ok(()) => {}
                        Err(e) if e.kind() == ErrorKind::BrokenPipe => return Ok(()),
                        Err(e) => return Err(format!("write events: {e}")),
                    }
                }
                if only.is_some_and(|id| !has(id)) {
                    return Ok(());
                }
                before = Some(now);
            }
        }
        sleep(POLL).await;
    }
}

/// Follows the running window and writes to stdout.
pub(crate) async fn run(client: &IpcClient, only: Option<PaneId>) -> Result<String, String> {
    let ask = || async move {
        match client.send(&IpcCommand::ListWorkspaces).await? {
            IpcResponse::Workspaces { workspaces } => Ok(workspaces),
            other => Err(format!("unexpected response: {other:?}")),
        }
    };
    follow(only, ask, tokio::time::sleep, &mut std::io::stdout()).await?;
    Ok(String::new())
}
