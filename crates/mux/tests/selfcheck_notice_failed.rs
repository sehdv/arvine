//! The Failed notice kind: what replaces what, what clears it, and its serde word.

use std::path::PathBuf;

use arvine_mux::ipc::IpcCommand;
use arvine_mux::workspace::{
    NoticeKind, Notification, PaneId, PaneState, SplitAxis, WorkspaceId, WorkspaceManager,
};
use NoticeKind::{Failed, Finished, NeedsInput};

const KINDS: [NoticeKind; 3] = [NeedsInput, Finished, Failed];

/// The notice on `pane`, as (title, body, kind).
type Seen = Option<(Option<String>, String, NoticeKind)>;

fn seen(m: &WorkspaceManager, ws: WorkspaceId, pane: PaneId) -> Seen {
    let n = m.workspace(ws).expect("ws").panes[&pane]
        .notification
        .clone();
    n.map(|n| (n.title, n.body, n.kind))
}

fn raise(
    m: &mut WorkspaceManager,
    ws: WorkspaceId,
    pane: PaneId,
    body: &str,
    kind: Option<NoticeKind>,
) {
    m.notify_pane_as(ws, pane, None, body.into(), kind)
        .expect("notify");
}

/// New notices: every kind stated, and the two kinds the text can give without a label.
fn arrivals() -> Vec<(&'static str, Option<NoticeKind>, NoticeKind)> {
    let mut all: Vec<_> = KINDS.map(|k| ("stated", Some(k), k)).into();
    all.push(("needs your permission", None, NeedsInput));
    all.push(("build done", None, Finished));
    all
}

/// The only pairs where the unread notice stays.
fn keeps(old: NoticeKind, new: NoticeKind) -> bool {
    new == Finished && (old == NeedsInput || old == Failed)
}

#[test]
fn every_ordered_pair_and_triple_of_kinds() {
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    let olds = [None, Some(NeedsInput), Some(Finished), Some(Failed)];
    for old in olds {
        for (body, stated, kind) in arrivals() {
            for (body2, stated2, kind2) in arrivals() {
                m.clear_notice(ws, p);
                if let Some(old) = old {
                    m.notify_pane_as(ws, p, Some("old".into()), "first".into(), Some(old))
                        .expect("notify");
                }
                let mut want: Seen = old.map(|k| (Some("old".into()), "first".into(), k));
                for (body, stated, kind) in [(body, stated, kind), (body2, stated2, kind2)] {
                    raise(&mut m, ws, p, body, stated);
                    if !want.as_ref().is_some_and(|w| keeps(w.2, kind)) {
                        want = Some((None, body.into(), kind));
                    }
                    assert_eq!(seen(&m, ws, p), want, "{old:?} then {kind:?}, {kind2:?}");
                }
            }
        }
    }
}

#[test]
fn a_second_failure_takes_the_new_text() {
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    raise(&mut m, ws, p, "exit 1", Some(Failed));
    raise(&mut m, ws, p, "exit 2", Some(Failed));
    assert_eq!(seen(&m, ws, p), Some((None, "exit 2".into(), Failed)));
}

#[test]
fn the_text_never_makes_a_failed_notice() {
    let cases = [
        ("failed", Finished),
        ("FAILED", Finished),
        ("Failure", Finished),
        ("error: exit status 1", Finished),
        ("the program crashed", Finished),
        ("panicked, aborted, killed", Finished),
        ("", Finished),
        ("permission error", NeedsInput),
        ("could not start: failed", NeedsInput),
    ];
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    for (text, want) in cases {
        for (title, body) in [(None, text), (Some(text), "")] {
            m.clear_notice(ws, p);
            m.notify_pane(ws, p, title.map(String::from), body.into())
                .expect("notify");
            assert_eq!(seen(&m, ws, p).map(|n| n.2), Some(want), "{text:?}");
        }
    }
}

