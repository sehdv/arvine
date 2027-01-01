//! The list of panes that wait on the user, and the jump that walks it.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use arvine_mux::waiting::Waiting;
use arvine_mux::workspace::{
    MoveTarget, NoticeKind, PaneId, SplitAxis, WorkspaceId, WorkspaceManager,
};
use NoticeKind::{Finished, NeedsInput};

type At = (WorkspaceId, PaneId);

/// Three tabs of two panes each, in tab order.
fn six() -> (WorkspaceManager, [At; 6]) {
    let mut m = WorkspaceManager::new();
    let mut all = Vec::new();
    for name in ["a", "b", "c"] {
        let folder = std::env::current_dir().expect("folder");
        let (ws, first) = m.create_workspace(name, folder);
        let second = m
            .split_pane(ws, first, SplitAxis::Horizontal)
            .expect("split");
        all.extend([(ws, first), (ws, second)]);
    }
    (m, all.try_into().expect("six panes"))
}

/// Returns once the monotonic clock has moved on, so two notices never share a time.
fn tick() {
    let start = Instant::now();
    while Instant::now() == start {}
}

fn send(m: &mut WorkspaceManager, at: At, kind: NoticeKind, text: &str) {
    tick();
    m.notify_pane_as(
        at.0,
        at.1,
        Some(format!("t-{text}")),
        text.into(),
        Some(kind),
    )
    .expect("notify");
}

fn listed(m: &WorkspaceManager) -> Vec<At> {
    m.waiting().iter().map(|w| (w.tab, w.pane)).collect()
}

fn entry(m: &WorkspaceManager, at: At) -> Waiting {
    let found = m.waiting().into_iter().find(|w| (w.tab, w.pane) == at);
    found.expect("listed")
}

#[test]
fn needs_input_first_then_the_others_each_longest_waiting_first() {
    // (panes in the order their notices come, with kinds; wanted order)
    type Case = (&'static [(usize, NoticeKind)], &'static [usize]);
    let cases: [Case; 6] = [
        (&[], &[]),
        (&[(5, Finished)], &[5]),
        (&[(4, Finished), (0, Finished), (2, Finished)], &[4, 0, 2]),
        (
            &[(5, NeedsInput), (1, NeedsInput), (3, NeedsInput)],
            &[5, 1, 3],
        ),
        (&[(0, Finished), (5, NeedsInput)], &[5, 0]),
        (
            &[
                (3, Finished),
                (4, NeedsInput),
                (0, Finished),
                (1, NeedsInput),
                (2, Finished),
                (5, NeedsInput),
            ],
            &[4, 1, 5, 3, 0, 2],
        ),
    ];
    for (sent, want) in cases {
        let (mut m, p) = six();
        for &(i, kind) in sent {
            send(&mut m, p[i], kind, &i.to_string());
        }
        let want: Vec<At> = want.iter().map(|&i| p[i]).collect();
        assert_eq!(listed(&m), want, "{sent:?}");
        assert_eq!(m.waiting().len(), sent.len(), "{sent:?}");
        for &(i, kind) in sent {
            let w = entry(&m, p[i]);
            assert_eq!((w.kind, w.text), (kind, i.to_string()));
            assert_eq!(w.title, Some(format!("t-{i}")));
            assert!(w.since.is_some());
        }
    }
}

#[test]
fn a_second_notice_keeps_the_first_time_unless_it_starts_to_need_input() {
    // (first, second, time kept, kind and text afterwards)
    let cases = [
        (Finished, Finished, true, Finished, "two"),
        (NeedsInput, NeedsInput, true, NeedsInput, "two"),
        (NeedsInput, Finished, true, NeedsInput, "one"),
        (Finished, NeedsInput, false, NeedsInput, "two"),
    ];
    for (first, second, kept, kind, text) in cases {
        let (mut m, p) = six();
        send(&mut m, p[1], first, "one");
        let before = entry(&m, p[1]).since;
        send(&mut m, p[1], second, "two");
        let after = entry(&m, p[1]);
        let case = format!("{first:?} then {second:?}");
        assert_eq!(after.since == before, kept, "{case}");
        assert!(after.since >= before, "{case}");
        assert_eq!((after.kind, after.text.as_str()), (kind, text), "{case}");
    }
}

