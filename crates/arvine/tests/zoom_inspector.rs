use std::path::PathBuf;

use arvine_mux::mailbox::MailRecipient;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

#[test]
fn workspace_split_and_focus_change_active_pane_while_previous_pane_remains_present() {
    let mut mgr = WorkspaceManager::new();
    let (ws_id, p1) = mgr.create_workspace("zoom-ws", PathBuf::from("."));

    // 1. Horizontal split creates a new pane and moves active_pane to it while p1 stays in ws.panes.
    let p2 = mgr.split_pane(ws_id, p1, SplitAxis::Horizontal).unwrap();
    let ws = mgr.workspace(ws_id).unwrap();
    assert_eq!(ws.active_pane, p2);
    assert!(ws.panes.contains_key(&p1));
    assert!(ws.panes.contains_key(&p2));

    // 2. Vertical split from p1 likewise moves active_pane to p3 while p1 stays in ws.panes.
    mgr.focus_pane(ws_id, p1).unwrap();
    let p3 = mgr.split_pane(ws_id, p1, SplitAxis::Vertical).unwrap();
    let ws = mgr.workspace(ws_id).unwrap();
    assert_eq!(ws.active_pane, p3);
    assert!(ws.panes.contains_key(&p1));
    assert!(ws.panes.contains_key(&p3));

    // 3. Focusing another pane in the same workspace (e.g. Palette FocusPane or IPC focus)
    //    changes active_pane while the previously zoomed pane remains in ws.panes.
    mgr.focus_pane(ws_id, p1).unwrap();
    assert_eq!(mgr.workspace(ws_id).unwrap().active_pane, p1);
    mgr.focus_pane(ws_id, p2).unwrap();
    let ws = mgr.workspace(ws_id).unwrap();
    assert_eq!(ws.active_pane, p2);
    assert!(ws.panes.contains_key(&p1));

    // 4. Jumping to next unread pane in the same workspace also changes active_pane
    //    while the previously zoomed pane remains in ws.panes.
    mgr.focus_pane(ws_id, p1).unwrap();
    mgr.send_mail(ws_id, p1, MailRecipient::Pane(p3), None, "ping".into())
        .unwrap();
    let (unread_ws, unread_pane) = mgr.next_unread_pane().expect("unread pane expected");
    assert_eq!((unread_ws, unread_pane), (ws_id, p3));
    mgr.focus_pane(unread_ws, unread_pane).unwrap();
    let ws = mgr.workspace(ws_id).unwrap();
    assert_eq!(ws.active_pane, p3);
    assert!(ws.panes.contains_key(&p1));
}

#[test]
fn zoomed_pane_reconciles_against_active_pane_in_render() {
    let gui_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/gui/mod.rs");
    let src = std::fs::read_to_string(&gui_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", gui_path.display()));

    let render_start = src
        .find("impl Render for ArvineView")
        .expect("crates/arvine/src/gui/mod.rs should implement Render for ArvineView");
    let render_body = &src[render_start..];

    let layout_pos = render_body
        .find("let zoomed_node")
        .expect("ArvineView::render should derive zoomed_node from self.zoomed_pane");
    let reconcile_section = &render_body[..layout_pos];

    // Before building `zoomed_node` / `effective_layout`, render() must reconcile
    // `self.zoomed_pane` against `ws.active_pane` (not only `ws.panes.contains_key`).
    // Otherwise splitting a zoomed pane, focusing another pane via the Command Palette
    // or IPC, or jumping to an unread pane in the same workspace leaves `zoomed_pane`
    // rendering the old unfocused pane while `write_active_pty` routes all keystrokes
    // to the hidden `ws.active_pane`.
    let checks_active_pane = reconcile_section.contains("active_pane");
    assert!(
        checks_active_pane,
        "ArvineView::render only checks `ws.panes.contains_key(&zpid)` and never reconciles \
         `self.zoomed_pane` against `ws.active_pane` before rendering `zoomed_node`; \
         splitting a zoomed pane, focusing another pane via Palette/IPC, or jumping to an \
         unread pane leaves the old pane zoomed on screen while typing goes to the hidden active_pane"
    );
}