#[test]
fn serde_words_both_ways() {
    for (kind, word) in [
        (NeedsInput, "\"needs-input\""),
        (Finished, "\"finished\""),
        (Failed, "\"failed\""),
    ] {
        assert_eq!(serde_json::to_string(&kind).expect("ser"), word);
        assert_eq!(serde_json::from_str::<NoticeKind>(word).expect("de"), kind);
        let n = Notification {
            title: None,
            body: "x".into(),
            kind,
        };
        let json = serde_json::to_string(&n).expect("ser");
        assert_eq!(serde_json::from_str::<Notification>(&json).expect("de"), n);
    }
    let old: Notification = serde_json::from_str(r#"{"title":null,"body":"failed"}"#).expect("de");
    assert_eq!(old.kind, Finished);
    for word in ["\"Failed\"", "\"fail\"", "\"error\""] {
        assert!(serde_json::from_str::<NoticeKind>(word).is_err(), "{word}");
    }
}

#[test]
fn visits_and_input_clear_a_failure_and_only_there() {
    type Visit = fn(&mut WorkspaceManager, WorkspaceId, PaneId);
    // (how, does it also clear the other pane of the same workspace)
    let visits: [(Visit, bool); 3] = [
        (|m, ws, p| m.clear_notice(ws, p), false),
        // The workspace was not shown, so focusing shows all of it.
        (|m, ws, p| m.focus_pane(ws, p).expect("focus"), true),
        (|m, ws, _| m.select_workspace(ws).expect("select"), true),
    ];
    for (i, (visit, clears_sibling)) in visits.into_iter().enumerate() {
        let mut m = WorkspaceManager::new();
        let (ws, a) = m.create_workspace("w", PathBuf::from("."));
        let b = m.split_pane(ws, a, SplitAxis::Horizontal).expect("split");
        let (other, c) = m.create_workspace("x", PathBuf::from("."));
        m.select_workspace(other).expect("select");
        for (w, p) in [(ws, a), (ws, b), (other, c)] {
            raise(&mut m, w, p, "boom", Some(Failed));
        }
        visit(&mut m, ws, a);
        assert_eq!(seen(&m, ws, a), None, "visit {i}");
        assert_eq!(seen(&m, ws, b).is_none(), clears_sibling, "visit {i}");
        assert_eq!(seen(&m, other, c).map(|n| n.2), Some(Failed), "visit {i}");
        raise(&mut m, ws, a, "done", None);
        assert_eq!(seen(&m, ws, a).map(|n| n.2), Some(Finished), "visit {i}");
    }
}

#[test]
fn focusing_in_the_shown_workspace_clears_only_that_failure() {
    let mut m = WorkspaceManager::new();
    let (ws, a) = m.create_workspace("w", PathBuf::from("."));
    let b = m.split_pane(ws, a, SplitAxis::Horizontal).expect("split");
    m.select_workspace(ws).expect("select");
    for p in [a, b] {
        raise(&mut m, ws, p, "boom", Some(Failed));
    }
    m.focus_pane(ws, a).expect("focus");
    assert_eq!(seen(&m, ws, a), None);
    assert_eq!(seen(&m, ws, b).map(|n| n.2), Some(Failed));
}

/// The words that meant "waits on the user" before Failed existed (copied from that code).
const WAITING: [&str; 10] = [
    "permission",
    "approve",
    "needs approval",
    "requires approval",
    "waiting for input",
    "waiting for your input",
    "needs your",
    "needs input",
    "could not start",
    "could not detach",
];

#[test]
fn no_mix_of_words_makes_the_text_say_failed() {
    let huge = "failed ".repeat(20_000);
    let bad = [
        "failed",
        "Failed:",
        "ERROR",
        "exit code 101",
        "SIGSEGV",
        "fehlgeschlagen \u{2717} \u{5931}\u{6557}",
        "kind=failed",
        "{\"kind\":\"failed\"}",
        "\r\nfailed\r\n",
        "\u{1b}]9;failed\u{7}",
        huge.as_str(),
    ];
    let other = WAITING.iter().copied().chain(["", "done"]);
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    let mut ran = 0;
    for word in other {
        let want = if WAITING.contains(&word) {
            NeedsInput
        } else {
            Finished
        };
        for fail in bad {
            for (title, body) in [
                (None, format!("{fail} {word}")),
                (None, format!("{} {fail}", word.to_ascii_uppercase())),
                (Some(fail.to_string()), word.to_string()),
                (Some(word.to_string()), fail.to_string()),
            ] {
                m.clear_notice(ws, p);
                m.notify_pane(ws, p, title, body).expect("notify");
                assert_eq!(
                    seen(&m, ws, p).map(|n| n.2),
                    Some(want),
                    "{word} / {fail:.40}"
                );
                ran += 1;
            }
        }
    }
    assert_eq!(ran, 12 * 11 * 4);
}

#[test]
fn every_sequence_of_five_events_matches_the_rule() {
    // None is the user's input; the rest are (body, stated kind, resulting kind).
    let mut events = vec![None];
    events.extend(arrivals().into_iter().map(Some));
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    let total = events.len().pow(5);
    for run in 0..total {
        m.clear_notice(ws, p);
        let mut want: Option<NoticeKind> = None;
        let mut rest = run;
        let mut trail = Vec::new();
        for _ in 0..5 {
            let event = events[rest % events.len()];
            rest /= events.len();
            match event {
                None => {
                    m.clear_notice(ws, p);
                    want = None;
                }
                Some((body, stated, kind)) => {
                    raise(&mut m, ws, p, body, stated);
                    if !want.is_some_and(|old| keeps(old, kind)) {
                        want = Some(kind);
                    }
                }
            }
            trail.push(event.map(|e| e.2));
            assert_eq!(seen(&m, ws, p).map(|n| n.2), want, "{trail:?}");
        }
    }
    assert_eq!(total, 7776);
}

#[test]
fn a_saved_pane_keeps_its_failure() {
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    raise(&mut m, ws, p, "exit 1", Some(Failed));
    let json = serde_json::to_string(&m.workspace(ws).expect("ws").panes[&p]).expect("ser");
    let mut pane: PaneState = serde_json::from_str(&json).expect("de");
    pane.notify(None, "done".into(), None);
    assert_eq!(
        pane.notification.map(|n| (n.body, n.kind)),
        Some(("exit 1".into(), Failed))
    );
}

#[test]
fn a_failure_is_unread_and_bad_targets_stay_errors() {
    let mut m = WorkspaceManager::new();
    let (ws, p) = m.create_workspace("w", PathBuf::from("."));
    for (w, pane) in [(ws + 9, p), (ws, p + 9)] {
        assert!(m
            .notify_pane_as(w, pane, None, "x".into(), Some(Failed))
            .is_err());
    }
    assert_eq!(m.next_unread_pane(), None);
    raise(&mut m, ws, p, "exit 1", Some(Failed));
    assert_eq!(m.next_unread_pane(), Some((ws, p)));
    let before = m.revision();
    m.clear_notice(ws, p);
    assert!(m.revision() > before);
    assert_eq!(m.next_unread_pane(), None);
}

#[test]
fn a_notify_request_carries_failed_both_ways() {
    let sent = IpcCommand::Notify {
        workspace_id: 1,
        pane_id: 2,
        title: None,
        body: "exit 1".into(),
        kind: Some(Failed),
    };
    let json = serde_json::to_string(&sent).expect("ser");
    assert!(json.contains("\"failed\""), "{json}");
    let got: IpcCommand = serde_json::from_str(&json).expect("de");
    assert!(
        matches!(
            got,
            IpcCommand::Notify {
                kind: Some(Failed),
                ..
            }
        ),
        "{json}"
    );
}
