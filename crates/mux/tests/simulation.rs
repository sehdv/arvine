use std::collections::BTreeSet;
use std::path::PathBuf;

use arvine_mux::mailbox::{MailRecipient, MAX_BODY_BYTES, MAX_MESSAGES_PER_WORKSPACE};
use arvine_mux::osc::{OscEvent, OscParser};
use arvine_mux::workspace::{PaneId, SplitAxis, SplitNode, WorkspaceId, WorkspaceManager};

/// Deterministic SplitMix64 PRNG for reproducible tear-style simulations.
#[derive(Debug, Clone)]
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9e37_79b9_7f4a_7c15),
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }

    fn gen_bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            Some(&items[self.gen_range(items.len())])
        }
    }
}

fn seeds_for(default_runs: u64, base_seed: u64) -> Vec<u64> {
    if let Ok(raw) = std::env::var("TEAR_SEED") {
        if let Ok(seed) = raw.trim().parse::<u64>() {
            return vec![seed];
        }
    }
    (0..default_runs)
        .map(|i| base_seed.wrapping_add(i))
        .collect()
}

macro_rules! assert_named {
    ($cond:expr, $name:literal, $seed:expr, $step:expr, $trace:expr, $($arg:tt)+) => {
        if !$cond {
            panic!(
                "FAIL assert:{} at seed={} step={}\n  detail: {}\n  trace: {:?}\n  replay: TEAR_SEED={} cargo test -p arvine-mux --test simulation -- --nocapture",
                $name,
                $seed,
                $step,
                format_args!($($arg)+),
                $trace,
                $seed,
            );
        }
    };
}

fn collect_layout_leaves(node: &SplitNode, out: &mut Vec<PaneId>) {
    match node {
        SplitNode::Leaf(id) => out.push(*id),
        SplitNode::Split { first, second, .. } => {
            collect_layout_leaves(first, out);
            collect_layout_leaves(second, out);
        }
    }
}

fn collect_split_ratios(node: &SplitNode, out: &mut Vec<f32>) {
    if let SplitNode::Split {
        ratio,
        first,
        second,
        ..
    } = node
    {
        out.push(*ratio);
        collect_split_ratios(first, out);
        collect_split_ratios(second, out);
    }
}