#[test]
fn a_kept_time_keeps_the_place_in_the_list() {
    let (mut m, p) = six();
    send(&mut m, p[0], NeedsInput, "a");
    send(&mut m, p[1], NeedsInput, "b");
    send(&mut m, p[0], NeedsInput, "again");
    assert_eq!(listed(&m), [p[0], p[1]]);
}

#[test]
fn reading_ends_the_wait_and_the_next_notice_starts_anew() {
    type Read = fn(&mut WorkspaceManager, At);
    let reads: [(&str, Read); 3] = [
        ("focus", |m, at| m.focus_pane(at.0, at.1).expect("focus")),
        ("typed", |m, at| m.clear_notice(at.0, at.1)),
        ("tab shown", |m, at| {
            m.select_workspace(at.0).expect("select")
        }),
    ];
    for (name, read) in reads {
        for kind in [NeedsInput, Finished] {
            let (mut m, p) = six();
            send(&mut m, p[0], kind, "old");
            let old = entry(&m, p[0]).since;
            send(&mut m, p[2], kind, "other tab");
            read(&mut m, p[0]);
            assert_eq!(listed(&m), [p[2]], "{name} {kind:?}");
            send(&mut m, p[0], kind, "new");
            assert_eq!(listed(&m), [p[2], p[0]], "{name} {kind:?}");
            assert!(entry(&m, p[0]).since > old, "{name} {kind:?}");
        }
    }
}

#[test]
fn the_jump_gives_the_entry_after_the_active_pane_or_else_the_first() {
    // (waiting panes, longest first; active pane; wanted)
    let cases: [(&[usize], usize, Option<usize>); 8] = [
        (&[], 0, None),
        (&[3], 0, Some(3)),
        (&[3], 3, Some(3)),
        (&[4, 1, 3], 0, Some(4)),
        (&[4, 1, 3], 4, Some(1)),
        (&[4, 1, 3], 1, Some(3)),
        (&[4, 1, 3], 3, Some(4)),
        // The active pane of a tab that is not shown does not count.
        (&[1, 3], 5, Some(1)),
    ];
    for (waiting, active, want) in cases {
        let (mut m, p) = six();
        // Pane 1 stays the active pane of the first tab, which is shown only when asked for.
        m.focus_pane(p[1].0, p[1].1).expect("focus");
        m.focus_pane(p[active].0, p[active].1).expect("focus");
        for &i in waiting {
            send(&mut m, p[i], NeedsInput, "q");
        }
        let got = m.next_unread_pane();
        assert_eq!(got, want.map(|i| p[i]), "{waiting:?} active {active}");
    }
}

#[test]
fn closing_drops_only_what_was_closed() {
    let (mut m, p) = six();
    for i in [2, 0, 5, 3] {
        send(&mut m, p[i], NeedsInput, "q");
    }
    let since = entry(&m, p[5]).since;
    m.close_pane(p[0].0, p[0].1).expect("close pane");
    assert_eq!(listed(&m), [p[2], p[5], p[3]]);
    m.close_workspace(p[2].0).expect("close tab");
    assert_eq!(listed(&m), [p[5]]);
    assert_eq!(entry(&m, p[5]).since, since);
    assert_eq!(m.next_unread_pane(), Some(p[5]));
}

#[test]
fn a_moved_pane_keeps_its_time_and_place() {
    for new_tab in [false, true] {
        let (mut m, p) = six();
        send(&mut m, p[0], NeedsInput, "moved");
        send(&mut m, p[4], NeedsInput, "later");
        let since = entry(&m, p[0]).since;
        let target = if new_tab {
            MoveTarget::New { name: None }
        } else {
            MoveTarget::Workspace(p[2].0)
        };
        let dest = m.move_pane(p[0].0, p[0].1, target).expect("move");
        assert_eq!(listed(&m), [(dest, p[0].1), p[4]], "new tab {new_tab}");
        assert_eq!(entry(&m, (dest, p[0].1)).since, since, "new tab {new_tab}");
    }
}

