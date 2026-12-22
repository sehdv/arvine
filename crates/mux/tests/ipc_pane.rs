use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{LaunchSpec, PaneId, SplitAxis, WorkspaceId, WorkspaceManager};
use tempfile::{tempdir, TempDir};

struct FakeIo {
    sent: Mutex<Vec<(PaneId, String, bool)>>,
    tails: Mutex<Vec<(PaneId, usize)>>,
}

impl PaneIo for FakeIo {
    fn send(&self, pane: PaneId, text: &str, enter: bool) -> Result<(), String> {
        self.sent
            .lock()
            .unwrap()
            .push((pane, text.to_string(), enter));
        Ok(())
    }
    fn tail(&self, pane: PaneId, max_lines: usize) -> Result<PaneTail, String> {
        self.tails.lock().unwrap().push((pane, max_lines));
        Ok(PaneTail {
            lines: vec!["a".into(), "b".into()],
            alive: false,
            exit_code: Some(2),
        })
    }
}

struct Rig {
    _dir: TempDir,
    mgr: Arc<Mutex<WorkspaceManager>>,
    io: Arc<FakeIo>,
    server: IpcServer,
    client: IpcClient,
    ws: WorkspaceId,
    p1: PaneId,
}

async fn rig(with_io: bool) -> Rig {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws, p1) = mgr
        .lock()
        .unwrap()
        .create_workspace("w", dir.path().to_path_buf());
    let io = Arc::new(FakeIo {
        sent: Mutex::new(Vec::new()),
        tails: Mutex::new(Vec::new()),
    });
    let server = if with_io {
        let dynio: Arc<dyn PaneIo> = io.clone();
        IpcServer::start_with_io(dir.path(), mgr.clone(), dynio)
            .await
            .unwrap()
    } else {
        IpcServer::start(dir.path(), mgr.clone()).await.unwrap()
    };
    let client = IpcClient::from_home(dir.path()).unwrap();
    Rig {
        _dir: dir,
        mgr,
        io,
        server,
        client,
        ws,
        p1,
    }
}

fn run_cmd(ws: WorkspaceId, axis: SplitAxis, program: &str) -> IpcCommand {
    IpcCommand::PaneRun {
        workspace_id: Some(ws),
        pane_id: None,
        axis,
        program: program.into(),
        args: vec![],
        env: BTreeMap::new(),
        keep_open: false,
        agent: None,
    }
}

fn pane_count(r: &Rig) -> usize {
    let m = r.mgr.lock().unwrap();
    m.workspaces()
        .iter()
        .find(|w| w.id == r.ws)
        .map(|w| w.panes.len())
        .unwrap()
}

#[tokio::test]
async fn pane_run_splits_and_records_launch() {
    let r = rig(false).await;
    let env = BTreeMap::from([("A".to_string(), "1".to_string())]);
    let resp = r
        .client
        .send(&IpcCommand::PaneRun {
            workspace_id: Some(r.ws),
            pane_id: Some(r.p1),
            axis: SplitAxis::Horizontal,
            program: "agy".into(),
            args: vec!["--model".into(), "x".into()],
            env: env.clone(),
            keep_open: true,
            agent: None,
        })
        .await
        .unwrap();
    let IpcResponse::PaneCreated {
        workspace_id,
        pane_id,
    } = resp
    else {
        panic!("unexpected {resp:?}");
    };
    assert_eq!(workspace_id, r.ws);
    assert_eq!(
        r.mgr.lock().unwrap().pane_launch(r.ws, pane_id),
        Some(&LaunchSpec {
            program: "agy".into(),
            args: vec!["--model".into(), "x".into()],
            env,
            keep_open: true,
        })
    );
}

#[tokio::test]
async fn pane_run_rejects_bad_input() {
    let r = rig(false).await;
    let mut bad_env = run_cmd(r.ws, SplitAxis::Horizontal, "agy");
    if let IpcCommand::PaneRun { env, .. } = &mut bad_env {
        env.insert("A=B".into(), "1".into());
    }
    let mut many_args = run_cmd(r.ws, SplitAxis::Horizontal, "agy");
    if let IpcCommand::PaneRun { args, .. } = &mut many_args {
        *args = vec!["x".to_string(); 257];
    }
    for cmd in [run_cmd(r.ws, SplitAxis::Horizontal, ""), bad_env, many_args] {
        assert!(r.client.send(&cmd).await.is_err(), "{cmd:?}");
    }
    assert_eq!(pane_count(&r), 1);
}

