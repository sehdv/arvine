//! Placing a pane beside another pane of its tab, or swapping two, over the local connection.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use arvine_mux::arrange::Side;
use arvine_mux::ipc::Place::{self, Above, Below, LeftOf, RightOf, SwapWith};
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcServer};
use arvine_mux::workspace::SplitAxis::{Horizontal, Vertical};
use arvine_mux::workspace::{PaneId, SplitAxis, SplitNode, WorkspaceId, WorkspaceManager};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

const PLACES: [Place; 5] = [LeftOf, RightOf, Above, Below, SwapWith];

/// The columns left to right, each with its panes top to bottom, as positions in `Rig::panes`.
type Columns = &'static [&'static [usize]];
/// Start, pane, target, place, and the columns afterwards.
type Row = (Columns, usize, usize, Place, Columns);

const ROW: Columns = &[&[0], &[1], &[2]];
const STACK: Columns = &[&[0, 1], &[2]];
const FULL: Columns = &[&[0, 1, 2], &[3]];

struct Rig {
    _dir: TempDir,
    server: IpcServer,
    client: IpcClient,
    mgr: Arc<Mutex<WorkspaceManager>>,
    ws: WorkspaceId,
    panes: Vec<PaneId>,
    other: WorkspaceId,
    stranger: PaneId,
}

impl Rig {
    async fn new(start: Columns) -> Self {
        let dir = tempdir().unwrap();
        let mut m = WorkspaceManager::new();
        let (ws, first) = m.create_workspace("one", dir.path().to_path_buf());
        let mut panes = vec![first; start.iter().map(|c| c.len()).sum()];
        let mut left = first;
        for column in start.iter().skip(1) {
            left = m.split_pane(ws, left, Horizontal).unwrap();
            panes[column[0]] = left;
        }
        for column in start {
            let mut above = panes[column[0]];
            for &i in column.iter().skip(1) {
                above = m.split_pane(ws, above, Vertical).unwrap();
                panes[i] = above;
            }
        }
        let (other, stranger) = m.create_workspace("two", dir.path().to_path_buf());
        let mgr = Arc::new(Mutex::new(m));
        let server = IpcServer::start(dir.path(), mgr.clone()).await.unwrap();
        let client = IpcClient::from_home(dir.path()).unwrap();
        Rig {
            _dir: dir,
            server,
            client,
            mgr,
            ws,
            panes,
            other,
            stranger,
        }
    }

    fn mgr(&self) -> MutexGuard<'_, WorkspaceManager> {
        self.mgr.lock().unwrap()
    }

    /// Revision, then the tree and the active pane of both tabs.
    fn state(&self) -> (u64, Vec<(SplitNode, PaneId)>) {
        let m = self.mgr();
        let tabs = [self.ws, self.other].map(|id| {
            let ws = m.workspace(id).unwrap();
            (ws.layout.clone(), ws.active_pane)
        });
        (m.revision(), tabs.to_vec())
    }

    fn columns(&self, ws: WorkspaceId) -> Vec<Vec<PaneId>> {
        columns(&self.mgr().workspace(ws).unwrap().layout)
    }

    fn ids(&self, expected: Columns) -> Vec<Vec<PaneId>> {
        expected
            .iter()
            .map(|c| c.iter().map(|&i| self.panes[i]).collect())
            .collect()
    }

    async fn woke(&self) -> bool {
        let wake = self.mgr().wake();
        tokio::time::timeout(Duration::from_millis(30), wake.notified())
            .await
            .is_ok()
    }
}

fn leaves(node: &SplitNode) -> Vec<PaneId> {
    match node {
        SplitNode::Leaf(id) => vec![*id],
        SplitNode::Split { first, second, .. } => [leaves(first), leaves(second)].concat(),
    }
}

fn columns(node: &SplitNode) -> Vec<Vec<PaneId>> {
    match node {
        SplitNode::Split {
            axis: Horizontal,
            first,
            second,
            ..
        } => [columns(first), columns(second)].concat(),
        other => vec![leaves(other)],
    }
}

