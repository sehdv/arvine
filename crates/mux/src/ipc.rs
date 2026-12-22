use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use crate::approval::{Approvals, Decision};
use crate::barn::BarnEntry;
use crate::git::allocate_worktree;
use crate::mailbox::{MailMessage, MailRecipient, MessageId};
use crate::pane_io::PaneIo;
use crate::whiteboard::WhiteboardNote;
use crate::workspace::{
    AgentLimits, LaunchSpec, MoveTarget, PaneId, SplitAxis, Workspace, WorkspaceId,
    WorkspaceManager,
};

/// Set when an agent (through the MCP server) asks for a launch; the GUI must confirm it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRun {
    pub limits: AgentLimits,
    pub as_pane: PaneId,
    /// Full allowlist entry text, the key of a session grant.
    pub entry: String,
    /// Full command line shown to the human.
    pub command: String,
}

/// Set when an agent types into a pane it launched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSend {
    pub as_pane: PaneId,
}

/// How long a launch waits for the human.
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
const AGENT_SEND_MAX: usize = 8192;
const NOTICE_MAX: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcCommand {
    NewWorkspace {
        name: String,
        cwd: PathBuf,
        worktree: Option<String>,
    },
    SplitPane {
        workspace_id: Option<WorkspaceId>,
        pane_id: Option<PaneId>,
        axis: SplitAxis,
        #[serde(default)]
        limits: Option<AgentLimits>,
    },
    PaneRun {
        workspace_id: Option<WorkspaceId>,
        pane_id: Option<PaneId>,
        axis: SplitAxis,
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        #[serde(default)]
        keep_open: bool,
        #[serde(default)]
        agent: Option<AgentRun>,
    },
    PaneSend {
        workspace_id: Option<WorkspaceId>,
        pane_id: PaneId,
        text: String,
        enter: bool,
        #[serde(default)]
        agent: Option<AgentSend>,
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
    },
    ListWorkspaces,
    FocusPane {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
    },
    ClosePane {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
        #[serde(default)]
        as_pane: Option<PaneId>,
    },
    RenameWorkspace {
        workspace_id: WorkspaceId,
        name: String,
    },
    Notify {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
        title: Option<String>,
        body: String,
    },
    SendMail {
        workspace_id: WorkspaceId,
        from_pane: PaneId,
        to: MailRecipient,
        subject: Option<String>,
        body: String,
    },
    ReadInbox {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
        unread_only: bool,
    },
    TakeMail {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
        #[serde(default)]
        max_bytes: Option<usize>,
    },
    AckMail {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
        message_id: MessageId,
    },
    BarnList {
        workspace_id: WorkspaceId,
    },
    BarnDelete {
        workspace_id: WorkspaceId,
        key: String,
    },
    BarnClear {
        workspace_id: WorkspaceId,
    },
    FeedPost {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
        value: String,
    },
    WhiteboardSet {
        workspace_id: WorkspaceId,
        key: String,
        text: String,
        #[serde(default)]
        author_pane: Option<PaneId>,
        #[serde(default)]
        pinned: bool,
    },
    WhiteboardReply {
        workspace_id: WorkspaceId,
        key: String,
        text: String,
        #[serde(default)]
        author_pane: Option<PaneId>,
    },
    WhiteboardGet {
        workspace_id: WorkspaceId,
        key: String,
    },
    WhiteboardList {
        workspace_id: WorkspaceId,
    },
    WhiteboardDelete {
        workspace_id: WorkspaceId,
        key: String,
    },
    WhiteboardClear {
        workspace_id: WorkspaceId,
    },
    WhiteboardDigest {
        workspace_id: WorkspaceId,
    },
    /// `to_workspace` None detaches the pane into a new workspace named `name`.
    MovePane {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
        to_workspace: Option<WorkspaceId>,
        name: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum IpcResponse {
    WorkspaceCreated {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
    },
    PaneCreated {
        workspace_id: WorkspaceId,
        pane_id: PaneId,
    },
    Workspaces {
        workspaces: Vec<Workspace>,
    },
    MailSent {
        message: MailMessage,
    },
    MailInbox {
        messages: Vec<MailMessage>,
    },
    BarnEntry {
        entry: BarnEntry,
    },
    BarnEntries {
        entries: Vec<BarnEntry>,
    },
    BarnCleared {
        removed: usize,
    },
    WhiteboardNote {
        note: WhiteboardNote,
    },
    WhiteboardNotes {
        notes: Vec<WhiteboardNote>,
    },
    WhiteboardCleared {
        removed: usize,
    },
    WhiteboardDigest {
        text: String,
    },
    PaneTail {
        lines: Vec<String>,
        alive: bool,
        exit_code: Option<i32>,
    },
    Ok,
    Error {
        message: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct WireRequest {
    key: String,
    command: IpcCommand,
}

#[derive(Debug, Serialize, Deserialize)]
struct IpcInfo {
    addr: String,
    key: String,
}

pub struct IpcServer {
    addr: SocketAddr,
    key: String,
    handle: JoinHandle<()>,
}

impl IpcServer {
    pub async fn start(home: &Path, manager: Arc<Mutex<WorkspaceManager>>) -> Result<Self, String> {
        Self::start_inner(home, manager, None, None).await
    }

    pub async fn start_with_io(
        home: &Path,
        manager: Arc<Mutex<WorkspaceManager>>,
        io: Arc<dyn PaneIo>,
    ) -> Result<Self, String> {
        Self::start_inner(home, manager, Some(io), None).await
    }

    pub async fn start_with_services(
        home: &Path,
        manager: Arc<Mutex<WorkspaceManager>>,
        io: Option<Arc<dyn PaneIo>>,
    ) -> Result<Self, String> {
        Self::start_inner(home, manager, io, None).await
    }

    pub async fn start_with_approvals(
        home: &Path,
        manager: Arc<Mutex<WorkspaceManager>>,
        io: Option<Arc<dyn PaneIo>>,
        approvals: Option<Arc<Approvals>>,
    ) -> Result<Self, String> {
        Self::start_inner(home, manager, io, approvals).await
    }

    async fn start_inner(
        home: &Path,
        manager: Arc<Mutex<WorkspaceManager>>,
        io: Option<Arc<dyn PaneIo>>,
        approvals: Option<Arc<Approvals>>,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("bind ipc listener: {e}"))?;
        let addr = listener
            .local_addr()
            .map_err(|e| format!("ipc local_addr: {e}"))?;
        let key = random_hex_key()?;

        std::fs::create_dir_all(home)
            .map_err(|e| format!("create ipc home {}: {e}", home.display()))?;
        let info = IpcInfo {
            addr: addr.to_string(),
            key: key.clone(),
        };
        let info_json =
            serde_json::to_string_pretty(&info).map_err(|e| format!("serialize ipc.json: {e}"))?;
        std::fs::write(home.join("ipc.json"), info_json)
            .map_err(|e| format!("write ipc.json: {e}"))?;

        let expected_key = key.clone();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let mgr = manager.clone();
                let k = expected_key.clone();
                let io = io.clone();
                let approvals = approvals.clone();
                tokio::spawn(async move {
                    let _ =
                        handle_connection(stream, &k, &mgr, io.as_ref(), approvals.as_ref()).await;
                });
            }
        });

        Ok(Self { addr, key, handle })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn shutdown(self) {
        self.handle.abort();
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn handle_connection(
    stream: TcpStream,
    expected_key: &str,
    manager: &Arc<Mutex<WorkspaceManager>>,
    io: Option<&Arc<dyn PaneIo>>,
    approvals: Option<&Arc<Approvals>>,
) -> Result<(), String> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .await
        .map_err(|e| format!("read ipc line: {e}"))?;
    if n == 0 {
        return Ok(());
    }
    let resp = match serde_json::from_str::<WireRequest>(line.trim()) {
        Ok(req) if req.key == expected_key => dispatch(manager, io, approvals, req.command).await,
        Ok(_) => IpcResponse::Error {
            message: "unauthorized ipc key".to_string(),
        },
        Err(e) => IpcResponse::Error {
            message: format!("invalid ipc request: {e}"),
        },
    };
    let encoded = serde_json::to_string(&resp).map_err(|e| format!("encode ipc resp: {e}"))?;
    write_half
        .write_all(encoded.as_bytes())
        .await
        .map_err(|e| format!("write ipc resp: {e}"))?;
    write_half
        .write_all(b"\n")
        .await
        .map_err(|e| format!("write ipc newline: {e}"))?;
    write_half
        .flush()
        .await
        .map_err(|e| format!("flush ipc resp: {e}"))?;
    let _ = write_half.shutdown().await;
    Ok(())
}

fn err(message: impl Into<String>) -> IpcResponse {
    IpcResponse::Error {
        message: message.into(),
    }
}

/// Resolves the workspace (default: active) and checks the pane exists, then drops the lock.
fn resolve_pane(
    manager: &Arc<Mutex<WorkspaceManager>>,
    workspace_id: Option<WorkspaceId>,
    pane_id: PaneId,
) -> Result<(), String> {
    let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
    let ws_id = workspace_id
        .or_else(|| mgr.active_workspace_id())
        .ok_or("no active workspace")?;
    let ws = mgr
        .workspace(ws_id)
        .ok_or_else(|| format!("workspace {ws_id} not found"))?;
    if ws.panes.contains_key(&pane_id) {
        Ok(())
    } else {
        Err(format!("pane {pane_id} not found in workspace {ws_id}"))
    }
}

fn validate_run(program: &str, args: &[String], env: &BTreeMap<String, String>) -> Option<String> {
    if program.is_empty() {
        return Some("program must not be empty".into());
    }
    if program.len() > 4096 {
        return Some("program is too long (max 4096)".into());
    }
    if args.len() > 256 {
        return Some("too many args (max 256)".into());
    }
    if args.iter().any(|a| a.len() > 16384) {
        return Some("an arg is too long (max 16384 bytes)".into());
    }
    if env
        .keys()
        .any(|k| k.is_empty() || k.contains('=') || k.contains('\0'))
    {
        return Some("env keys must be non-empty and contain no '=' or NUL".into());
    }
    None
}

/// A moved pane's shell still carries its old ARVINE_WORKSPACE; follow the pane to where it lives.
fn resolve_ws(mgr: &WorkspaceManager, ws: u64, pane: u64) -> u64 {
    mgr.redirect_moved(ws, pane).unwrap_or(ws)
}

/// Rewrites the workspace id of commands whose pane field is the acting (calling) pane.
fn fix_workspace(manager: &Arc<Mutex<WorkspaceManager>>, mut cmd: IpcCommand) -> IpcCommand {
    let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
    match &mut cmd {
        IpcCommand::SplitPane {
            workspace_id: Some(w),
            pane_id: Some(p),
            ..
        }
        | IpcCommand::PaneRun {
            workspace_id: Some(w),
            pane_id: Some(p),
            ..
        }
        | IpcCommand::PaneSend {
            workspace_id: Some(w),
            pane_id: p,
            ..
        }
        | IpcCommand::PaneWake {
            workspace_id: Some(w),
            pane_id: p,
            ..
        }
        | IpcCommand::PaneTail {
            workspace_id: Some(w),
            pane_id: p,
            ..
        }
        | IpcCommand::FocusPane {
            workspace_id: w,
            pane_id: p,
        }
        | IpcCommand::ClosePane {
            workspace_id: w,
            pane_id: p,
            ..
        }
        | IpcCommand::Notify {
            workspace_id: w,
            pane_id: p,
            ..
        }
        | IpcCommand::SendMail {
            workspace_id: w,
            from_pane: p,
            ..
        }
        | IpcCommand::ReadInbox {
            workspace_id: w,
            pane_id: p,
            ..
        }
        | IpcCommand::TakeMail {
            workspace_id: w,
            pane_id: p,
            ..
        }
        | IpcCommand::AckMail {
            workspace_id: w,
            pane_id: p,
            ..
        }
        | IpcCommand::FeedPost {
            workspace_id: w,
            pane_id: p,
            ..
        }
        | IpcCommand::WhiteboardSet {
            workspace_id: w,
            author_pane: Some(p),
            ..
        }
        | IpcCommand::WhiteboardReply {
            workspace_id: w,
            author_pane: Some(p),
            ..
        }
        | IpcCommand::MovePane {
            workspace_id: w,
            pane_id: p,
            ..
        } => *w = resolve_ws(&mgr, *w, *p),
        _ => {}
    }
    cmd
}

/// Single-line notice body, cut to NOTICE_MAX chars.
fn notice(body: &str) -> String {
    body.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(NOTICE_MAX)
        .collect()
}

fn raise_notice(manager: &Arc<Mutex<WorkspaceManager>>, ws: WorkspaceId, pane: PaneId, body: &str) {
    let mut mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
    // The pane may be gone already; the notice is best effort.
    let _ = mgr.notify_pane(ws, pane, Some("agent".to_string()), notice(body));
}

/// Keeps text and newlines; drops ESC and every other control byte so the paste cannot escape its wrapper.
fn sanitize_paste(text: &str) -> String {
    text.chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .collect()
}

async fn agent_run(
    manager: &Arc<Mutex<WorkspaceManager>>,
    approvals: Option<&Arc<Approvals>>,
    cmd: IpcCommand,
) -> IpcResponse {
    let IpcCommand::PaneRun {
        workspace_id,
        axis,
        program,
        args,
        env,
        keep_open,
        pane_id,
        agent: Some(agent),
        ..
    } = cmd
    else {
        return err("not an agent launch");
    };
    if let Some(message) = validate_run(&program, &args, &env) {
        return err(message);
    }
    let (ws, target) = {
        let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
        let Some(ws) = workspace_id.or_else(|| mgr.active_workspace_id()) else {
            return err("no active workspace");
        };
        if mgr
            .workspace(ws)
            .is_none_or(|w| !w.panes.contains_key(&agent.as_pane))
        {
            return err(format!(
                "pane {} not found in workspace {ws}",
                agent.as_pane
            ));
        }
        let target = pane_id.unwrap_or(agent.as_pane);
        let exists = mgr
            .workspace(ws)
            .is_some_and(|w| w.panes.contains_key(&target));
        if !exists || (target != agent.as_pane && !mgr.is_descendant(ws, agent.as_pane, target)) {
            return err(format!("pane {target} was not launched by you"));
        }
        (ws, target)
    };
    let Some(approvals) = approvals else {
        return err("launch needs a GUI confirmation, none is available");
    };
    let decision = approvals
        .request(
            ws,
            agent.as_pane,
            &agent.entry,
            &agent.command,
            APPROVAL_TIMEOUT,
        )
        .await;
    if decision == Decision::Deny {
        return err("launch denied");
    }
    let new_pane = {
        let mut mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
        let new_pane = match mgr.split_pane_for_agent(ws, target, axis, agent.limits) {
            Ok(p) => p,
            Err(message) => return err(message),
        };
        let spec = LaunchSpec {
            program,
            args,
            env,
            keep_open,
        };
        if let Err(message) = mgr.set_pane_launch(ws, new_pane, spec) {
            let _ = mgr.close_pane(ws, new_pane);
            return err(message);
        }
        new_pane
    };
    raise_notice(
        manager,
        ws,
        agent.as_pane,
        &format!("agent launched pane {new_pane}: {}", agent.command),
    );
    IpcResponse::PaneCreated {
        workspace_id: ws,
        pane_id: new_pane,
    }
}

fn agent_send(
    manager: &Arc<Mutex<WorkspaceManager>>,
    io: &Arc<dyn PaneIo>,
    cmd: IpcCommand,
) -> IpcResponse {
    let IpcCommand::PaneSend {
        workspace_id,
        pane_id,
        text,
        enter,
        agent: Some(agent),
    } = cmd
    else {
        return err("not an agent send");
    };
    if text.len() > AGENT_SEND_MAX {
        return err(format!("text too large (max {AGENT_SEND_MAX} bytes)"));
    }
    let ws = {
        let mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
        let Some(ws) = workspace_id.or_else(|| mgr.active_workspace_id()) else {
            return err("no active workspace");
        };
        if mgr
            .workspace(ws)
            .is_none_or(|w| !w.panes.contains_key(&pane_id))
        {
            return err(format!("pane {pane_id} not found in workspace {ws}"));
        }
        if !mgr.is_descendant(ws, agent.as_pane, pane_id) {
            return err(format!("pane {pane_id} was not launched by you"));
        }
        ws
    };
    let wrapped = format!("\x1b[200~{}\x1b[201~", sanitize_paste(&text));
    if let Err(message) = io.send(pane_id, &wrapped, enter) {
        return err(message);
    }
    raise_notice(
        manager,
        ws,
        pane_id,
        &format!("agent sent {} bytes", text.len()),
    );
    IpcResponse::Ok
}

async fn dispatch(
    manager: &Arc<Mutex<WorkspaceManager>>,
    io: Option<&Arc<dyn PaneIo>>,
    approvals: Option<&Arc<Approvals>>,
    cmd: IpcCommand,
) -> IpcResponse {
    match fix_workspace(manager, cmd) {
        cmd @ IpcCommand::PaneRun { agent: Some(_), .. } => {
            agent_run(manager, approvals, cmd).await
        }
        cmd @ IpcCommand::PaneSend { agent: Some(_), .. } => match io {
            Some(io) => agent_send(manager, io, cmd),
            None => err("pane input is not available"),
        },
        IpcCommand::PaneSend {
            workspace_id,
            pane_id,
            text,
            enter,
            ..
        } => {
            let Some(io) = io else {
                return err("pane input is not available");
            };
            if text.len() > 16384 {
                return err("text too large");
            }
            if let Err(e) = resolve_pane(manager, workspace_id, pane_id) {
                return err(e);
            }
            match io.send(pane_id, &text, enter) {
                Ok(()) => IpcResponse::Ok,
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcCommand::PaneTail {
            workspace_id,
            pane_id,
            lines,
        } => {
            let Some(io) = io else {
                return err("pane input is not available");
            };
            if let Err(e) = resolve_pane(manager, workspace_id, pane_id) {
                return err(e);
            }
            match io.tail(pane_id, lines.clamp(1, 500)) {
                Ok(t) => IpcResponse::PaneTail {
                    lines: t.lines,
                    alive: t.alive,
                    exit_code: t.exit_code,
                },
                Err(message) => IpcResponse::Error { message },
            }
        }
        other => dispatch_locked(manager, other),
    }
}

fn dispatch_locked(manager: &Arc<Mutex<WorkspaceManager>>, cmd: IpcCommand) -> IpcResponse {
    let mut mgr = manager.lock().unwrap_or_else(|e| e.into_inner());
    match cmd {
        IpcCommand::NewWorkspace {
            name,
            cwd,
            worktree,
        } => {
            let (final_cwd, branch) = match worktree {
                Some(slug) => match allocate_worktree(&cwd, &slug) {
                    Ok(alloc) => (alloc.path, alloc.branch),
                    Err(e) => return IpcResponse::Error { message: e },
                },
                None => (cwd, None),
            };
            let (ws_id, pane_id) = mgr.create_workspace(name, final_cwd);
            if let Some(ws) = mgr.workspace_mut(ws_id) {
                ws.worktree_branch = branch;
            }
            IpcResponse::WorkspaceCreated {
                workspace_id: ws_id,
                pane_id,
            }
        }
        IpcCommand::SplitPane {
            workspace_id,
            pane_id,
            axis,
            limits,
        } => {
            let Some(ws_id) = workspace_id.or_else(|| mgr.active_workspace_id()) else {
                return IpcResponse::Error {
                    message: "no active workspace".to_string(),
                };
            };
            let target = match pane_id {
                Some(p) => p,
                None => match mgr.workspace(ws_id) {
                    Some(ws) => ws.active_pane,
                    None => {
                        return IpcResponse::Error {
                            message: format!("workspace {ws_id} not found"),
                        };
                    }
                },
            };
            let split = match limits {
                Some(l) => {
                    if workspace_id.is_none() || pane_id.is_none() {
                        return IpcResponse::Error {
                            message: "agent-scoped split needs workspace and pane".to_string(),
                        };
                    }
                    mgr.split_pane_for_agent(ws_id, target, axis, l)
                }
                None => mgr.split_pane(ws_id, target, axis),
            };
            match split {
                Ok(new_pane) => IpcResponse::PaneCreated {
                    workspace_id: ws_id,
                    pane_id: new_pane,
                },
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcCommand::PaneSend { .. } | IpcCommand::PaneTail { .. } => {
            err("pane input is not available")
        }
        IpcCommand::PaneRun {
            workspace_id,
            pane_id,
            axis,
            program,
            args,
            env,
            keep_open,
            agent: _,
        } => {
            if let Some(message) = validate_run(&program, &args, &env) {
                return IpcResponse::Error { message };
            }
            let Some(ws_id) = workspace_id.or_else(|| mgr.active_workspace_id()) else {
                return err("no active workspace");
            };
            let target = match pane_id {
                Some(p) => p,
                None => match mgr.workspace(ws_id) {
                    Some(ws) => ws.active_pane,
                    None => return err(format!("workspace {ws_id} not found")),
                },
            };
            let new_pane = match mgr.split_pane(ws_id, target, axis) {
                Ok(p) => p,
                Err(message) => return IpcResponse::Error { message },
            };
            let spec = LaunchSpec {
                program,
                args,
                env,
                keep_open,
            };
            match mgr.set_pane_launch(ws_id, new_pane, spec) {
                Ok(()) => IpcResponse::PaneCreated {
                    workspace_id: ws_id,
                    pane_id: new_pane,
                },
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcCommand::PaneWake {
            workspace_id,
            pane_id,
            on,
        } => {
            let Some(ws) = workspace_id.or_else(|| mgr.active_workspace_id()) else {
                return err("no active workspace");
            };
            match mgr.set_pane_wake(ws, pane_id, on) {
                Ok(()) => IpcResponse::Ok,
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcCommand::ListWorkspaces => {
            let list = mgr.workspaces().into_iter().cloned().collect();
            IpcResponse::Workspaces { workspaces: list }
        }
        IpcCommand::FocusPane {
            workspace_id,
            pane_id,
        } => match mgr.focus_pane(workspace_id, pane_id) {
            Ok(()) => IpcResponse::Ok,
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::ClosePane {
            workspace_id,
            pane_id,
            as_pane,
        } => match match as_pane {
            Some(c) => mgr.close_pane_for_agent(workspace_id, c, pane_id),
            None => mgr.close_pane(workspace_id, pane_id),
        } {
            Ok(()) => {
                if let Some(c) = as_pane {
                    // The caller may be gone already; the notice is best effort.
                    let _ = mgr.notify_pane(
                        workspace_id,
                        c,
                        Some("agent".to_string()),
                        notice(&format!("agent closed pane {pane_id}")),
                    );
                }
                IpcResponse::Ok
            }
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::RenameWorkspace { workspace_id, name } => {
            match mgr.rename_workspace(workspace_id, &name) {
                Ok(_) => IpcResponse::Ok,
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcCommand::Notify {
            workspace_id,
            pane_id,
            title,
            body,
        } => match mgr.notify_pane(workspace_id, pane_id, title, body) {
            Ok(()) => IpcResponse::Ok,
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::SendMail {
            workspace_id,
            from_pane,
            to,
            subject,
            body,
        } => match mgr.send_mail(workspace_id, from_pane, to, subject, body) {
            Ok(message) => IpcResponse::MailSent { message },
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::ReadInbox {
            workspace_id,
            pane_id,
            unread_only,
        } => match mgr.inbox(workspace_id, pane_id, unread_only) {
            Ok(messages) => IpcResponse::MailInbox { messages },
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::TakeMail {
            workspace_id,
            pane_id,
            max_bytes,
        } => match mgr.take_unread(workspace_id, pane_id, max_bytes) {
            Ok(messages) => IpcResponse::MailInbox { messages },
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::AckMail {
            workspace_id,
            pane_id,
            message_id,
        } => match mgr.ack_mail(workspace_id, pane_id, message_id) {
            Ok(()) => IpcResponse::Ok,
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::BarnList { workspace_id } => match mgr.barn_list(workspace_id) {
            Ok(entries) => IpcResponse::BarnEntries { entries },
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::BarnDelete { workspace_id, key } => match mgr.barn_delete(workspace_id, &key) {
            Ok(_) => IpcResponse::Ok,
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::BarnClear { workspace_id } => match mgr.barn_clear(workspace_id) {
            Ok(removed) => IpcResponse::BarnCleared { removed },
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::WhiteboardSet {
            workspace_id,
            key,
            text,
            author_pane,
            pinned,
        } => match mgr.whiteboard_set(workspace_id, key, text, author_pane, pinned) {
            Ok(note) => IpcResponse::WhiteboardNote { note },
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::WhiteboardReply {
            workspace_id,
            key,
            text,
            author_pane,
        } => match mgr.whiteboard_reply(workspace_id, &key, text, author_pane) {
            Ok(note) => IpcResponse::WhiteboardNote { note },
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::WhiteboardGet { workspace_id, key } => {
            match mgr.whiteboard_get(workspace_id, &key) {
                Ok(Some(note)) => IpcResponse::WhiteboardNote { note },
                Ok(None) => IpcResponse::Error {
                    message: format!("note '{key}' not found"),
                },
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcCommand::WhiteboardList { workspace_id } => match mgr.whiteboard_list(workspace_id) {
            Ok(notes) => IpcResponse::WhiteboardNotes { notes },
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::WhiteboardDelete { workspace_id, key } => {
            match mgr.whiteboard_delete(workspace_id, &key) {
                Ok(true) => IpcResponse::Ok,
                Ok(false) => IpcResponse::Error {
                    message: format!("note '{key}' not found"),
                },
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcCommand::WhiteboardClear { workspace_id } => match mgr.whiteboard_clear(workspace_id) {
            Ok(removed) => IpcResponse::WhiteboardCleared { removed },
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::WhiteboardDigest { workspace_id } => {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            match mgr.whiteboard_digest(workspace_id, now_ms) {
                Ok(text) => IpcResponse::WhiteboardDigest { text },
                Err(message) => IpcResponse::Error { message },
            }
        }
        IpcCommand::FeedPost {
            workspace_id,
            pane_id,
            value,
        } => match mgr.feed_post(workspace_id, pane_id, value) {
            Ok(Some(entry)) => IpcResponse::BarnEntry { entry },
            Ok(None) => IpcResponse::Ok,
            Err(message) => IpcResponse::Error { message },
        },
        IpcCommand::MovePane {
            workspace_id,
            pane_id,
            to_workspace,
            name,
        } => {
            let target = match to_workspace {
                Some(w) => MoveTarget::Workspace(w),
                None => MoveTarget::New { name },
            };
            // No text variant exists; PaneCreated carries the destination workspace and pane.
            match mgr.move_pane(workspace_id, pane_id, target) {
                Ok(dest) => IpcResponse::PaneCreated {
                    workspace_id: dest,
                    pane_id,
                },
                Err(message) => IpcResponse::Error { message },
            }
        }
    }
}

pub struct IpcClient {
    addr: SocketAddr,
    key: String,
}

impl IpcClient {
    pub fn new(addr: SocketAddr, key: String) -> Self {
        Self { addr, key }
    }

    pub fn from_home(home: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(home.join("ipc.json"))
            .map_err(|e| format!("read ipc.json: {e}"))?;
        let info: IpcInfo =
            serde_json::from_str(&raw).map_err(|e| format!("parse ipc.json: {e}"))?;
        let addr: SocketAddr = info
            .addr
            .parse()
            .map_err(|e| format!("parse ipc addr: {e}"))?;
        Ok(Self {
            addr,
            key: info.key,
        })
    }

    pub async fn send(&self, command: &IpcCommand) -> Result<IpcResponse, String> {
        self.send_with_connect_timeout(command, None).await
    }

    /// Like `send`, but gives up connecting after `connect` (for callers that must not stall).
    pub async fn send_with_connect_timeout(
        &self,
        command: &IpcCommand,
        connect: Option<std::time::Duration>,
    ) -> Result<IpcResponse, String> {
        let connecting = TcpStream::connect(self.addr);
        let mut stream = match connect {
            Some(limit) => tokio::time::timeout(limit, connecting)
                .await
                .map_err(|_| format!("connect ipc {}: timed out", self.addr))?,
            None => connecting.await,
        }
        .map_err(|e| format!("connect ipc {}: {e}", self.addr))?;
        let req = WireRequest {
            key: self.key.clone(),
            command: command.clone(),
        };
        let payload =
            serde_json::to_string(&req).map_err(|e| format!("serialize ipc request: {e}"))?;
        stream
            .write_all(payload.as_bytes())
            .await
            .map_err(|e| format!("write ipc request: {e}"))?;
        stream
            .write_all(b"\n")
            .await
            .map_err(|e| format!("write ipc newline: {e}"))?;
        stream
            .flush()
            .await
            .map_err(|e| format!("flush ipc request: {e}"))?;

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .await
            .map_err(|e| format!("read ipc response: {e}"))?;
        let resp: IpcResponse =
            serde_json::from_str(line.trim()).map_err(|e| format!("parse ipc response: {e}"))?;
        match resp {
            IpcResponse::Error { message } => Err(message),
            ok => Ok(ok),
        }
    }
}

fn random_hex_key() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("generate ipc key: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