#[test]
fn a_split_copies_no_notice() {
    let (mut m, p) = six();
    send(&mut m, p[0], NeedsInput, "q");
    m.split_pane(p[0].0, p[0].1, SplitAxis::Vertical)
        .expect("split");
    assert_eq!(listed(&m), [p[0]]);
}

#[test]
fn the_time_is_not_in_the_serialized_pane() {
    let (mut m, p) = six();
    let json = |m: &WorkspaceManager| {
        let pane = &m.workspace(p[0].0).expect("tab").panes[&p[0].1];
        serde_json::to_value(pane).expect("json")
    };
    let mut bare = json(&m);
    send(&mut m, p[0], NeedsInput, "q");
    bare["notification"] = serde_json::json!({"title": "t-q", "body": "q", "kind": "needs-input"});
    assert_eq!(json(&m), bare);
}

#[test]
fn the_saved_layout_holds_nothing_of_a_notice() {
    let (mut m, p) = six();
    let before = m.saved_layout();
    for at in p {
        send(&mut m, at, NeedsInput, "q");
    }
    assert_eq!(m.saved_layout(), before);
    let mut fresh = WorkspaceManager::new();
    assert!(fresh.restore_layout(&before) > 0);
    assert_eq!(fresh.waiting(), []);
    assert_eq!(fresh.next_unread_pane(), None);
}

#[test]
fn unlabelled_and_odd_text_is_carried_and_timed_like_any_other() {
    let long = "x".repeat(100_000);
    let cases: [(Option<&str>, &str, NoticeKind); 6] = [
        (None, "", Finished),
        (Some(""), "needs your permission", NeedsInput),
        (Some("Ünïcødé 🔔"), "línea\r\nтекст\n", Finished),
        (Some("could not start"), "no program", NeedsInput),
        (None, long.as_str(), Finished),
        (Some(long.as_str()), "waiting for input", NeedsInput),
    ];
    let mut ran = 0;
    for (title, body, kind) in cases {
        let (mut m, p) = six();
        tick();
        m.notify_pane(p[2].0, p[2].1, title.map(String::from), body.into())
            .expect("notify");
        let first = entry(&m, p[2]);
        assert_eq!((first.kind, first.text.as_str()), (kind, body));
        assert_eq!(first.title.as_deref(), title);
        tick();
        m.notify_pane(p[2].0, p[2].1, title.map(String::from), body.into())
            .expect("notify");
        assert_eq!(entry(&m, p[2]), first, "{title:?}");
        ran += 1;
    }
    assert_eq!(ran, 6);
}

#[test]
fn a_refused_call_changes_nothing() {
    let (mut m, p) = six();
    send(&mut m, p[3], NeedsInput, "q");
    let before = m.waiting();
    let (here, gone) = (p[0].0, 999);
    for (ws, pane) in [(gone, p[3].1), (here, p[3].1), (p[3].0, gone)] {
        tick();
        assert!(m
            .notify_pane_as(ws, pane, None, "x".into(), Some(Finished))
            .is_err());
        assert!(m.focus_pane(ws, pane).is_err());
        m.clear_notice(ws, pane);
        assert_eq!(m.waiting(), before, "{ws} {pane}");
    }
}

/// What the list should hold for one pane, kept by the rules and not read from the code.
#[derive(Clone)]
struct Held {
    kind: NoticeKind,
    /// Count of the notice that started this wait.
    started: usize,
    text: String,
    since: Option<Instant>,
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % n
    }
}

fn panes(m: &WorkspaceManager) -> Vec<At> {
    let tabs = m.workspaces().into_iter();
    tabs.flat_map(|w| w.panes.keys().map(|&p| (w.id, p)))
        .collect()
}

