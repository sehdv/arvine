use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::mailbox::{MailRecipient, MAX_BODY_BYTES, MAX_MESSAGES_PER_WORKSPACE};
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};
use tempfile::tempdir;

#[test]
fn direct_and_broadcast_mail_stay_scoped_to_workspace_and_support_ack() {
    let mut mgr = WorkspaceManager::new();
    let (ws1, p1) = mgr.create_workspace("alpha", PathBuf::from("."));
    let p2 = mgr.split_pane(ws1, p1, SplitAxis::Horizontal).unwrap();
    let p3 = mgr.split_pane(ws1, p2, SplitAxis::Vertical).unwrap();
    let (ws2, other_pane) = mgr.create_workspace("beta", PathBuf::from("."));

    // Direct message p1 -> p2
    let m1 = mgr
        .send_mail(
            ws1,
            p1,
            MailRecipient::Pane(p2),
            Some("review".into()),
            "please check parser.rs".into(),
        )
        .unwrap();
    assert_eq!(m1.from_pane, p1);
    assert_eq!(mgr.unread_mail_count(ws1, p2), 1);
    assert_eq!(mgr.unread_mail_count(ws1, p3), 0);
    assert_eq!(mgr.unread_mail_count(ws2, other_pane), 0);

    // Broadcast from p1 reaches p2 and p3, but not p1 and not ws2.
    let m2 = mgr
        .send_mail(ws1, p1, MailRecipient::All, None, "build is green".into())
        .unwrap();
    assert_eq!(mgr.unread_mail_count(ws1, p1), 0);
    assert_eq!(mgr.unread_mail_count(ws1, p2), 2);
    assert_eq!(mgr.unread_mail_count(ws1, p3), 1);
    assert_eq!(mgr.unread_mail_count(ws2, other_pane), 0);

    let p2_unread = mgr.inbox(ws1, p2, true).unwrap();
    assert_eq!(p2_unread.len(), 2);
    assert_eq!(p2_unread[0].id, m1.id);
    assert_eq!(p2_unread[1].id, m2.id);

    // Acking m1 for p2 marks it read for p2 only.
    mgr.ack_mail(ws1, p2, m1.id).unwrap();
    assert_eq!(mgr.unread_mail_count(ws1, p2), 1);
    assert_eq!(mgr.inbox(ws1, p2, true).unwrap().len(), 1);
    assert_eq!(mgr.inbox(ws1, p2, false).unwrap().len(), 2);

    // Cross-workspace direct send must fail cleanly.
    assert!(mgr
        .send_mail(ws1, p1, MailRecipient::Pane(other_pane), None, "hi".into())
        .is_err());
    // Empty body must fail cleanly.
    assert!(mgr
        .send_mail(ws1, p1, MailRecipient::Pane(p2), None, "   ".into())
        .is_err());
    // Acking a message not addressed to p3 must fail cleanly.
    assert!(mgr.ack_mail(ws1, p3, m1.id).is_err());
}

#[test]
fn mailbox_enforces_ring_cap_utf8_body_cap_and_reclaims_memory_on_close() {
    let mut mgr = WorkspaceManager::new();
    let (ws1, p1) = mgr.create_workspace("alpha", PathBuf::from("."));
    let p2 = mgr.split_pane(ws1, p1, SplitAxis::Horizontal).unwrap();

    // Exceed ring buffer cap -> bounded to MAX_MESSAGES_PER_WORKSPACE, newest retained.
    for i in 0..(MAX_MESSAGES_PER_WORKSPACE + 40) {
        mgr.send_mail(ws1, p1, MailRecipient::Pane(p2), None, format!("msg-{i}"))
            .unwrap();
    }
    let inbox = mgr.inbox(ws1, p2, false).unwrap();
    assert_eq!(inbox.len(), MAX_MESSAGES_PER_WORKSPACE);
    assert_eq!(inbox[0].body, "msg-40");
    assert_eq!(
        inbox.last().unwrap().body,
        format!("msg-{}", MAX_MESSAGES_PER_WORKSPACE + 39)
    );

    // Multi-byte UTF-8 body exceeding MAX_BODY_BYTES truncates cleanly on a char boundary.
    let huge = "λ".repeat(MAX_BODY_BYTES);
    let capped = mgr
        .send_mail(ws1, p1, MailRecipient::Pane(p2), None, huge)
        .unwrap();
    assert!(capped.body.len() <= MAX_BODY_BYTES);
    assert!(capped.body.chars().all(|c| c == 'λ'));

    // Closing p2 reclaims direct mail addressed to p2 immediately.
    mgr.close_pane(ws1, p2).unwrap();
    let ws = mgr.workspace(ws1).unwrap();
    assert!(
        ws.mailbox.is_empty(),
        "closing recipient pane should reclaim its direct messages from RAM"
    );
}

#[tokio::test]
async fn ipc_roundtrips_mail_send_inbox_and_ack() {
    let home = tempdir().unwrap();
    let manager = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws_id, p1, p2) = {
        let mut mgr = manager.lock().unwrap();
        let (ws, a) = mgr.create_workspace("ws", PathBuf::from("."));
        let b = mgr.split_pane(ws, a, SplitAxis::Horizontal).unwrap();
        (ws, a, b)
    };

    let server = IpcServer::start(home.path(), Arc::clone(&manager))
        .await
        .unwrap();
    let client = IpcClient::from_home(home.path()).unwrap();

    let sent = client
        .send(&IpcCommand::SendMail {
            workspace_id: ws_id,
            from_pane: p1,
            to: MailRecipient::Pane(p2),
            subject: Some("sync".into()),
            body: "ready for review".into(),
        })
        .await
        .unwrap();
    let msg_id = match sent {
        IpcResponse::MailSent { message } => {
            assert_eq!(message.body, "ready for review");
            message.id
        }
        other => panic!("unexpected response: {other:?}"),
    };

    match client
        .send(&IpcCommand::ReadInbox {
            workspace_id: ws_id,
            pane_id: p2,
            unread_only: true,
        })
        .await
        .unwrap()
    {
        IpcResponse::MailInbox { messages } => {
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].id, msg_id);
        }
        other => panic!("unexpected response: {other:?}"),
    }

    client
        .send(&IpcCommand::AckMail {
            workspace_id: ws_id,
            pane_id: p2,
            message_id: msg_id,
        })
        .await
        .unwrap();

    match client
        .send(&IpcCommand::ReadInbox {
            workspace_id: ws_id,
            pane_id: p2,
            unread_only: true,
        })
        .await
        .unwrap()
    {
        IpcResponse::MailInbox { messages } => assert!(messages.is_empty()),
        other => panic!("unexpected response: {other:?}"),
    }

    server.shutdown();
}
