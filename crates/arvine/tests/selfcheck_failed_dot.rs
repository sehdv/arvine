//! A tab with a failed pane shows a red dot and says "failed".

// The file under test names the theme as `crate::theme`.
use arvine::theme;

#[path = "."]
mod gui {
    use arvine_mux::workspace::Workspace;

    pub struct ArvineView;

    impl ArvineView {
        #[allow(dead_code)] // only `status_of`, which needs the app, calls it
        fn is_streaming(&self, _: &Workspace) -> bool {
            false
        }
    }

    #[allow(dead_code)] // `status_of` needs the app
    #[path = "../src/gui/ring.rs"]
    mod ring;

    mod checks {
        use std::path::PathBuf;

        use arvine::theme::{Appearance, GlassStyle, Theme, UiPrefs};
        use arvine_mux::workspace::{NoticeKind, SplitAxis, WorkspaceManager};
        use gpui::Rgba;

        use super::ring::{ws_status, WsStatus};

        const ALL: [WsStatus; 6] = [
            WsStatus::NeedsInput,
            WsStatus::Failed,
            WsStatus::Review,
            WsStatus::Finished,
            WsStatus::Working,
            WsStatus::Idle,
        ];

        #[test]
        fn the_most_urgent_status_of_all_panes_wins() {
            let kinds = [
                (NoticeKind::NeedsInput, WsStatus::NeedsInput),
                (NoticeKind::Failed, WsStatus::Failed),
                (NoticeKind::Finished, WsStatus::Finished),
            ];
            let mut checked = 0;
            for mask in 0..8usize {
                for reversed in [false, true] {
                    let mut m = WorkspaceManager::new();
                    let (id, a) = m.create_workspace("w", PathBuf::from("."));
                    let b = m.split_pane(id, a, SplitAxis::Horizontal).expect("split");
                    let c = m.split_pane(id, b, SplitAxis::Vertical).expect("split");
                    let mut panes = [a, b, c];
                    if reversed {
                        panes.reverse();
                    }
                    for (i, (kind, _)) in kinds.iter().enumerate() {
                        if mask & (1 << i) != 0 {
                            m.notify_pane_as(id, panes[i], None, "n".into(), Some(*kind))
                                .expect("notify");
                        }
                    }
                    for review in [false, true] {
                        for working in [false, true] {
                            let mut present: Vec<WsStatus> = kinds
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| mask & (1 << i) != 0)
                                .map(|(_, (_, status))| *status)
                                .collect();
                            present.extend(review.then_some(WsStatus::Review));
                            present.extend(working.then_some(WsStatus::Working));
                            let want = ALL
                                .into_iter()
                                .find(|s| present.contains(s))
                                .unwrap_or(WsStatus::Idle);
                            let got = ws_status(m.workspace(id).expect("ws"), review, working);
                            assert_eq!(got, want, "{mask:03b} {reversed} {review} {working}");
                            checked += 1;
                        }
                    }
                }
            }
            assert_eq!(checked, 64);
        }

        /// What one pane, or a look at a whole workspace, does to the notices.
        #[derive(Clone, Copy, Debug)]
        enum Event {
            Notice(usize, NoticeKind),
            Read(usize),
            Select(usize),
        }

        /// Raised, replaced and read notices, over two tabs: the dot follows what is unread in
        /// its own tab only.
        #[test]
        fn the_dot_follows_the_unread_notices_of_its_own_tab() {
            use NoticeKind::{Failed, Finished, NeedsInput};
            let mut events = vec![Event::Select(0), Event::Select(1)];
            for pane in 0..3 {
                events.push(Event::Read(pane));
                events.extend([NeedsInput, Failed, Finished].map(|k| Event::Notice(pane, k)));
            }
            let count = events.len().pow(4);
            assert_eq!(count, 38_416);
            for n in 0..count {
                let sequence: Vec<Event> = (0..4u32)
                    .map(|i| events[n / events.len().pow(i) % events.len()])
                    .collect();
                let mut m = WorkspaceManager::new();
                let (first, a) = m.create_workspace("one", PathBuf::from("."));
                let b = m
                    .split_pane(first, a, SplitAxis::Horizontal)
                    .expect("split");
                let (second, c) = m.create_workspace("two", PathBuf::from("."));
                let ids = [first, second];
                // Panes 0 and 1 are in the first tab, pane 2 in the second.
                let panes = [(0, a), (0, b), (1, c)];
                let mut unread: [Option<NoticeKind>; 3] = [None; 3];
                for event in &sequence {
                    match *event {
                        Event::Notice(p, kind) => {
                            let (tab, pane) = panes[p];
                            m.notify_pane_as(ids[tab], pane, None, "n".into(), Some(kind))
                                .expect("notify");
                            // "Finished" never hides an unread question or failure.
                            let kept =
                                kind == Finished && matches!(unread[p], Some(NeedsInput | Failed));
                            if !kept {
                                unread[p] = Some(kind);
                            }
                        }
                        Event::Read(p) => {
                            m.clear_notice(ids[panes[p].0], panes[p].1);
                            unread[p] = None;
                        }
                        Event::Select(tab) => {
                            m.select_workspace(ids[tab]).expect("select");
                            for (p, (of, _)) in panes.iter().enumerate() {
                                if *of == tab {
                                    unread[p] = None;
                                }
                            }
                        }
                    }
                }
                for (tab, id) in ids.iter().enumerate() {
                    let has = |kind| (0..3).any(|p| panes[p].0 == tab && unread[p] == Some(kind));
                    let want = if has(NeedsInput) {
                        WsStatus::NeedsInput
                    } else if has(Failed) {
                        WsStatus::Failed
                    } else if has(Finished) {
                        WsStatus::Finished
                    } else {
                        WsStatus::Idle
                    };
                    let got = ws_status(m.workspace(*id).expect("ws"), false, false);
                    assert_eq!(got, want, "tab {tab} after {sequence:?}");
                }
            }
        }