fn place(workspace_id: WorkspaceId, pane_id: PaneId, target: PaneId, place: Place) -> IpcCommand {
    IpcCommand::PlacePane {
        workspace_id,
        pane_id,
        target,
        place,
    }
}

#[tokio::test]
async fn every_place_moves_or_swaps_and_redraws_once() {
    let table: &[Row] = &[
        // The pane starts right of, then left of, its target.
        (ROW, 2, 0, LeftOf, &[&[2], &[0], &[1]]),
        (ROW, 0, 2, RightOf, &[&[1], &[2], &[0]]),
        (ROW, 0, 2, LeftOf, &[&[1], &[0], &[2]]),
        (ROW, 2, 0, RightOf, &[&[0], &[2], &[1]]),
        (ROW, 0, 1, Above, &[&[0, 1], &[2]]),
        (ROW, 2, 0, Below, &[&[0, 2], &[1]]),
        (ROW, 0, 2, SwapWith, &[&[2], &[1], &[0]]),
        // The pane starts below, then above, its target.
        (STACK, 1, 0, Above, &[&[1, 0], &[2]]),
        (STACK, 0, 1, Below, &[&[1, 0], &[2]]),
        (STACK, 0, 1, LeftOf, &[&[0], &[1], &[2]]),
        (STACK, 1, 0, LeftOf, &[&[1], &[0], &[2]]),
        (STACK, 0, 1, RightOf, &[&[1], &[0], &[2]]),
        (STACK, 1, 0, RightOf, &[&[0], &[1], &[2]]),
        (STACK, 0, 1, SwapWith, &[&[1, 0], &[2]]),
        (STACK, 2, 0, SwapWith, &[&[2, 1], &[0]]),
        // A full stack still lets panes trade places.
        (FULL, 2, 0, Above, &[&[2, 0, 1], &[3]]),
        (FULL, 3, 0, SwapWith, &[&[3, 1, 2], &[0]]),
    ];
    for &(start, pane, target, side, expected) in table {
        let row = format!("{start:?} {pane} {side:?} {target}");
        let r = Rig::new(start).await;
        let (pane, target) = (r.panes[pane], r.panes[target]);
        r.mgr().focus_pane(r.ws, target).unwrap();
        r.woke().await;
        let before = r.state().0;
        let done = r.client.send(&place(r.ws, pane, target, side)).await;
        assert!(
            matches!(done, Ok(arvine_mux::ipc::IpcResponse::Ok)),
            "{row}"
        );
        assert_eq!(r.columns(r.ws), r.ids(expected), "{row}");
        let ws_active = r.mgr().workspace(r.ws).unwrap().active_pane;
        assert_eq!(ws_active, pane, "{row}");
        assert_eq!(r.state().0, before + 1, "{row}");
        assert!(r.woke().await, "{row}");
    }
}

#[tokio::test]
async fn a_pane_already_there_is_ok_and_redraws_nothing() {
    let table: &[(Columns, usize, usize, Place)] = &[
        (ROW, 0, 1, LeftOf),
        (ROW, 1, 0, RightOf),
        (STACK, 0, 1, Above),
        (STACK, 1, 0, Below),
        (STACK, 2, 0, RightOf),
        (STACK, 2, 1, RightOf),
        (FULL, 1, 2, Above),
    ];
    for &(start, pane, target, side) in table {
        let row = format!("{start:?} {pane} {side:?} {target}");
        let r = Rig::new(start).await;
        r.woke().await;
        let before = r.state();
        let cmd = place(r.ws, r.panes[pane], r.panes[target], side);
        let done = r.client.send(&cmd).await;
        assert!(
            matches!(done, Ok(arvine_mux::ipc::IpcResponse::Ok)),
            "{row}"
        );
        assert_eq!(r.state(), before, "{row}");
        assert!(!r.woke().await, "{row}");
    }
}