#[tokio::test]
async fn pane_run_respects_the_vertical_cap() {
    let r = rig(false).await;
    for _ in 0..2 {
        let resp = r
            .client
            .send(&IpcCommand::PaneRun {
                workspace_id: Some(r.ws),
                pane_id: None,
                axis: SplitAxis::Vertical,
                program: "agy".into(),
                args: vec![],
                env: BTreeMap::new(),
                keep_open: false,
                agent: None,
            })
            .await
            .unwrap();
        assert!(matches!(resp, IpcResponse::PaneCreated { .. }));
    }
    let err = r
        .client
        .send(&run_cmd(r.ws, SplitAxis::Vertical, "agy"))
        .await
        .unwrap_err();
    assert!(err.contains("vertically"), "{err}");
    assert_eq!(pane_count(&r), 3);
}

#[tokio::test]
async fn pane_send_reaches_the_io() {
    let r = rig(true).await;
    let send = |pane, text: String| IpcCommand::PaneSend {
        workspace_id: Some(r.ws),
        pane_id: pane,
        text,
        enter: true,
        agent: None,
    };
    let resp = r.client.send(&send(r.p1, "hi".into())).await.unwrap();
    assert!(matches!(resp, IpcResponse::Ok));
    assert_eq!(
        *r.io.sent.lock().unwrap(),
        vec![(r.p1, "hi".to_string(), true)]
    );
    let err = r.client.send(&send(999, "x".into())).await.unwrap_err();
    assert!(err.contains("not found"), "{err}");
    let err = r
        .client
        .send(&send(r.p1, "a".repeat(20000)))
        .await
        .unwrap_err();
    assert!(err.contains("text too large"), "{err}");
    assert_eq!(r.io.sent.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn pane_tail_returns_the_tail() {
    let r = rig(true).await;
    let tail = |lines| IpcCommand::PaneTail {
        workspace_id: Some(r.ws),
        pane_id: r.p1,
        lines,
    };
    let resp = r.client.send(&tail(5)).await.unwrap();
    let IpcResponse::PaneTail {
        lines,
        alive,
        exit_code,
    } = resp
    else {
        panic!("unexpected {resp:?}");
    };
    assert_eq!(lines, vec!["a".to_string(), "b".to_string()]);
    assert!(!alive);
    assert_eq!(exit_code, Some(2));
    r.client.send(&tail(0)).await.unwrap();
    r.client.send(&tail(9999)).await.unwrap();
    let asked: Vec<usize> = r.io.tails.lock().unwrap().iter().map(|t| t.1).collect();
    assert_eq!(asked, vec![5, 1, 500]);
    assert!(r
        .client
        .send(&IpcCommand::PaneTail {
            workspace_id: Some(r.ws),
            pane_id: 999,
            lines: 5,
        })
        .await
        .unwrap_err()
        .contains("not found"));
}

#[tokio::test]
async fn pane_commands_without_io_say_unavailable() {
    let r = rig(false).await;
    let send = IpcCommand::PaneSend {
        workspace_id: Some(r.ws),
        pane_id: r.p1,
        text: "hi".into(),
        enter: false,
        agent: None,
    };
    let tail = IpcCommand::PaneTail {
        workspace_id: Some(r.ws),
        pane_id: r.p1,
        lines: 5,
    };
    for cmd in [send, tail] {
        let err = r.client.send(&cmd).await.unwrap_err();
        assert!(err.contains("not available"), "{err}");
    }
}

#[tokio::test]
async fn pane_commands_need_the_key() {
    let r = rig(true).await;
    let bad = IpcClient::new(r.server.addr(), "wrong-key".into());
    let err = bad
        .send(&IpcCommand::PaneSend {
            workspace_id: Some(r.ws),
            pane_id: r.p1,
            text: "hi".into(),
            enter: true,
            agent: None,
        })
        .await
        .unwrap_err();
    assert!(err.contains("unauthorized"), "{err}");
    assert!(r.io.sent.lock().unwrap().is_empty());
}
