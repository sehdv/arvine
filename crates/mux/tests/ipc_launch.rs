use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arvine_mux::approval::{Approvals, Decision};
use arvine_mux::ipc::{AgentRun, AgentSend, IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{AgentLimits, PaneId, SplitAxis, WorkspaceId, WorkspaceManager};
use tempfile::{tempdir, TempDir};

#[derive(Default)]
struct FakeIo {
    sent: Mutex<Vec<(PaneId, String, bool)>>,
}

impl PaneIo for FakeIo {
    fn send(&self, pane: PaneId, text: &str, enter: bool) -> Result<(), String> {
        self.sent
            .lock()
            .unwrap()
            .push((pane, text.to_string(), enter));
        Ok(())
    }
    fn tail(&self, _: PaneId, _: usize) -> Result<PaneTail, String> {
        Err("none".into())
    }
}

trait Call {
    async fn call(&self, cmd: &IpcCommand) -> Result<IpcResponse, String>;
}

impl Call for IpcClient {
    /// The client turns an error response into Err; the tests want to inspect it.
    async fn call(&self, cmd: &IpcCommand) -> Result<IpcResponse, String> {
        Ok(match self.send(cmd).await {
            Ok(r) => r,
            Err(message) => IpcResponse::Error { message },
        })
    }
}

struct Rig {
    _dir: TempDir,
    mgr: Arc<Mutex<WorkspaceManager>>,
    io: Arc<FakeIo>,
    asked: Arc<AtomicUsize>,
    _server: IpcServer,
    client: IpcClient,
    ws: WorkspaceId,
    p1: PaneId,
}

/// `answer` is what the fake human replies; None means no approvals are wired.
async fn rig(answer: Option<Decision>) -> Rig {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws, p1) = mgr
        .lock()
        .unwrap()
        .create_workspace("w", dir.path().to_path_buf());
    let io = Arc::new(FakeIo::default());
    let approvals = Approvals::new();
    let asked = Arc::new(AtomicUsize::new(0));
    if let Some(d) = answer {
        let (a, n) = (approvals.clone(), asked.clone());
        std::thread::spawn(move || loop {
            for r in a.pending() {
                n.fetch_add(1, Ordering::SeqCst);
                a.answer(r.id, d);
            }
            std::thread::sleep(Duration::from_millis(5));
        });
    }
    let dynio: Arc<dyn PaneIo> = io.clone();
    let server = IpcServer::start_with_approvals(
        dir.path(),
        mgr.clone(),
        Some(dynio),
        answer.map(|_| approvals.clone()),
    )
    .await
    .unwrap();
    let client = IpcClient::from_home(dir.path()).unwrap();
    Rig {
        _dir: dir,
        mgr,
        io,
        asked,
        _server: server,
        client,
        ws,
        p1,
    }
}

fn run(r: &Rig, as_pane: PaneId, limits: AgentLimits) -> IpcCommand {
    IpcCommand::PaneRun {
        workspace_id: Some(r.ws),
        pane_id: None,
        axis: SplitAxis::Horizontal,
        program: "claude".into(),
        args: vec!["--model".into(), "haiku".into()],
        env: BTreeMap::new(),
        keep_open: false,
        agent: Some(AgentRun {
            limits,
            as_pane,
            entry: "claude".into(),
            command: "claude --model haiku".into(),
        }),
    }
}

fn panes(r: &Rig) -> usize {
    r.mgr.lock().unwrap().workspace(r.ws).unwrap().panes.len()
}

fn notice(r: &Rig, pane: PaneId) -> Option<String> {
    let m = r.mgr.lock().unwrap();
    let n = m.workspace(r.ws)?.panes.get(&pane)?.notification.clone()?;
    Some(n.body)
}

async fn launch(r: &Rig) -> IpcResponse {
    r.client
        .call(&run(r, r.p1, AgentLimits::DEFAULT))
        .await
        .unwrap()
}

fn created(resp: IpcResponse) -> PaneId {
    match resp {
        IpcResponse::PaneCreated { pane_id, .. } => pane_id,
        other => panic!("expected PaneCreated, got {other:?}"),
    }
}

fn is_err(resp: &IpcResponse, needle: &str) -> bool {
    matches!(resp, IpcResponse::Error { message } if message.contains(needle))
}

#[tokio::test]
async fn no_approvals_fails_closed() {
    let r = rig(None).await;
    let resp = launch(&r).await;
    assert!(is_err(&resp, "GUI confirmation"), "{resp:?}");
    assert_eq!(panes(&r), 1);
}

#[tokio::test]
async fn deny_creates_no_pane() {
    let r = rig(Some(Decision::Deny)).await;
    let resp = launch(&r).await;
    assert!(is_err(&resp, "denied"), "{resp:?}");
    assert_eq!(panes(&r), 1);
}

#[tokio::test]
async fn allow_once_launches_with_lineage_spec_and_notice_then_asks_again() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let p = created(launch(&r).await);
    {
        let m = r.mgr.lock().unwrap();
        assert_eq!(m.workspace(r.ws).unwrap().panes[&p].spawned_by, Some(r.p1));
        let spec = m.pane_launch(r.ws, p).unwrap();
        assert_eq!(spec.program, "claude");
        assert_eq!(spec.args, vec!["--model", "haiku"]);
    }
    let n = notice(&r, r.p1).unwrap();
    assert_eq!(n, format!("agent launched pane {p}: claude --model haiku"));
    // AllowOnce leaves no grant, so the second launch must ask again.
    created(launch(&r).await);
    assert_eq!(r.asked.load(Ordering::SeqCst), 2);
    assert_eq!(panes(&r), 3);
}