#[tokio::test]
async fn a_pane_is_never_placed_next_to_itself() {
    let r = Rig::new(STACK).await;
    r.woke().await;
    let before = r.state();
    for (ws, pane) in [(r.ws, r.panes[0]), (r.ws, 999), (999, r.panes[0])] {
        for side in PLACES {
            let cmd = place(ws, pane, pane, side);
            assert!(r.client.send(&cmd).await.is_err(), "{cmd:?}");
        }
    }
    assert_eq!(r.state(), before);
    assert!(!r.woke().await);
}

/// What the engine says about the same request.
fn engine(
    m: &mut WorkspaceManager,
    ws: WorkspaceId,
    pane: PaneId,
    target: PaneId,
    place: Place,
) -> Result<bool, String> {
    let side = match place {
        LeftOf => Side::Left,
        RightOf => Side::Right,
        Above => Side::Above,
        Below => Side::Below,
        SwapWith => return m.swap_panes(ws, pane, target),
    };
    m.place_pane(ws, pane, target, side)
}

#[tokio::test]
async fn a_refusal_carries_the_engines_message_and_changes_nothing() {
    let r = Rig::new(FULL).await;
    let [top, lone] = [r.panes[0], r.panes[3]];
    let mut table = vec![(r.ws, lone, top, Above), (r.ws, lone, top, Below)];
    for side in PLACES {
        table.extend([
            (999, lone, top, side),
            (r.ws, r.stranger, top, side),
            (r.ws, top, r.stranger, side),
            (r.ws, 999, top, side),
            (r.ws, top, 999, side),
        ]);
    }
    r.woke().await;
    let before = r.state();
    for (ws, pane, target, side) in table {
        let cmd = place(ws, pane, target, side);
        let said = r.client.send(&cmd).await.expect_err(&format!("{cmd:?}"));
        assert_eq!(r.state(), before, "{cmd:?}");
        let wanted = engine(&mut r.mgr(), ws, pane, target, side);
        assert_eq!(Err(said), wanted, "{cmd:?}");
    }
    assert!(!r.woke().await);
}

#[tokio::test]
async fn an_old_tab_id_follows_the_moved_pane_not_the_target() {
    let r = Rig::new(ROW).await;
    let [stays, moved] = [r.panes[0], r.panes[1]];
    let mv = IpcCommand::MovePane {
        workspace_id: r.ws,
        pane_id: moved,
        to_workspace: Some(r.other),
        name: None,
    };
    r.client.send(&mv).await.unwrap();
    let before = r.state();
    for side in PLACES {
        let left_behind = place(r.ws, moved, stays, side);
        assert!(r.client.send(&left_behind).await.is_err(), "{side:?}");
    }
    assert_eq!(r.state(), before);
    let cmd = place(r.ws, moved, r.stranger, LeftOf);
    r.client.send(&cmd).await.unwrap();
    assert_eq!(r.columns(r.other), [[moved], [r.stranger]]);
    // The target does not take the request to its own tab.
    let target_moved = place(r.ws, stays, moved, RightOf);
    assert!(r.client.send(&target_moved).await.is_err());
}

#[test]
fn the_written_form_of_the_request() {
    let written = ["left_of", "right_of", "above", "below", "swap_with"];
    for (side, name) in PLACES.into_iter().zip(written) {
        let wire = json!({
            "cmd": "place_pane",
            "workspace_id": 1,
            "pane_id": 2,
            "target": 3,
            "place": name,
        });
        let cmd = place(1, 2, 3, side);
        assert_eq!(serde_json::to_value(&cmd).unwrap(), wire, "{name}");
        let read: IpcCommand = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), wire, "{name}");
        assert!(
            matches!(
                read,
                IpcCommand::PlacePane {
                    workspace_id: 1,
                    pane_id: 2,
                    target: 3,
                    place,
                } if place == side
            ),
            "{name}"
        );
    }
    let unknown = json!({
        "cmd": "place_pane",
        "workspace_id": 1,
        "pane_id": 2,
        "target": 3,
        "place": "inside",
    });
    assert!(serde_json::from_value::<IpcCommand>(unknown).is_err());
}

