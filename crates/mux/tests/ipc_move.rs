use std::sync::{Arc, Mutex};

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{PaneId, SplitAxis, Workspace, WorkspaceId, WorkspaceManager};
use tempfile::{tempdir, TempDir};

struct FakeIo {
    sent: Mutex<Vec<PaneId>>,
}

impl PaneIo for FakeIo {
    fn send(&self, pane: PaneId, _text: &str, _enter: bool) -> Result<(), String> {
        self.sent.lock().unwrap().push(pane);
        Ok(())
    }
    fn tail(&self, pane: PaneId, _max: usize) -> Result<PaneTail, String> {
        self.sent.lock().unwrap().push(pane);
        Ok(PaneTail {
            lines: vec![],
            alive: true,
            exit_code: None,
        })
    }
}

struct Rig {
    _dir: TempDir,
    _server: IpcServer,
    client: IpcClient,
    ws1: WorkspaceId,
    ws2: WorkspaceId,
    p1: PaneId,
    p2: PaneId,
    p3: PaneId,
}

/// ws1 holds panes p1 and p2; ws2 holds p3.
async fn rig() -> Rig {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws1, p1, p2, ws2, p3) = {
        let mut m = mgr.lock().unwrap();
        let (ws1, p1) = m.create_workspace("one", dir.path().to_path_buf());
        let p2 = m.split_pane(ws1, p1, SplitAxis::Horizontal).unwrap();
        let (ws2, p3) = m.create_workspace("two", dir.path().to_path_buf());
        (ws1, p1, p2, ws2, p3)
    };
    let io: Arc<dyn PaneIo> = Arc::new(FakeIo {
        sent: Mutex::new(Vec::new()),
    });
    let server = IpcServer::start_with_io(dir.path(), mgr, io).await.unwrap();
    let client = IpcClient::from_home(dir.path()).unwrap();
    Rig {
        _dir: dir,
        _server: server,
        client,
        ws1,
        ws2,
        p1,
        p2,
        p3,
    }
}

fn mv(ws: WorkspaceId, pane: PaneId, to: Option<WorkspaceId>, name: Option<&str>) -> IpcCommand {
    IpcCommand::MovePane {
        workspace_id: ws,
        pane_id: pane,
        to_workspace: to,
        name: name.map(String::from),
    }
}

async fn list(r: &Rig) -> Vec<Workspace> {
    match r.client.send(&IpcCommand::ListWorkspaces).await.unwrap() {
        IpcResponse::Workspaces { workspaces } => workspaces,
        other => panic!("unexpected {other:?}"),
    }
}

fn panes_of(all: &[Workspace], ws: WorkspaceId) -> Vec<PaneId> {
    all.iter()
        .find(|w| w.id == ws)
        .map(|w| w.panes.keys().copied().collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn move_pane_to_another_workspace() {
    let r = rig().await;
    let resp = r
        .client
        .send(&mv(r.ws1, r.p2, Some(r.ws2), None))
        .await
        .unwrap();
    let IpcResponse::PaneCreated {
        workspace_id,
        pane_id,
    } = resp
    else {
        panic!("unexpected {resp:?}");
    };
    assert_eq!((workspace_id, pane_id), (r.ws2, r.p2));
    let all = list(&r).await;
    assert_eq!(panes_of(&all, r.ws1), vec![r.p1]);
    assert_eq!(panes_of(&all, r.ws2), vec![r.p2, r.p3]);
}

#[tokio::test]
async fn detach_creates_a_new_workspace_with_that_pane() {
    let r = rig().await;
    r.client
        .send(&mv(r.ws1, r.p2, None, Some("solo")))
        .await
        .unwrap();
    let all = list(&r).await;
    assert_eq!(all.len(), 3);
    let new = all.iter().find(|w| w.name == "solo").expect("named ws");
    assert_eq!(new.panes.keys().copied().collect::<Vec<_>>(), vec![r.p2]);
    assert_eq!(panes_of(&all, r.ws1), vec![r.p1]);
}

#[tokio::test]
async fn moving_the_only_pane_is_refused() {
    let r = rig().await;
    for cmd in [
        mv(r.ws2, r.p3, Some(r.ws1), None),
        mv(r.ws2, r.p3, None, None),
    ] {
        assert!(r.client.send(&cmd).await.is_err(), "{cmd:?}");
    }
    let all = list(&r).await;
    assert_eq!(all.len(), 2);
    assert_eq!(panes_of(&all, r.ws2), vec![r.p3]);
}

#[tokio::test]
async fn stale_workspace_id_still_reaches_a_moved_pane() {
    let r = rig().await;
    r.client
        .send(&mv(r.ws1, r.p2, Some(r.ws2), None))
        .await
        .unwrap();
    // The pane's env still names ws1.
    let tail = IpcCommand::PaneTail {
        workspace_id: Some(r.ws1),
        pane_id: r.p2,
        lines: 5,
    };
    assert!(matches!(
        r.client.send(&tail).await.unwrap(),
        IpcResponse::PaneTail { .. }
    ));
    let send = IpcCommand::PaneSend {
        workspace_id: Some(r.ws1),
        pane_id: r.p2,
        text: "hi".into(),
        enter: true,
        agent: None,
    };
    assert!(matches!(
        r.client.send(&send).await.unwrap(),
        IpcResponse::Ok
    ));
    let notify = IpcCommand::Notify {
        workspace_id: r.ws1,
        pane_id: r.p2,
        title: None,
        body: "x".into(),
        kind: None,
    };
    assert!(matches!(
        r.client.send(&notify).await.unwrap(),
        IpcResponse::Ok
    ));
    // An unrelated missing pane still errors.
    let missing = IpcCommand::Notify {
        workspace_id: r.ws1,
        pane_id: 999,
        title: None,
        body: "x".into(),
        kind: None,
    };
    assert!(r.client.send(&missing).await.is_err());
    let missing_tail = IpcCommand::PaneTail {
        workspace_id: Some(r.ws1),
        pane_id: 999,
        lines: 5,
    };
    assert!(r.client.send(&missing_tail).await.is_err());
}

#[tokio::test]
async fn unknown_target_or_pane_errors() {
    let r = rig().await;
    assert!(r
        .client
        .send(&mv(r.ws1, r.p2, Some(999), None))
        .await
        .is_err());
    assert!(r
        .client
        .send(&mv(r.ws1, 999, Some(r.ws2), None))
        .await
        .is_err());
    assert!(r
        .client
        .send(&mv(999, 999, Some(r.ws2), None))
        .await
        .is_err());
    let all = list(&r).await;
    assert_eq!(panes_of(&all, r.ws1), vec![r.p1, r.p2]);
    assert_eq!(panes_of(&all, r.ws2), vec![r.p3]);
}
