use std::path::PathBuf;

use arvine_mux::mailbox::MailRecipient;
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

fn idle(_: u64) -> bool {
    true
}

/// Acking part of an already-nudged batch (any message, including the newest)
/// must not nudge again for mail that was already announced.
#[test]
fn partial_ack_of_nudged_batch_does_not_renudge() {
    for ack_index in 0..3 {
        let mut m = WorkspaceManager::new();
        let (ws, p1) = m.create_workspace("ws", PathBuf::from("."));
        let p2 = m.split_pane(ws, p1, SplitAxis::Horizontal).unwrap();
        m.set_pane_wake(ws, p2, true).unwrap();
        let ids: Vec<_> = (0..3)
            .map(|i| {
                m.send_mail(ws, p1, MailRecipient::Pane(p2), None, format!("m{i}"))
                    .unwrap()
                    .id
            })
            .collect();
        assert_eq!(m.mail_wake_due(&idle), vec![(ws, p2, 3)]);
        m.ack_mail(ws, p2, ids[ack_index]).unwrap();
        assert!(
            m.mail_wake_due(&idle).is_empty(),
            "acking message {ack_index} of a nudged batch nudged again"
        );
    }
}