fn check_workspace_invariants(
    mgr: &WorkspaceManager,
    closed_workspaces: &BTreeSet<WorkspaceId>,
    seed: u64,
    step: usize,
    trace: &[String],
) {
    let all_ws = mgr.workspaces();
    let mut seen_ws = BTreeSet::new();
    for ws in &all_ws {
        assert_named!(
            seen_ws.insert(ws.id),
            "workspace-order-unique",
            seed,
            step,
            trace,
            "duplicate workspace id {} in order",
            ws.id
        );
        assert_named!(
            mgr.workspace(ws.id).is_some(),
            "workspace-order-bijection",
            seed,
            step,
            trace,
            "workspace {} in order missing from map",
            ws.id
        );
        assert_named!(
            !closed_workspaces.contains(&ws.id),
            "closed-workspace-not-resurrected",
            seed,
            step,
            trace,
            "closed workspace {} reappeared",
            ws.id
        );
    }

    match mgr.active_workspace_id() {
        None => assert_named!(
            all_ws.is_empty(),
            "active-workspace-none-iff-empty",
            seed,
            step,
            trace,
            "active_workspace is None while {} workspaces exist",
            all_ws.len()
        ),
        Some(active) => assert_named!(
            seen_ws.contains(&active),
            "active-workspace-exists",
            seed,
            step,
            trace,
            "active_workspace {} not in live workspaces {:?}",
            active,
            seen_ws
        ),
    }

    for &closed_ws in closed_workspaces {
        assert_named!(
            mgr.workspace(closed_ws).is_none(),
            "closed-workspace-reclaimed",
            seed,
            step,
            trace,
            "closed workspace {} still retrievable",
            closed_ws
        );
        assert_named!(
            mgr.unread_mail_count(closed_ws, 1) == 0,
            "closed-workspace-unread-zero",
            seed,
            step,
            trace,
            "closed workspace {} reported nonzero unread mail",
            closed_ws
        );
        assert_named!(
            mgr.inbox(closed_ws, 1, false).is_err(),
            "closed-workspace-inbox-err",
            seed,
            step,
            trace,
            "closed workspace {} inbox unexpectedly succeeded",
            closed_ws
        );
    }

    let mut any_notification = false;
    for ws in &all_ws {
        assert_named!(
            !ws.panes.is_empty(),
            "workspace-nonempty-panes",
            seed,
            step,
            trace,
            "workspace {} has zero panes",
            ws.id
        );
        assert_named!(
            ws.panes.contains_key(&ws.active_pane),
            "active-pane-exists",
            seed,
            step,
            trace,
            "workspace {} active_pane {} not in panes",
            ws.id,
            ws.active_pane
        );

        let mut leaves = Vec::new();
        collect_layout_leaves(&ws.layout, &mut leaves);
        let leaf_set: BTreeSet<PaneId> = leaves.iter().copied().collect();
        let pane_set: BTreeSet<PaneId> = ws.panes.keys().copied().collect();
        assert_named!(
            leaves.len() == leaf_set.len(),
            "layout-leaves-unique",
            seed,
            step,
            trace,
            "workspace {} has duplicate leaves in layout: {:?}",
            ws.id,
            leaves
        );
        assert_named!(
            leaf_set == pane_set,
            "layout-pane-bijection",
            seed,
            step,
            trace,
            "workspace {} layout leaves {:?} != panes {:?}",
            ws.id,
            leaf_set,
            pane_set
        );

        let mut ratios = Vec::new();
        collect_split_ratios(&ws.layout, &mut ratios);
        for ratio in ratios {
            assert_named!(
                ratio.is_finite() && (0.1..=0.9).contains(&ratio),
                "split-ratio-bounds",
                seed,
                step,
                trace,
                "workspace {} has invalid split ratio {}",
                ws.id,
                ratio
            );
        }

        assert_named!(
            ws.mailbox.len() <= MAX_MESSAGES_PER_WORKSPACE,
            "mailbox-ring-buffer-cap",
            seed,
            step,
            trace,
            "workspace {} mailbox len {} exceeds cap {}",
            ws.id,
            ws.mailbox.len(),
            MAX_MESSAGES_PER_WORKSPACE
        );

        let mut prev_msg_id = 0;
        for msg in &ws.mailbox {
            assert_named!(
                msg.workspace_id == ws.id,
                "mailbox-workspace-isolation",
                seed,
                step,
                trace,
                "message {} has workspace_id {} inside workspace {}",
                msg.id,
                msg.workspace_id,
                ws.id
            );
            assert_named!(
                msg.id > prev_msg_id,
                "mailbox-monotonic-ids",
                seed,
                step,
                trace,
                "message ids not strictly increasing: {} after {}",
                msg.id,
                prev_msg_id
            );
            prev_msg_id = msg.id;
            assert_named!(
                msg.body.len() <= MAX_BODY_BYTES,
                "mailbox-body-byte-cap",
                seed,
                step,
                trace,
                "message {} body len {} exceeds {}",
                msg.id,
                msg.body.len(),
                MAX_BODY_BYTES
            );
            if let Some(subj) = &msg.subject {
                assert_named!(
                    subj.len() <= 256,
                    "mailbox-subject-byte-cap",
                    seed,
                    step,
                    trace,
                    "message {} subject len {} exceeds 256",
                    msg.id,
                    subj.len()
                );
            }
            if let MailRecipient::Pane(target) = msg.to {
                assert_named!(
                    ws.panes.contains_key(&target),
                    "closed-pane-direct-mail-reclaimed",
                    seed,
                    step,
                    trace,
                    "direct mail {} remains for closed pane {} in workspace {}",
                    msg.id,
                    target,
                    ws.id
                );
            }
            for &reader in &msg.read_by {
                assert_named!(
                    ws.panes.contains_key(&reader),
                    "closed-pane-read-receipts-reclaimed",
                    seed,
                    step,
                    trace,
                    "read receipt for closed pane {} remains on message {}",
                    reader,
                    msg.id
                );
            }
        }

        for (&pane_id, pane) in &ws.panes {
            if pane.notification.is_some() {
                any_notification = true;
            }
            let unread = mgr
                .inbox(ws.id, pane_id, true)
                .expect("live pane inbox(unread_only=true) must succeed");
            let all_mail = mgr
                .inbox(ws.id, pane_id, false)
                .expect("live pane inbox(unread_only=false) must succeed");
            let count = mgr.unread_mail_count(ws.id, pane_id);
            assert_named!(
                count == unread.len(),
                "unread-count-matches-inbox",
                seed,
                step,
                trace,
                "ws {} pane {} unread_mail_count={} != inbox.len={}",
                ws.id,
                pane_id,
                count,
                unread.len()
            );
            assert_named!(
                unread.len() <= all_mail.len(),
                "unread-subset-of-all-inbox",
                seed,
                step,
                trace,
                "ws {} pane {} unread {} > all {}",
                ws.id,
                pane_id,
                unread.len(),
                all_mail.len()
            );
            for msg in &all_mail {
                assert_named!(
                    msg.workspace_id == ws.id,
                    "inbox-workspace-isolation",
                    seed,
                    step,
                    trace,
                    "inbox for ws {} pane {} leaked message from ws {}",
                    ws.id,
                    pane_id,
                    msg.workspace_id
                );
                if msg.to == MailRecipient::All {
                    assert_named!(
                        msg.from_pane != pane_id,
                        "broadcast-excludes-sender",
                        seed,
                        step,
                        trace,
                        "broadcast message {} addressed back to sender pane {}",
                        msg.id,
                        pane_id
                    );
                }
            }
        }
    }

    match mgr.next_unread_pane() {
        Some((ws_id, pane_id)) => {
            let has_notif = mgr
                .workspace(ws_id)
                .and_then(|w| w.panes.get(&pane_id))
                .is_some_and(|p| p.notification.is_some());
            assert_named!(
                has_notif,
                "next-unread-pane-has-notification",
                seed,
                step,
                trace,
                "next_unread_pane returned ({}, {}) without notification",
                ws_id,
                pane_id
            );
        }
        None => assert_named!(
            !any_notification,
            "next-unread-pane-none-iff-no-notifications",
            seed,
            step,
            trace,
            "next_unread_pane returned None while a pane has a notification"
        ),
    }
}

