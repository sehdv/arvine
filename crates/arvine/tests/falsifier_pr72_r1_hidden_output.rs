//! Guards for "output of a pane that is not on screen does not redraw the window": which panes
//! count as drawn, and which reports of a pane change what the window shows of it.
#![allow(warnings, clippy::all)]

use std::path::PathBuf;

use arvine::gui::cwd::apply_reports;
use arvine::gui::poll_dirty::{apply_events, drawn_panes};
use arvine_mux::osc::{OscEvent, OscParser};
use arvine_mux::workspace::{AgentKind, NoticeKind, Notification, SplitAxis, WorkspaceManager};

/// Every layout of 1-3 workspaces with 1-4 panes, every focus, every zoom, Code Peek on and off.
#[test]
fn keeps_drawn_panes_equal_to_what_render_draws() {
    const UNKNOWN: u64 = 9_999;
    let mut cases = 0;
    for workspaces in 1..=3usize {
        for panes in 1..=4usize {
            let mut m = WorkspaceManager::new();
            let mut made: Vec<(u64, Vec<u64>)> = Vec::new();
            for w in 0..workspaces {
                let (ws, first) = m.create_workspace(format!("w{w}"), PathBuf::from("."));
                let mut ids = vec![first];
                while ids.len() < panes {
                    let id = m
                        .split_pane(ws, first, SplitAxis::Horizontal)
                        .expect("split");
                    ids.push(id);
                }
                ids.sort();
                made.push((ws, ids));
            }
            let mut zooms = vec![None, Some(UNKNOWN)];
            zooms.extend(
                made.iter()
                    .flat_map(|(_, ids)| ids.iter().copied().map(Some)),
            );

            for (ws, ids) in &made {
                for &focused in ids {
                    m.focus_pane(*ws, focused).expect("focus");
                    for &zoom in &zooms {
                        for peek in [false, true] {
                            let want = if peek {
                                Vec::new()
                            } else if zoom == Some(focused) {
                                vec![focused]
                            } else {
                                ids.clone()
                            };
                            let mut got = drawn_panes(&m, zoom, peek);
                            got.sort();
                            assert_eq!(
                                got, want,
                                "{workspaces} workspaces of {panes}: workspace {ws}, \
                                 focus {focused}, zoom {zoom:?}, peek {peek}"
                            );
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 1080);
}

/// A pane that moves or closes is drawn, or not, with the workspace it is in now.
#[test]
fn keeps_drawn_panes_after_a_move_and_a_close() {
    use arvine_mux::workspace::MoveTarget;
    let mut m = WorkspaceManager::new();
    let (home, a) = m.create_workspace("home", PathBuf::from("."));
    let b = m.split_pane(home, a, SplitAxis::Horizontal).expect("split");
    let away = m
        .move_pane(home, b, MoveTarget::New { name: None })
        .expect("move");
    assert_eq!(drawn_panes(&m, None, false), [b], "the moved pane is shown");
    assert_eq!(drawn_panes(&m, Some(a), false), [b], "zoom left behind");
    m.select_workspace(home).expect("select");
    assert_eq!(drawn_panes(&m, None, false), [a], "back home");
    assert_eq!(drawn_panes(&m, Some(b), false), [a], "zoom moved away");
    m.close_workspace(home).expect("close");
    assert_eq!(drawn_panes(&m, None, false), [b], "the other takes over");
    m.close_workspace(away).expect("close");
    assert_eq!(drawn_panes(&m, None, false), Vec::<u64>::new(), "none left");
    assert_eq!(drawn_panes(&m, Some(b), false), Vec::<u64>::new(), "none");
}

#[derive(Clone, Copy, Debug)]
enum Report {
    /// Title and the agent it names.
    Title(&'static str, Option<AgentKind>),
    /// Title, body, and whether it asks the user something.
    Notice(Option<&'static str>, &'static str, bool),
    Cwd(&'static str),
}

fn kind(asks: bool) -> NoticeKind {
    if asks {
        NoticeKind::NeedsInput
    } else {
        NoticeKind::Finished
    }
}

/// All batches of up to three reports, from four starting states: the pane ends as the reports
/// say, and the answer is "changed" exactly when title, agent or notice differ from before.
#[test]
fn keeps_every_visible_report_and_only_those_a_redraw() {
    let reports = [
        Report::Title("build", None),
        Report::Title("claude", Some(AgentKind::Claude)),
        Report::Title("\u{280b} codex: tests", Some(AgentKind::Codex)),
        Report::Notice(None, "done", false),
        Report::Notice(Some("CI"), "done", false),
        Report::Notice(None, "needs your permission", true),
        Report::Notice(None, "waiting for input", true),
        Report::Cwd("/tmp"),
    ];
    let notice = |title: Option<&str>, body: &str, asks| Notification {
        title: title.map(str::to_string),
        body: body.to_string(),
        kind: kind(asks),
    };
    let starts = [
        ("build", None, None),
        ("claude", Some(AgentKind::Claude), None),
        (
            "build",
            Some(AgentKind::Codex),
            Some(notice(None, "needs your permission", true)),
        ),
        ("vim", None, Some(notice(None, "done", false))),
    ];
    let mut batches: Vec<Vec<Report>> = vec![Vec::new()];
    let mut last = batches.clone();
    for _ in 0..3 {
        last = last
            .iter()
            .flat_map(|b| {
                reports.iter().map(move |r| {
                    let mut longer = b.clone();
                    longer.push(*r);
                    longer
                })
            })
            .collect();
        batches.extend(last.iter().cloned());
    }

    let mut m = WorkspaceManager::new();
    let (ws, pid) = m.create_workspace("w", PathBuf::from("."));
    let fresh = m.workspace(ws).expect("ws").panes[&pid].clone();
    let mut cases = 0;
    let mut redraws = 0;
    for (title, agent, unread) in &starts {
        for batch in &batches {
            let mut pane = fresh.clone();
            pane.title = title.to_string();
            pane.agent = *agent;
            pane.notification = unread.clone();
            let before = pane.clone();

            let mut want = before.clone();
            let mut folders = vec![(77, 78, "queued before".to_string())];
            let mut want_folders = folders.clone();
            let mut events = Vec::new();
            for report in batch {
                match *report {
                    Report::Title(text, names) => {
                        want.title = text.to_string();
                        want.agent = names.or(want.agent);
                        events.push(OscEvent::Title(text.to_string()));
                    }
                    Report::Notice(head, body, asks) => {
                        let waiting = want
                            .notification
                            .as_ref()
                            .is_some_and(|n| n.kind == NoticeKind::NeedsInput);
                        if asks || !waiting {
                            want.notification = Some(notice(head, body, asks));
                        }
                        events.push(OscEvent::Notification {
                            title: head.map(str::to_string),
                            body: body.to_string(),
                        });
                    }
                    Report::Cwd(path) => {
                        want_folders.push((ws, pid, path.to_string()));
                        events.push(OscEvent::Cwd(path.to_string()));
                    }
                }
            }

            let changed = apply_events(ws, &mut pane, events, &mut folders);
            assert_eq!(pane, want, "pane after {batch:?} on {before:?}");
            assert_eq!(folders, want_folders, "folders after {batch:?}");
            assert_eq!(changed, want != before, "{batch:?} on {before:?}");
            cases += 1;
            redraws += usize::from(changed);
        }
    }
    assert_eq!(cases, 4 * (1 + 8 + 64 + 512));
    assert!(redraws > 0 && redraws < cases, "{redraws} of {cases}");
}

/// A folder report asks for no redraw itself, so the manager's revision has to: once per real
/// change, and never for a repeated or a missing folder. Bytes come as a program prints them,
/// cut at every place.
#[test]
fn keeps_a_new_folder_of_a_hidden_pane_visible() {
    let bytes = b"text\x1b]0;claude\x07more\x1b]9;done\x1b\\end";
    let dir = tempfile::tempdir().expect("dir");
    let mut cuts = 0;
    for cut in 0..=bytes.len() {
        let mut m = WorkspaceManager::new();
        let (hidden, pid) = m.create_workspace("hidden", PathBuf::from("."));
        m.create_workspace("shown", PathBuf::from("."));
        assert!(!drawn_panes(&m, None, false).contains(&pid), "hidden");
        let mut parser = OscParser::new();
        let mut folders = Vec::new();
        let mut changed = false;
        for part in [&bytes[..cut], &bytes[cut..]] {
            let events = parser.feed(part);
            let ws = m.workspace_mut(hidden).expect("ws");
            let pane = ws.panes.get_mut(&pid).expect("pane");
            changed |= apply_events(hidden, pane, events, &mut folders);
        }
        assert!(changed, "cut at {cut}");
        let pane = &m.workspace(hidden).expect("ws").panes[&pid];
        assert_eq!(pane.title, "claude", "cut at {cut}");
        assert_eq!(pane.agent, Some(AgentKind::Claude), "cut at {cut}");
        let body = pane.notification.as_ref().map(|n| n.body.as_str());
        assert_eq!(body, Some("done"), "cut at {cut}");
        cuts += 1;
    }
    assert_eq!(cuts, bytes.len() + 1);

    let mut m = WorkspaceManager::new();
    let (hidden, pid) = m.create_workspace("hidden", PathBuf::from("."));
    m.create_workspace("shown", PathBuf::from("."));
    let there = dir.path().to_path_buf();
    let missing = there.join("missing");
    for (path, bumps) in [(&there, true), (&there, false), (&missing, false)] {
        let before = m.revision();
        let mut folders = Vec::new();
        let ws = m.workspace_mut(hidden).expect("ws");
        let pane = ws.panes.get_mut(&pid).expect("pane");
        let report = OscEvent::Cwd(path.to_string_lossy().into_owned());
        apply_events(hidden, pane, vec![report], &mut folders);
        assert_eq!(folders.len(), 1, "{path:?}");
        apply_reports(&mut m, folders);
        assert_eq!(m.revision() != before, bumps, "{path:?}");
        assert_eq!(m.workspace(hidden).expect("ws").panes[&pid].cwd, there);
    }
}
