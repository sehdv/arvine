use std::collections::BTreeSet;
use std::path::PathBuf;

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

        for pane in ws.panes.values() {
            if pane.notification.is_some() {
                any_notification = true;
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
        let mut trace: Vec<String> = Vec::new();

        for step in 0..120 {
            let live_ws: Vec<WorkspaceId> = mgr.workspaces().iter().map(|w| w.id).collect();
            let op = if live_ws.is_empty() {
                0
            } else {
                rng.gen_range(12)
            };

            match op {
                // CreateWorkspace (keep workspace count modest so splits/closures collide)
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