fn gen_mail_body(rng: &mut Rng) -> String {
    match rng.gen_range(6) {
        0 => String::new(),
        1 => "   \t\n ".to_string(),
        2 => format!("ping-{}", rng.next_u64() % 1000),
        3 => "日本語テスト🚀🎉".repeat(1 + rng.gen_range(4)),
        4 => "é".repeat(MAX_BODY_BYTES / 2 + 17), // > MAX_BODY_BYTES multi-byte UTF-8
        _ => format!("payload-{}", rng.next_u64() % 50),
    }
}

fn gen_ratio(rng: &mut Rng) -> f32 {
    match rng.gen_range(10) {
        0 => f32::NAN,
        1 => f32::INFINITY,
        2 => f32::NEG_INFINITY,
        3 => -10.0,
        4 => 0.0,
        5 => 0.05,
        6 => 0.5,
        7 => 0.95,
        8 => 10.0,
        _ => (rng.gen_range(120) as f32 - 10.0) / 100.0,
    }
}

#[test]
fn workspace_manager_model_simulation() {
    for seed in seeds_for(200, 0xA100_0001) {
        let mut rng = Rng::new(seed);
        let mut mgr = WorkspaceManager::new();
        let mut closed_workspaces = BTreeSet::new();
        let mut known_panes: Vec<PaneId> = Vec::new();
        let mut known_messages: Vec<u64> = Vec::new();
        let mut trace: Vec<String> = Vec::new();

        for step in 0..120 {
            let live_ws: Vec<WorkspaceId> = mgr.workspaces().iter().map(|w| w.id).collect();
            let op = if live_ws.is_empty() {
                0
            } else {
                rng.gen_range(12)
            };

            match op {
                // CreateWorkspace (keep workspace count modest so splits/mail/closures collide)
                0 if live_ws.len() < 5 => {
                    let (ws_id, pane_id) = mgr.create_workspace(
                        format!("ws-{step}"),
                        PathBuf::from(format!("/repo/{step}")),
                    );
                    known_panes.push(pane_id);
                    trace.push(format!("create_workspace -> ({ws_id}, {pane_id})"));
                }
                // SplitPane
                0..=2 => {
                    let ws_id = *rng.choose(&live_ws).expect("nonempty live_ws");
                    let panes: Vec<PaneId> = mgr
                        .workspace(ws_id)
                        .expect("live ws")
                        .panes
                        .keys()
                        .copied()
                        .collect();
                    let target = if rng.gen_range(5) == 0 && !known_panes.is_empty() {
                        *rng.choose(&known_panes).expect("known_panes")
                    } else {
                        *rng.choose(&panes).expect("nonempty panes")
                    };
                    let axis = if rng.gen_bool() {
                        SplitAxis::Horizontal
                    } else {
                        SplitAxis::Vertical
                    };
                    let res = mgr.split_pane(ws_id, target, axis);
                    if let Ok(new_pane) = res {
                        known_panes.push(new_pane);
                    }
                    trace.push(format!(
                        "split_pane({ws_id}, {target}, {axis:?}) -> {res:?}"
                    ));
                }
                // FocusPane
                3 => {
                    let ws_id = *rng.choose(&live_ws).expect("nonempty live_ws");
                    let panes: Vec<PaneId> = mgr
                        .workspace(ws_id)
                        .expect("live ws")
                        .panes
                        .keys()
                        .copied()
                        .collect();
                    let target = if rng.gen_range(5) == 0 && !known_panes.is_empty() {
                        *rng.choose(&known_panes).expect("known_panes")
                    } else {
                        *rng.choose(&panes).expect("nonempty panes")
                    };
                    let res = mgr.focus_pane(ws_id, target);
                    if res.is_ok() {
                        assert_named!(
                            mgr.active_workspace_id() == Some(ws_id)
                                && mgr.workspace(ws_id).expect("ws").active_pane == target
                                && mgr
                                    .workspace(ws_id)
                                    .expect("ws")
                                    .panes
                                    .get(&target)
                                    .expect("pane")
                                    .notification
                                    .is_none(),
                            "focus-pane-clears-notification-and-activates",
                            seed,
                            step,
                            trace,
                            "focus_pane({}, {}) did not activate/clear notification",
                            ws_id,
                            target
                        );
                    }
                    trace.push(format!("focus_pane({ws_id}, {target}) -> {res:?}"));
                }
                // ClosePane
                4 => {
                    let ws_id = *rng.choose(&live_ws).expect("nonempty live_ws");
                    let panes: Vec<PaneId> = mgr
                        .workspace(ws_id)
                        .expect("live ws")
                        .panes
                        .keys()
                        .copied()
                        .collect();
                    let was_last = panes.len() <= 1;
                    let target = *rng.choose(&panes).expect("nonempty panes");
                    let res = mgr.close_pane(ws_id, target);
                    if was_last {
                        assert_named!(
                            res.is_err(),
                            "cannot-close-last-pane",
                            seed,
                            step,
                            trace,
                            "close_pane unexpectedly closed last pane {} in ws {}",
                            target,
                            ws_id
                        );
                    } else {
                        assert_named!(
                            res.is_ok(),
                            "close-non-last-pane-succeeds",
                            seed,
                            step,
                            trace,
                            "close_pane({}, {}) failed: {:?}",
                            ws_id,
                            target,
                            res
                        );
                    }
                    trace.push(format!("close_pane({ws_id}, {target}) -> {res:?}"));
                }
                // CloseWorkspace
                5 => {
                    let ws_id = if rng.gen_range(4) == 0 {
                        999_999
                    } else {
                        *rng.choose(&live_ws).expect("nonempty live_ws")
                    };
                    let res = mgr.close_workspace(ws_id);
                    if res.is_ok() {
                        closed_workspaces.insert(ws_id);
                    }
                    trace.push(format!("close_workspace({ws_id}) -> {res:?}"));
                }
                // ResizeRoot (including NaN / Inf / extreme ratios)
                6 => {
                    let ws_id = *rng.choose(&live_ws).expect("nonempty live_ws");
                    let ratio = gen_ratio(&mut rng);
                    let res = mgr.resize_root(ws_id, ratio);
                    if ratio.is_nan() {
                        assert_named!(
                            res.is_err(),
                            "resize-root-rejects-nan",
                            seed,
                            step,
                            trace,
                            "resize_root accepted NaN for ws {}",
                            ws_id
                        );
                    }
                    trace.push(format!("resize_root({ws_id}, {ratio}) -> {res:?}"));
                }
                // SendMail
                7 | 8 => {
                    let ws_id = *rng.choose(&live_ws).expect("nonempty live_ws");
                    let panes: Vec<PaneId> = mgr
                        .workspace(ws_id)
                        .expect("live ws")
                        .panes
                        .keys()
                        .copied()
                        .collect();
                    let from_pane = if rng.gen_range(6) == 0 && !known_panes.is_empty() {
                        *rng.choose(&known_panes).expect("known_panes")
                    } else {
                        *rng.choose(&panes).expect("nonempty panes")
                    };
                    let to = match rng.gen_range(3) {
                        0 => MailRecipient::All,
                        1 => MailRecipient::Pane(*rng.choose(&panes).expect("nonempty panes")),
                        _ => {
                            let candidate = rng
                                .choose(&known_panes)
                                .copied()
                                .unwrap_or(from_pane.wrapping_add(100));
                            MailRecipient::Pane(candidate)
                        }
                    };
                    let subject = match rng.gen_range(3) {
                        0 => None,
                        1 => Some(format!("subj-{step}")),
                        _ => Some("🚀".repeat(80)), // > 256 UTF-8 bytes
                    };
                    let body = gen_mail_body(&mut rng);
                    let body_empty = body.trim().is_empty();
                    let res = mgr.send_mail(ws_id, from_pane, to, subject, body);
                    if body_empty {
                        assert_named!(
                            res.is_err(),
                            "send-mail-rejects-empty-body",
                            seed,
                            step,
                            trace,
                            "send_mail accepted empty/whitespace body"
                        );
                    }
                    if let Ok(msg) = &res {
                        known_messages.push(msg.id);
                    }
                    trace.push(format!(
                        "send_mail({ws_id}, {from_pane}, {to:?}) -> {:?}",
                        res.as_ref().map(|m| m.id)
                    ));
                }
                // AckMail
                9 => {
                    let ws_id = *rng.choose(&live_ws).expect("nonempty live_ws");
                    let panes: Vec<PaneId> = mgr
                        .workspace(ws_id)
                        .expect("live ws")
                        .panes
                        .keys()
                        .copied()
                        .collect();
                    let pane_id = *rng.choose(&panes).expect("nonempty panes");
                    let msg_id = if rng.gen_bool() {
                        mgr.inbox(ws_id, pane_id, true)
                            .ok()
                            .and_then(|v| v.first().map(|m| m.id))
                            .or_else(|| rng.choose(&known_messages).copied())
                            .unwrap_or(1)
                    } else {
                        rng.choose(&known_messages).copied().unwrap_or(1)
                    };
                    let before_unread = mgr.unread_mail_count(ws_id, pane_id);
                    let res = mgr.ack_mail(ws_id, pane_id, msg_id);
                    let after_unread = mgr.unread_mail_count(ws_id, pane_id);
                    if res.is_ok() {
                        assert_named!(
                            after_unread <= before_unread,
                            "ack-mail-never-increases-unread",
                            seed,
                            step,
                            trace,
                            "ack_mail({}, {}, {}) increased unread {} -> {}",
                            ws_id,
                            pane_id,
                            msg_id,
                            before_unread,
                            after_unread
                        );
                    }
                    trace.push(format!("ack_mail({ws_id}, {pane_id}, {msg_id}) -> {res:?}"));
                }
                // NotifyPane
                10 => {
                    let ws_id = *rng.choose(&live_ws).expect("nonempty live_ws");
                    let panes: Vec<PaneId> = mgr
                        .workspace(ws_id)
                        .expect("live ws")
                        .panes
                        .keys()
                        .copied()
                        .collect();
                    let pane_id = *rng.choose(&panes).expect("nonempty panes");
                    let title = rng.gen_bool().then(|| format!("Agent-{step}"));
                    let res = mgr.notify_pane(ws_id, pane_id, title, format!("note-{step}"));
                    assert_named!(
                        res.is_ok(),
                        "notify-live-pane-succeeds",
                        seed,
                        step,
                        trace,
                        "notify_pane({}, {}) failed: {:?}",
                        ws_id,
                        pane_id,
                        res
                    );
                    trace.push(format!("notify_pane({ws_id}, {pane_id})"));
                }
                // SelectWorkspace
                _ => {
                    let ws_id = if rng.gen_range(4) == 0 {
                        999_999
                    } else {
                        *rng.choose(&live_ws).expect("nonempty live_ws")
                    };
                    let res = mgr.select_workspace(ws_id);
                    trace.push(format!("select_workspace({ws_id}) -> {res:?}"));
                }
            }

            check_workspace_invariants(&mgr, &closed_workspaces, seed, step, &trace);
        }

        // Verify serde roundtrip preserves manager structure at trial end.
        let json = serde_json::to_string(&mgr).expect("serialize WorkspaceManager");
        let restored: WorkspaceManager =
            serde_json::from_str(&json).expect("deserialize WorkspaceManager");
        assert_named!(
            restored.active_workspace_id() == mgr.active_workspace_id()
                && restored.workspaces().len() == mgr.workspaces().len(),
            "serde-roundtrip-consistency",
            seed,
            120,
            trace,
            "serde roundtrip diverged"
        );
    }
}

