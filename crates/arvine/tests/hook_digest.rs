use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arvine::hook::{run_digest, GateOut};
use arvine_mux::ipc::IpcServer;
use arvine_mux::whiteboard::DIGEST_BUDGET_BYTES;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};

struct Fx {
    home: TempDir,
    manager: Arc<Mutex<WorkspaceManager>>,
    ws: u64,
    p1: u64,
    _server: IpcServer,
}

async fn fx() -> Fx {
    let home = tempdir().unwrap();
    let mut mgr = WorkspaceManager::new();
    let (ws, p1) = mgr.create_workspace("w", PathBuf::from("."));
    mgr.split_pane(ws, p1, SplitAxis::Vertical).unwrap();
    let manager = Arc::new(Mutex::new(mgr));
    let server = IpcServer::start(home.path(), Arc::clone(&manager))
        .await
        .unwrap();
    Fx {
        home,
        manager,
        ws,
        p1,
        _server: server,
    }
}

fn note(f: &Fx, key: &str, text: &str) {
    f.manager
        .lock()
        .unwrap()
        .whiteboard_set(f.ws, key.into(), text.into(), Some(f.p1), false)
        .unwrap();
}

async fn hook_raw(
    home: &std::path::Path,
    ws: Option<String>,
    pane: Option<String>,
    bytes: Vec<u8>,
) -> GateOut {
    let home = home.to_path_buf();
    tokio::task::spawn_blocking(move || run_digest(&home, ws, pane, Cursor::new(bytes)))
        .await
        .unwrap()
}

async fn run_for(f: &Fx, event: &str) -> GateOut {
    hook_raw(
        f.home.path(),
        Some(f.ws.to_string()),
        Some(f.p1.to_string()),
        json!({"hook_event_name": event}).to_string().into_bytes(),
    )
    .await
}

fn context(out: &GateOut) -> String {
    let v: Value = serde_json::from_str(out.stdout.as_deref().expect("stdout")).unwrap();
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "SessionStart");
    v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn session_start_with_notes_injects_digest() {
    let f = fx().await;
    note(&f, "plan", "ship the board first");
    let out = run_for(&f, "SessionStart").await;
    assert_eq!(out.stderr, None);
    let text = context(&out);
    assert!(
        text.contains("Whiteboard (shared notes and discussion for this workspace):"),
        "{text}"
    );
    assert!(text.contains("plan") && text.contains("ship the board first"));
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_board_prints_nothing() {
    let f = fx().await;
    assert_eq!(run_for(&f, "SessionStart").await, GateOut::default());
}

#[tokio::test(flavor = "multi_thread")]
async fn other_events_print_nothing_even_with_notes() {
    let f = fx().await;
    note(&f, "plan", "text");
    for name in [
        "UserPromptSubmit",
        "Stop",
        "SubagentStop",
        "PostToolUse",
        "",
    ] {
        let out = run_for(&f, name).await;
        assert_eq!(out, GateOut::default(), "event {name:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn arvine_not_running_prints_nothing() {
    let home = tempdir().unwrap();
    let out = hook_raw(
        home.path(),
        Some("1".into()),
        Some("1".into()),
        json!({"hook_event_name": "SessionStart"})
            .to_string()
            .into_bytes(),
    )
    .await;
    assert_eq!(out, GateOut::default());
}

#[tokio::test(flavor = "multi_thread")]
async fn unusable_input_prints_nothing() {
    let f = fx().await;
    note(&f, "plan", "text");
    let (w, p) = (Some(f.ws.to_string()), Some(f.p1.to_string()));
    let h = f.home.path();
    let ok = json!({"hook_event_name": "SessionStart"})
        .to_string()
        .into_bytes();
    let outs = [
        hook_raw(h, w.clone(), p.clone(), b"not json".to_vec()).await,
        hook_raw(h, w.clone(), p.clone(), Vec::new()).await,
        hook_raw(h, w.clone(), p.clone(), b"{}".to_vec()).await,
        hook_raw(h, None, p.clone(), ok.clone()).await,
        hook_raw(h, w.clone(), None, ok.clone()).await,
        hook_raw(h, w.clone(), Some("abc".into()), ok.clone()).await,
        hook_raw(h, Some("x".into()), p.clone(), ok.clone()).await,
    ];
    for (i, o) in outs.iter().enumerate() {
        assert_eq!(o.stdout, None, "case {i}");
        assert_eq!(o.stderr, None, "case {i}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn digest_fits_the_budget() {
    let f = fx().await;
    for i in 0..40 {
        note(&f, &format!("note-{i:02}"), &"x".repeat(500));
    }
    let text = context(&run_for(&f, "SessionStart").await);
    assert!(text.len() <= DIGEST_BUDGET_BYTES, "{}", text.len());
    assert!(text.contains("more"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn barn_entries_never_show_up() {
    let f = fx().await;
    let value = json!({"id": "c1", "tool": "Bash", "input": "SECRETBARNMARK"}).to_string();
    f.manager
        .lock()
        .unwrap()
        .feed_post(f.ws, f.p1, value)
        .unwrap();
    assert_eq!(run_for(&f, "SessionStart").await, GateOut::default());
    note(&f, "plan", "text");
    let text = context(&run_for(&f, "SessionStart").await);
    assert!(
        !text.contains("SECRETBARNMARK") && !text.contains("feed/"),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn running_twice_gives_the_same_output() {
    let f = fx().await;
    note(&f, "plan", "text");
    let a = run_for(&f, "SessionStart").await;
    let b = run_for(&f, "SessionStart").await;
    assert!(a.stdout.is_some());
    assert_eq!(a, b);
}
