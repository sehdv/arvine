use std::path::PathBuf;

use arvine_mux::mailbox::MailRecipient;
use arvine_mux::workspace::{PaneState, SplitAxis, WorkspaceManager};

fn setup() -> (WorkspaceManager, u64, u64, u64) {
    let mut mgr = WorkspaceManager::new();
    let (ws, p1) = mgr.create_workspace("ws", PathBuf::from("."));
    let p2 = mgr.split_pane(ws, p1, SplitAxis::Horizontal).unwrap();
    (mgr, ws, p1, p2)
}

fn idle(_: u64) -> bool {
    true
}

#[test]
fn not_opted_in_never_due() {
    let (mut m, ws, p1, p2) = setup();
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "x".into())
        .unwrap();
    assert!(m.mail_wake_due(&idle).is_empty());
}

#[test]
fn due_once_per_batch_then_again_for_new_mail() {
    let (mut m, ws, p1, p2) = setup();
    m.set_pane_wake(ws, p2, true).unwrap();
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "x".into())
        .unwrap();
    assert_eq!(m.mail_wake_due(&idle), vec![(ws, p2, 1)]);
    assert!(m.mail_wake_due(&idle).is_empty());
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "y".into())
        .unwrap();
    assert_eq!(m.mail_wake_due(&idle), vec![(ws, p2, 2)]);
}

#[test]
fn busy_pane_is_retried_until_idle() {
    let (mut m, ws, p1, p2) = setup();
    m.set_pane_wake(ws, p2, true).unwrap();
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "x".into())
        .unwrap();
    assert!(m.mail_wake_due(&|_| false).is_empty());
    assert_eq!(m.mail_wake_due(&idle).len(), 1);
    assert!(m.mail_wake_due(&idle).is_empty());
}

#[test]
fn ended_pane_never_due() {
    let (mut m, ws, p1, p2) = setup();
    m.set_pane_wake(ws, p2, true).unwrap();
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "x".into())
        .unwrap();
    m.workspace_mut(ws)
        .unwrap()
        .panes
        .get_mut(&p2)
        .unwrap()
        .alive = false;
    assert!(m.mail_wake_due(&idle).is_empty());
}

#[test]
fn take_unread_clears_then_new_mail_due() {
    let (mut m, ws, p1, p2) = setup();
    m.set_pane_wake(ws, p2, true).unwrap();
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "x".into())
        .unwrap();
    assert_eq!(m.mail_wake_due(&idle).len(), 1);
    m.take_unread(ws, p2, None).unwrap();
    assert!(m.mail_wake_due(&idle).is_empty());
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "y".into())
        .unwrap();
    assert_eq!(m.mail_wake_due(&idle), vec![(ws, p2, 1)]);
}

#[test]
fn set_pane_wake_errors_and_off_clears() {
    let (mut m, ws, p1, p2) = setup();
    assert!(m.set_pane_wake(99, p1, true).is_err());
    assert!(m.set_pane_wake(ws, 99, true).is_err());
    m.set_pane_wake(ws, p2, true).unwrap();
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "x".into())
        .unwrap();
    assert_eq!(m.mail_wake_due(&idle).len(), 1);
    m.set_pane_wake(ws, p2, false).unwrap();
    let p = &m.workspace(ws).unwrap().panes[&p2];
    assert!(!p.wake_on_mail && p.wake_sent_for.is_none());
    assert!(m.mail_wake_due(&idle).is_empty());
}

#[test]
fn revision_bumps_only_on_change() {
    let (mut m, ws, _p1, p2) = setup();
    let r0 = m.revision();
    m.set_pane_wake(ws, p2, false).unwrap();
    assert_eq!(m.revision(), r0);
    m.set_pane_wake(ws, p2, true).unwrap();
    let r1 = m.revision();
    assert!(r1 > r0);
    m.set_pane_wake(ws, p2, true).unwrap();
    assert_eq!(m.revision(), r1);
    m.mail_wake_due(&idle);
    assert_eq!(m.revision(), r1);
}