#[tokio::test]
async fn a_wrong_key_changes_nothing() {
    let r = Rig::new(ROW).await;
    r.woke().await;
    let before = r.state();
    let bad = IpcClient::new(r.server.addr(), "wrong-key".into());
    for side in PLACES {
        let cmd = place(r.ws, r.panes[2], r.panes[0], side);
        assert!(bad.send(&cmd).await.is_err(), "{side:?}");
    }
    assert_eq!(r.state(), before);
    assert!(!r.woke().await);
}

/// The same tab in two managers: every sequence of splits that gives `panes` panes.
fn splits(panes: usize) -> Vec<Vec<(usize, SplitAxis)>> {
    let mut all = vec![vec![]];
    for have in 1..panes {
        all = all
            .into_iter()
            .flat_map(|done: Vec<(usize, SplitAxis)>| {
                (0..have).flat_map(move |from| {
                    [Horizontal, Vertical].map(|axis| [done.clone(), vec![(from, axis)]].concat())
                })
            })
            .collect();
    }
    all
}

fn tab(
    m: &mut WorkspaceManager,
    steps: &[(usize, SplitAxis)],
) -> Option<(WorkspaceId, Vec<PaneId>)> {
    let (ws, first) = m.create_workspace("t", std::env::temp_dir());
    let mut panes = vec![first];
    for &(from, axis) in steps {
        panes.push(m.split_pane(ws, panes[from], axis).ok()?);
    }
    Some((ws, panes))
}

fn look(m: &WorkspaceManager, ws: WorkspaceId) -> (SplitNode, PaneId, Vec<PaneId>) {
    let ws = m.workspace(ws).unwrap();
    (
        ws.layout.clone(),
        ws.active_pane,
        ws.panes.keys().copied().collect(),
    )
}

#[tokio::test]
async fn every_small_tab_answers_as_the_engine_does() {
    let dir = tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let server = IpcServer::start(dir.path(), mgr.clone()).await.unwrap();
    let client = IpcClient::from_home(dir.path()).unwrap();
    let mut twin = WorkspaceManager::new();
    let lock = || mgr.lock().unwrap();
    let mut cases = 0;
    for steps in (2..=4).flat_map(splits) {
        let count = steps.len() + 1;
        for (a, b) in (0..count).flat_map(|a| (0..count).map(move |b| (a, b))) {
            for side in PLACES {
                let made = tab(&mut lock(), &steps);
                assert_eq!(made, tab(&mut twin, &steps), "{steps:?}");
                let Some((ws, panes)) = made else { continue };
                let (pane, target) = (panes[a], panes[b]);
                let case = format!("{steps:?}: {pane} {side:?} {target}");
                let start = look(&lock(), ws);
                let before = lock().revision();

                let said = client.send(&place(ws, pane, target, side)).await;
                cases += 1;
                if pane == target {
                    assert!(said.is_err(), "{case}");
                    assert_eq!(look(&lock(), ws), start, "{case}");
                    assert_eq!(lock().revision(), before, "{case}");
                    continue;
                }
                let wanted = engine(&mut twin, ws, pane, target, side);
                assert_eq!(said.err(), wanted.clone().err(), "{case}");
                let after = look(&lock(), ws);
                assert_eq!(after, look(&twin, ws), "{case}");
                assert_eq!(after.2, start.2, "{case}");
                let changed = u64::from(wanted == Ok(true));
                assert_eq!(lock().revision(), before + changed, "{case}");
                if wanted.is_err() {
                    continue;
                }
                // Asking again: a side is already so, a swap goes back.
                client.send(&place(ws, pane, target, side)).await.unwrap();
                let _ = engine(&mut twin, ws, pane, target, side);
                if side == SwapWith {
                    assert_eq!(look(&lock(), ws).0, start.0, "{case}");
                } else {
                    assert_eq!(look(&lock(), ws), after, "{case}");
                    assert_eq!(lock().revision(), before + changed, "{case}");
                }
            }
        }
    }
    // 2 and 3 panes: all shapes. 4 panes: 48 shapes, 6 of them over the stack limit.
    assert_eq!(cases, 2 * 4 * 5 + 8 * 9 * 5 + 42 * 16 * 5);
    drop(server);
}