        fn themes() -> Vec<Theme> {
            let mut all = Vec::new();
            for appearance in [Appearance::Dark, Appearance::Light] {
                let prefs = UiPrefs {
                    appearance,
                    ..UiPrefs::default()
                };
                all.push(Theme::from_prefs(prefs.clone()));
                for glass_style in [GlassStyle::FrostedLiquid, GlassStyle::Liquid] {
                    for opacity_pct in 0..=100 {
                        all.push(Theme::from_prefs(UiPrefs {
                            frosted: true,
                            glass_style,
                            opacity_pct,
                            ..prefs.clone()
                        }));
                    }
                }
            }
            assert_eq!(all.len(), 406);
            all
        }

        #[test]
        fn every_status_but_idle_has_its_own_label_and_solid_colour() {
            let labels = ALL.map(WsStatus::label);
            let want = [
                Some("needs input"),
                Some("failed"),
                Some("review pending"),
                Some("finished"),
                Some("working"),
                None,
            ];
            assert_eq!(labels, want);
            for t in themes() {
                assert_eq!(WsStatus::Failed.color(t), Some(t.ring_failed()));
                assert_eq!(WsStatus::NeedsInput.color(t), Some(t.ring_needs_input()));
                assert_eq!(WsStatus::Review.color(t), Some(t.ring_review()));
                assert_eq!(WsStatus::Finished.color(t), Some(t.ring_finished()));
                assert_eq!(WsStatus::Working.color(t), Some(t.ring_working()));
                assert_eq!(WsStatus::Idle.color(t), None);
                let colors: Vec<Rgba> = ALL.iter().filter_map(|s| s.color(t)).collect();
                for (i, c) in colors.iter().enumerate() {
                    assert_eq!(c.a, 1.0);
                    assert!(!colors[i + 1..].contains(c), "{c:?} twice");
                }
            }
        }

        fn contrast(a: Rgba, b: Rgba) -> f32 {
            let luminance = |c: Rgba| {
                let lin = |v: f32| {
                    if v <= 0.04045 {
                        v / 12.92
                    } else {
                        ((v + 0.055) / 1.055).powf(2.4)
                    }
                };
                0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
            };
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        }

        #[test]
        fn the_red_stands_out_behind_every_tab_in_every_look() {
            for t in themes() {
                for s in [
                    t.bg_sidebar(),
                    t.bg_menubar(),
                    t.bg_card(),
                    t.bg_card_active(),
                ] {
                    // Glass lets the desktop through; black behind it is the case checked.
                    let shown = Rgba {
                        r: s.r * s.a,
                        g: s.g * s.a,
                        b: s.b * s.a,
                        a: 1.0,
                    };
                    let ratio = contrast(t.ring_failed(), shown);
                    assert!(ratio >= 3.0, "{:?} on {s:?}: {ratio}", t.ring_failed());
                }
            }
        }

        /// Degrees round the colour wheel.
        fn hue(c: Rgba) -> f32 {
            let max = c.r.max(c.g).max(c.b);
            let span = max - c.r.min(c.g).min(c.b);
            let sixth = if max == c.r {
                ((c.g - c.b) / span).rem_euclid(6.0)
            } else if max == c.g {
                (c.b - c.r) / span + 2.0
            } else {
                (c.r - c.g) / span + 4.0
            };
            sixth * 60.0
        }

        #[test]
        fn the_red_is_red_and_not_close_to_another_ring_colour() {
            for t in themes() {
                let red = hue(t.ring_failed());
                let apart = |h: f32| (h - red).abs().min(360.0 - (h - red).abs());
                assert!(apart(0.0) <= 20.0, "not red: {red}");
                for other in ALL.iter().filter(|s| **s != WsStatus::Failed) {
                    if let Some(c) = other.color(t) {
                        assert!(apart(hue(c)) >= 30.0, "{other:?}: {} and {red}", hue(c));
                    }
                }
            }
        }
    }
}