#[test]
fn workspace_mailbox_ring_buffer_eviction_and_reclamation_stress() {
    for seed in seeds_for(40, 0xB200_0001) {
        let mut rng = Rng::new(seed);
        let mut mgr = WorkspaceManager::new();
        let (ws1, p1) = mgr.create_workspace("alpha", PathBuf::from("/alpha"));
        let p2 = mgr
            .split_pane(ws1, p1, SplitAxis::Horizontal)
            .expect("split p1");
        let p3 = mgr
            .split_pane(ws1, p2, SplitAxis::Vertical)
            .expect("split p2");
        let (ws2, q1) = mgr.create_workspace("beta", PathBuf::from("/beta"));
        let panes_ws1 = [p1, p2, p3];
        let mut trace = Vec::new();

        // Push > 256 messages into ws1 to guarantee ring-buffer eviction.
        for step in 0..320 {
            let from = panes_ws1[rng.gen_range(panes_ws1.len())];
            let to = match rng.gen_range(3) {
                0 => MailRecipient::All,
                1 => MailRecipient::Pane(panes_ws1[rng.gen_range(panes_ws1.len())]),
                _ => MailRecipient::Pane(p2),
            };
            mgr.send_mail(
                ws1,
                from,
                to,
                Some(format!("m-{step}")),
                format!("body-{step}"),
            )
            .expect("send_mail");

            // Cross-workspace mail must always be rejected.
            let cross = mgr.send_mail(
                ws1,
                p1,
                MailRecipient::Pane(q1),
                None,
                "should-not-cross".into(),
            );
            assert_named!(
                cross.is_err(),
                "cross-workspace-mail-rejected",
                seed,
                step,
                trace,
                "cross-workspace mail to ws2 pane {} unexpectedly succeeded",
                q1
            );

            assert_named!(
                mgr.workspace(ws1).expect("ws1").mailbox.len() <= MAX_MESSAGES_PER_WORKSPACE,
                "mailbox-eviction-cap",
                seed,
                step,
                trace,
                "mailbox exceeded cap"
            );
            assert_named!(
                mgr.workspace(ws2).expect("ws2").mailbox.is_empty(),
                "other-workspace-mailbox-untouched",
                seed,
                step,
                trace,
                "ws2 mailbox was polluted by ws1 traffic"
            );
        }

        trace.push("burst-320-done".to_string());
        // Closing p2 must reclaim every direct message to p2 and all of p2's read receipts.
        mgr.close_pane(ws1, p2).expect("close p2");
        let closed_ws = BTreeSet::new();
        check_workspace_invariants(&mgr, &closed_ws, seed, 321, &trace);

        // Closing ws1 must reclaim ws1 completely without affecting ws2.
        mgr.close_workspace(ws1).expect("close ws1");
        let closed_ws = BTreeSet::from([ws1]);
        check_workspace_invariants(&mgr, &closed_ws, seed, 322, &trace);
    }
}