/// One raw line to the server, and the line it answers with.
async fn raw(server: &IpcServer, line: &str) -> String {
    let mut stream = TcpStream::connect(server.addr()).await.unwrap();
    stream.write_all(line.as_bytes()).await.unwrap();
    stream.write_all(b"\n").await.unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).await.unwrap();
    answer
}

#[tokio::test]
async fn a_broken_request_is_refused_and_changes_nothing() {
    let r = Rig::new(ROW).await;
    r.woke().await;
    let before = r.state();
    let good = json!({
        "cmd": "place_pane",
        "workspace_id": r.ws,
        "pane_id": r.panes[2],
        "target": r.panes[0],
        "place": "left_of",
    });
    let mut broken: Vec<Value> = Vec::new();
    for field in ["cmd", "workspace_id", "pane_id", "target", "place"] {
        let mut without = good.clone();
        without.as_object_mut().unwrap().remove(field);
        broken.push(without);
        for value in [
            json!(null),
            json!(-1),
            json!(1.5),
            json!("2"),
            json!([]),
            json!({}),
            json!(u64::MAX),
        ] {
            let mut wrong = good.clone();
            wrong[field] = value;
            broken.push(wrong);
        }
    }
    for name in ["LeftOf", "left-of", "swap", "", " above", "\u{e9}"] {
        let mut wrong = good.clone();
        wrong["place"] = json!(name);
        broken.push(wrong);
    }
    assert_eq!(broken.len(), 5 * 8 + 6);
    for command in broken {
        let line = json!({ "key": r.server.key(), "command": command }).to_string();
        let answer: Value = serde_json::from_str(&raw(&r.server, &line).await).unwrap();
        assert_eq!(answer["kind"], "error", "{line}");
        assert_eq!(r.state(), before, "{line}");
    }
    assert!(!r.woke().await);
    let line = json!({ "key": r.server.key(), "command": good }).to_string();
    let answer: Value = serde_json::from_str(&raw(&r.server, &line).await).unwrap();
    assert_eq!(answer, json!({ "kind": "ok" }));
    assert_eq!(r.columns(r.ws), r.ids(&[&[2], &[0], &[1]]));
}

#[tokio::test]
async fn old_tab_ids_count_for_it_as_for_focusing() {
    let r = Rig::new(ROW).await;
    let moved = r.panes[1];
    let third = r.mgr().create_workspace("three", std::env::temp_dir()).0;
    let tabs = [r.ws, r.other, third, 999];
    // Away, on to a third tab, then home again.
    for (from, to) in [(r.ws, r.other), (r.other, third), (third, r.ws)] {
        let mv = IpcCommand::MovePane {
            workspace_id: from,
            pane_id: moved,
            to_workspace: Some(to),
            name: None,
        };
        r.client.send(&mv).await.unwrap();
        for named in tabs {
            let focus = IpcCommand::FocusPane {
                workspace_id: named,
                pane_id: moved,
            };
            let reached = r.client.send(&focus).await.is_ok();
            let target = {
                let m = r.mgr();
                let ids = &m.workspace(to).unwrap().panes;
                *ids.keys().find(|&&id| id != moved).unwrap()
            };
            let cmd = place(named, moved, target, SwapWith);
            let placed = r.client.send(&cmd).await.is_ok();
            assert_eq!(placed, reached, "{cmd:?} while the pane is in {to}");
        }
    }
}