#[tokio::test]
async fn allow_session_skips_the_second_prompt() {
    let r = rig(Some(Decision::AllowSession)).await;
    created(launch(&r).await);
    created(launch(&r).await);
    assert_eq!(r.asked.load(Ordering::SeqCst), 1);
    assert_eq!(panes(&r), 3);
}

#[tokio::test]
async fn limits_exceeded_leaks_no_pane() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let tight = AgentLimits {
        max_panes: 1,
        max_depth: 3,
    };
    created(r.client.call(&run(&r, r.p1, tight)).await.unwrap());
    let resp = r.client.call(&run(&r, r.p1, tight)).await.unwrap();
    assert!(is_err(&resp, "limit"), "{resp:?}");
    assert_eq!(panes(&r), 2);
}

#[tokio::test]
async fn invalid_program_is_rejected_before_asking() {
    let r = rig(None).await;
    let mut cmd = run(&r, r.p1, AgentLimits::DEFAULT);
    if let IpcCommand::PaneRun { program, .. } = &mut cmd {
        program.clear();
    }
    let resp = r.client.call(&cmd).await.unwrap();
    assert!(is_err(&resp, "empty"), "{resp:?}");
}

fn send(r: &Rig, target: PaneId, text: &str, as_pane: Option<PaneId>) -> IpcCommand {
    IpcCommand::PaneSend {
        workspace_id: Some(r.ws),
        pane_id: target,
        text: text.into(),
        enter: true,
        agent: as_pane.map(|as_pane| AgentSend { as_pane }),
    }
}

#[tokio::test]
async fn send_to_non_descendant_is_refused() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let resp = r
        .client
        .call(&send(&r, r.p1, "x", Some(r.p1)))
        .await
        .unwrap();
    assert!(is_err(&resp, "not launched by you"), "{resp:?}");
    assert!(r.io.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn send_wraps_in_bracketed_paste_and_strips_controls() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let child = created(launch(&r).await);
    let text = "a\x1b[31mb\r\x07\nc\td\u{9b}e";
    let resp = r
        .client
        .call(&send(&r, child, text, Some(r.p1)))
        .await
        .unwrap();
    assert!(matches!(resp, IpcResponse::Ok), "{resp:?}");
    let sent = r.io.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, child);
    assert_eq!(sent[0].1, "\x1b[200~a[31mb\nc\tde\x1b[201~");
    assert!(sent[0].2);
    assert_eq!(
        notice(&r, child).unwrap(),
        format!("agent sent {} bytes", text.len())
    );
}

#[tokio::test]
async fn send_cap_is_8192_bytes() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let child = created(launch(&r).await);
    let ok = r
        .client
        .call(&send(&r, child, &"a".repeat(8192), Some(r.p1)))
        .await
        .unwrap();
    assert!(matches!(ok, IpcResponse::Ok), "{ok:?}");
    let big = r
        .client
        .call(&send(&r, child, &"a".repeat(8193), Some(r.p1)))
        .await
        .unwrap();
    assert!(is_err(&big, "too large"), "{big:?}");
}

#[tokio::test]
async fn human_send_is_unchanged() {
    let r = rig(None).await;
    let resp = r
        .client
        .call(&send(&r, r.p1, "ls\x1b", None))
        .await
        .unwrap();
    assert!(matches!(resp, IpcResponse::Ok), "{resp:?}");
    assert_eq!(r.io.sent.lock().unwrap()[0].1, "ls\x1b");
    assert!(notice(&r, r.p1).is_none());
}

#[tokio::test]
async fn agent_close_raises_notice_on_caller() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let child = created(launch(&r).await);
    let resp = r
        .client
        .call(&IpcCommand::ClosePane {
            workspace_id: r.ws,
            pane_id: child,
            as_pane: Some(r.p1),
        })
        .await
        .unwrap();
    assert!(matches!(resp, IpcResponse::Ok), "{resp:?}");
    assert_eq!(
        notice(&r, r.p1).unwrap(),
        format!("agent closed pane {child}")
    );
}

#[test]
fn old_json_without_agent_still_parses() {
    let run: IpcCommand = serde_json::from_str(
        r#"{"cmd":"pane_run","workspace_id":1,"pane_id":null,"axis":"horizontal","program":"x"}"#,
    )
    .unwrap();
    assert!(matches!(run, IpcCommand::PaneRun { agent: None, .. }));
    let send: IpcCommand = serde_json::from_str(
        r#"{"cmd":"pane_send","workspace_id":1,"pane_id":2,"text":"x","enter":true}"#,
    )
    .unwrap();
    assert!(matches!(send, IpcCommand::PaneSend { agent: None, .. }));
}

/// from_pane (PaneRun.pane_id) must be honoured and must be the caller or its descendant.
#[tokio::test]
async fn agent_run_from_pane_must_be_caller_or_descendant() {
    let r = rig(Some(Decision::AllowOnce)).await;
    let other = r
        .mgr
        .lock()
        .unwrap()
        .split_pane(r.ws, r.p1, SplitAxis::Horizontal)
        .unwrap();
    let mut cmd = run(&r, r.p1, AgentLimits::DEFAULT);
    if let IpcCommand::PaneRun { pane_id, .. } = &mut cmd {
        *pane_id = Some(other);
    }
    let before = panes(&r);
    let resp = r.client.call(&cmd).await.unwrap();
    assert!(
        matches!(resp, IpcResponse::Error { .. }),
        "split of a pane the caller did not launch was accepted: {resp:?}"
    );
    assert_eq!(panes(&r), before);
}