fn gen_osc_stream(rng: &mut Rng) -> Vec<u8> {
    let mut out = Vec::new();
    let segments = 1 + rng.gen_range(24);
    for _ in 0..segments {
        let term: &[u8] = if rng.gen_bool() { b"\x07" } else { b"\x1b\\" };
        match rng.gen_range(12) {
            // Plain text + UTF-8 noise
            0 => out.extend_from_slice(b"stdout line \xe2\x9c\x93 "),
            // OSC 0 / 2 title
            1 => {
                let code = if rng.gen_bool() { "0" } else { "2" };
                let title = match rng.gen_range(4) {
                    0 => "",
                    1 => "   ",
                    2 => "claude · feat/sim",
                    _ => "日本語タイトル 🚀",
                };
                out.extend_from_slice(format!("\x1b]{code};{title}").as_bytes());
                out.extend_from_slice(term);
            }
            // OSC 9 notification
            2 => {
                let body = match rng.gen_range(3) {
                    0 => "",
                    1 => "Build finished",
                    _ => "Alert: 100% ✅",
                };
                out.extend_from_slice(format!("\x1b]9;{body}").as_bytes());
                out.extend_from_slice(term);
            }
            // OSC 99 kitty notification
            3 => {
                let meta = if rng.gen_bool() { "i=1:d=0" } else { "" };
                let body = if rng.gen_bool() { "Needs input" } else { "   " };
                out.extend_from_slice(format!("\x1b]99;{meta};{body}").as_bytes());
                out.extend_from_slice(term);
            }
            // OSC 777 rxvt notification (valid and malformed)
            4 => {
                let kind = if rng.gen_bool() { "notify" } else { "other" };
                let title = if rng.gen_bool() { "Agy" } else { "" };
                let body = if rng.gen_bool() { "Tests green" } else { "" };
                out.extend_from_slice(format!("\x1b]777;{kind};{title};{body}").as_bytes());
                out.extend_from_slice(term);
            }
            // Unknown OSC code
            5 => {
                out.extend_from_slice(b"\x1b]1337;SetUserVar=foo=bar");
                out.extend_from_slice(term);
            }
            // Malformed: missing semicolon
            6 => {
                out.extend_from_slice(b"\x1b]9no-semicolon");
                out.extend_from_slice(term);
            }
            // Invalid UTF-8 bytes inside OSC payload
            7 => {
                out.extend_from_slice(b"\x1b]9;\xff\xfe\x80invalid");
                out.extend_from_slice(term);
            }
            // Nested / interrupted ESC sequences
            8 => {
                out.extend_from_slice(b"\x1b\x1b]9;aborted\x1b]2;recovered\x07");
            }
            // Aborted OscEsc (ESC followed by non-backslash, non-], non-ESC)
            9 => {
                out.extend_from_slice(b"\x1b]9;partial\x1bXnoise");
            }
            // Oversized OSC payload (> 8192 bytes) to exercise MAX_OSC_LEN reset
            10 => {
                out.extend_from_slice(b"\x1b]9;");
                out.resize(out.len() + 8300, b'a');
                out.extend_from_slice(term);
            }
            // Random raw bytes including control bytes
            _ => {
                let len = 1 + rng.gen_range(16);
                for _ in 0..len {
                    let b = match rng.gen_range(6) {
                        0 => 0x1b,
                        1 => 0x07,
                        2 => b']',
                        3 => b'\\',
                        4 => b';',
                        _ => (rng.next_u64() & 0xff) as u8,
                    };
                    out.push(b);
                }
            }
        }
    }
    out
}