#[test]
fn all_mail_reaches_each_opted_in_pane_once() {
    let (mut m, ws, p1, p2) = setup();
    m.set_pane_wake(ws, p1, true).unwrap();
    m.set_pane_wake(ws, p2, true).unwrap();
    let p3 = m.split_pane(ws, p2, SplitAxis::Vertical).unwrap();
    m.set_pane_wake(ws, p3, true).unwrap();
    m.send_mail(ws, p1, MailRecipient::All, None, "hi".into())
        .unwrap();
    let mut got: Vec<u64> = m.mail_wake_due(&idle).into_iter().map(|d| d.1).collect();
    got.sort();
    assert_eq!(got, vec![p2, p3]);
    assert!(m.mail_wake_due(&idle).is_empty());
}

#[test]
fn old_json_without_new_fields_loads() {
    let (m, ws, p1, _p2) = setup();
    let mut v = serde_json::to_value(&m.workspace(ws).unwrap().panes[&p1]).unwrap();
    v.as_object_mut().unwrap().remove("wake_on_mail");
    let p: PaneState = serde_json::from_value(v).unwrap();
    assert!(!p.wake_on_mail && p.wake_sent_for.is_none());
}

fn send3(m: &mut WorkspaceManager, ws: u64, p1: u64, p2: u64) -> Vec<u64> {
    (0..3)
        .map(|i| {
            m.send_mail(ws, p1, MailRecipient::Pane(p2), None, format!("m{i}"))
                .unwrap()
                .id
        })
        .collect()
}

#[test]
fn partial_ack_never_renudges() {
    for i in 0..3 {
        let (mut m, ws, p1, p2) = setup();
        m.set_pane_wake(ws, p2, true).unwrap();
        let ids = send3(&mut m, ws, p1, p2);
        assert_eq!(m.mail_wake_due(&idle).len(), 1);
        m.ack_mail(ws, p2, ids[i]).unwrap();
        assert!(m.mail_wake_due(&idle).is_empty(), "ack {i}");
        assert!(m.mail_wake_due(&idle).is_empty(), "ack {i} again");
    }
}

#[test]
fn ack_all_then_new_mail_nudges_once() {
    let (mut m, ws, p1, p2) = setup();
    m.set_pane_wake(ws, p2, true).unwrap();
    let ids = send3(&mut m, ws, p1, p2);
    assert_eq!(m.mail_wake_due(&idle).len(), 1);
    for id in ids {
        m.ack_mail(ws, p2, id).unwrap();
    }
    assert!(m.mail_wake_due(&idle).is_empty());
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "n".into())
        .unwrap();
    assert_eq!(m.mail_wake_due(&idle), vec![(ws, p2, 1)]);
    assert!(m.mail_wake_due(&idle).is_empty());
}

#[test]
fn ack_newest_then_new_mail_nudges_once() {
    let (mut m, ws, p1, p2) = setup();
    m.set_pane_wake(ws, p2, true).unwrap();
    let a = m
        .send_mail(ws, p1, MailRecipient::Pane(p2), None, "a".into())
        .unwrap()
        .id;
    let b = m
        .send_mail(ws, p1, MailRecipient::Pane(p2), None, "b".into())
        .unwrap()
        .id;
    assert_eq!(m.mail_wake_due(&idle).len(), 1);
    m.ack_mail(ws, p2, b).unwrap();
    assert!(m.mail_wake_due(&idle).is_empty());
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "c".into())
        .unwrap();
    assert_eq!(m.mail_wake_due(&idle), vec![(ws, p2, 2)]);
    assert!(m.mail_wake_due(&idle).is_empty());
    let _ = a;
}

#[test]
fn wake_off_then_on_renudges_unread_once() {
    let (mut m, ws, p1, p2) = setup();
    m.set_pane_wake(ws, p2, true).unwrap();
    m.send_mail(ws, p1, MailRecipient::Pane(p2), None, "x".into())
        .unwrap();
    assert_eq!(m.mail_wake_due(&idle).len(), 1);
    m.set_pane_wake(ws, p2, false).unwrap();
    m.set_pane_wake(ws, p2, true).unwrap();
    assert_eq!(m.mail_wake_due(&idle), vec![(ws, p2, 1)]);
    assert!(m.mail_wake_due(&idle).is_empty());
}