fn check(m: &WorkspaceManager, held: &mut BTreeMap<PaneId, Held>, case: &str) {
    let mut want: Vec<(&PaneId, &Held)> = held.iter().collect();
    want.sort_by_key(|(_, h)| (h.kind != NeedsInput, h.started));
    let want: Vec<At> = want
        .iter()
        .map(|(&p, _)| (m.locate_pane(p).expect("pane"), p))
        .collect();
    assert_eq!(listed(m), want, "{case}");
    for w in m.waiting() {
        let h = held.get_mut(&w.pane).expect("held");
        assert_eq!((w.kind, &w.text), (h.kind, &h.text), "{case}");
        assert!(w.since.is_some(), "{case}");
        assert_eq!(
            *h.since.get_or_insert(w.since.expect("since")),
            w.since.expect("since"),
            "{case}"
        );
    }
    let shown = m.active_workspace_id().expect("a tab is shown");
    let active = (shown, m.workspace(shown).expect("tab").active_pane);
    let next = match want.iter().position(|&at| at == active) {
        Some(i) => want.get(i + 1).or(want.first()),
        None => want.first(),
    };
    assert_eq!(m.next_unread_pane(), next.copied(), "{case}");
}

#[test]
fn any_run_of_notices_reads_moves_and_closes_keeps_the_list_right() {
    let mut steps = 0;
    let mut done = BTreeSet::new();
    let mut longest = 0;
    for seed in 0..300 {
        let mut rng = Rng(seed);
        let (mut m, _) = six();
        let mut held: BTreeMap<PaneId, Held> = BTreeMap::new();
        let mut last = None;
        for step in 0..60 {
            let all = panes(&m);
            let (tab, pane) = all[rng.below(all.len())];
            let other = all[rng.below(all.len())].0;
            let op = rng.below(12);
            let case = format!("seed {seed} step {step} op {op} pane {tab}/{pane}");
            let ok = match op {
                0..=4 => {
                    let kind = if rng.below(2) == 0 {
                        NeedsInput
                    } else {
                        Finished
                    };
                    let text = format!("{step}");
                    send(&mut m, (tab, pane), kind, &text);
                    match held.get_mut(&pane) {
                        Some(h) if h.kind == NeedsInput && kind == Finished => {}
                        Some(h) if h.kind == kind => h.text = text,
                        _ => {
                            let new = Held {
                                kind,
                                started: step,
                                text,
                                since: None,
                            };
                            held.insert(pane, new);
                        }
                    }
                    true
                }
                5 => {
                    m.clear_notice(tab, pane);
                    held.remove(&pane);
                    true
                }
                6 | 7 => {
                    // What else in the tab counts as read is not this test's concern.
                    if op == 6 {
                        m.focus_pane(tab, pane).expect("focus");
                        held.remove(&pane);
                    } else {
                        m.select_workspace(tab).expect("select");
                    }
                    let left: BTreeSet<PaneId> = m.waiting().iter().map(|w| w.pane).collect();
                    held.retain(|&p, _| m.locate_pane(p) != Some(tab) || left.contains(&p));
                    true
                }
                8 => m.move_pane(tab, pane, MoveTarget::Workspace(other)).is_ok(),
                9 => m
                    .move_pane(tab, pane, MoveTarget::New { name: None })
                    .is_ok(),
                10 => m.split_pane(tab, pane, SplitAxis::Horizontal).is_ok(),
                _ => {
                    let closed = if rng.below(4) == 0 && m.workspaces().len() > 1 {
                        m.close_workspace(tab).is_ok()
                    } else {
                        all.len() > 1 && m.close_pane(tab, pane).is_ok()
                    };
                    held.retain(|&p, _| m.locate_pane(p).is_some());
                    closed
                }
            };
            if panes(&m).is_empty() || m.active_workspace_id().is_none() {
                break;
            }
            // A wait that starts later never has an earlier time.
            check(&m, &mut held, &case);
            for w in m.waiting() {
                if held[&w.pane].started == step {
                    assert!(w.since > last, "{case}");
                    last = w.since;
                }
            }
            longest = longest.max(held.len());
            steps += 1;
            if ok {
                done.insert(op);
            }
        }
        // Jumping and reading, again and again, ends with an empty list.
        let mut jumps = m.waiting().len();
        while let Some((tab, pane)) = m.next_unread_pane() {
            assert!(jumps > 0, "seed {seed}: the jumps do not end");
            jumps -= 1;
            m.focus_pane(tab, pane).expect("focus");
        }
        assert_eq!(m.waiting(), [], "seed {seed}");
    }
    assert!(steps > 15_000, "{steps} steps");
    assert_eq!(done.len(), 12, "{done:?}");
    assert!(longest >= 6, "{longest} waiting at once");
}