#[test]
fn osc_parser_chunk_splitting_pbt() {
    for seed in seeds_for(500, 0xC300_0001) {
        let mut rng = Rng::new(seed);
        let stream = gen_osc_stream(&mut rng);
        let trace = [format!("stream_len={}", stream.len())];

        // 1. Single-chunk reference parse
        let mut single_parser = OscParser::new();
        let expected = single_parser.feed(&stream);

        // 2. 1-byte-at-a-time parse
        let mut byte_parser = OscParser::new();
        let mut byte_events = Vec::new();
        for &b in &stream {
            byte_events.extend(byte_parser.feed(&[b]));
        }
        assert_named!(
            byte_events == expected,
            "osc-1byte-matches-single",
            seed,
            0,
            trace,
            "1-byte parse {:?} != single-chunk {:?}",
            byte_events,
            expected
        );

        // 3. Random chunk boundaries (including empty chunks)
        let mut chunk_parser = OscParser::new();
        let mut chunk_events = Vec::new();
        let mut offset = 0;
        let mut chunk_idx = 0;
        while offset < stream.len() {
            let chunk_len = rng.gen_range(19); // 0..=18
            let end = (offset + chunk_len).min(stream.len());
            chunk_events.extend(chunk_parser.feed(&stream[offset..end]));
            offset = end;
            chunk_idx += 1;
        }
        assert_named!(
            chunk_events == expected,
            "osc-random-chunks-matches-single",
            seed,
            chunk_idx,
            trace,
            "random-chunk parse {:?} != single-chunk {:?}",
            chunk_events,
            expected
        );

        // 4. Output contract: no empty titles or empty notification bodies
        for ev in &expected {
            match ev {
                OscEvent::Title(title) => {
                    assert_named!(
                        !title.is_empty(),
                        "osc-title-nonempty",
                        seed,
                        0,
                        trace,
                        "emitted empty OscEvent::Title"
                    );
                }
                OscEvent::Cwd(path) => {
                    assert_named!(
                        !path.is_empty() && !path.contains('\0'),
                        "osc-cwd-nonempty",
                        seed,
                        0,
                        trace,
                        "emitted empty or NUL cwd"
                    );
                }
                OscEvent::Notification { title, body } => {
                    assert_named!(
                        !body.is_empty(),
                        "osc-notification-body-nonempty",
                        seed,
                        0,
                        trace,
                        "emitted empty notification body"
                    );
                    assert_named!(
                        title.as_deref() != Some(""),
                        "osc-notification-title-not-empty-string",
                        seed,
                        0,
                        trace,
                        "emitted Some(\"\") notification title"
                    );
                }
            }
        }
    }
}
