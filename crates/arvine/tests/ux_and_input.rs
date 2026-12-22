use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use arvine::layout::{compute_pane_grid_sizes, FALLBACK_CELL_PX};
use arvine::palette::{build_palette_entries, filter_palette, PaletteAction};
use arvine::terminal_input::{insert_cursor_marker, map_keystroke, AppShortcut, InputAction};
use arvine::theme::{load_ui_prefs, save_ui_prefs, Radius, Space, Theme, UiPrefs};
use arvine_mux::workspace::{SplitAxis, SplitNode};
use arvine_pty::{PtyConfig, PtySession};
use gpui::WindowBackgroundAppearance;
use tempfile::tempdir;

#[test]
fn terminal_input_maps_printable_special_ctrl_and_app_shortcuts() {
    // Printable chars & space
    assert_eq!(
        map_keystroke("a", Some("a"), false, false, false),
        InputAction::WritePty(b"a".to_vec())
    );
    assert_eq!(
        map_keystroke("space", None, false, false, false),
        InputAction::WritePty(b" ".to_vec())
    );
    assert_eq!(
        map_keystroke("enter", None, false, false, false),
        InputAction::WritePty(b"\r".to_vec())
    );
    assert_eq!(
        map_keystroke("backspace", None, false, false, false),
        InputAction::WritePty(b"\x7f".to_vec())
    );
    assert_eq!(
        map_keystroke("delete", None, false, false, false),
        InputAction::WritePty(b"\x1b[3~".to_vec())
    );
    assert_eq!(
        map_keystroke("home", None, false, false, false),
        InputAction::WritePty(b"\x1b[H".to_vec())
    );
    assert_eq!(
        map_keystroke("end", None, false, false, false),
        InputAction::WritePty(b"\x1b[F".to_vec())
    );
    assert_eq!(
        map_keystroke("up", None, false, false, false),
        InputAction::WritePty(b"\x1b[A".to_vec())
    );

    // Control characters (Ctrl+A..Ctrl+Z)
    assert_eq!(
        map_keystroke("c", None, true, false, false),
        InputAction::WritePty(vec![0x03])
    );
    assert_eq!(
        map_keystroke("d", None, true, false, false),
        InputAction::WritePty(vec![0x04])
    );
    assert_eq!(
        map_keystroke("l", None, true, false, false),
        InputAction::WritePty(vec![0x0c])
    );
    assert_eq!(
        map_keystroke("^", None, true, true, false),
        InputAction::WritePty(vec![0x1e])
    );
    assert_eq!(
        map_keystroke("_", None, true, true, false),
        InputAction::WritePty(vec![0x1f])
    );

    // App shortcuts (Ctrl+Shift+...) must not leak raw bytes into the PTY.
    assert_eq!(
        map_keystroke("t", None, true, true, false),
        InputAction::Shortcut(AppShortcut::ToggleFrost)
    );
    assert_eq!(
        map_keystroke("n", None, true, true, false),
        InputAction::Shortcut(AppShortcut::NewWorkspace)
    );
    assert_eq!(
        map_keystroke("d", None, true, true, false),
        InputAction::Shortcut(AppShortcut::SplitRight)
    );
    assert_eq!(
        map_keystroke("e", None, true, true, false),
        InputAction::Shortcut(AppShortcut::SplitDown)
    );
    assert_eq!(
        map_keystroke("w", None, true, true, false),
        InputAction::Shortcut(AppShortcut::ClosePane)
    );
    assert_eq!(
        map_keystroke("g", None, true, true, false),
        InputAction::Shortcut(AppShortcut::ToggleDiff)
    );
    assert_eq!(
        map_keystroke("b", None, true, true, false),
        InputAction::Shortcut(AppShortcut::ToggleBarn)
    );
    assert_eq!(
        map_keystroke("p", None, true, true, false),
        InputAction::Shortcut(AppShortcut::TogglePalette)
    );
    assert_eq!(
        map_keystroke("s", None, true, true, false),
        InputAction::Shortcut(AppShortcut::ToggleSync)
    );
    assert_eq!(
        map_keystroke("m", None, true, true, false),
        InputAction::Ignore
    );
    assert_eq!(
        map_keystroke("z", None, true, true, false),
        InputAction::Shortcut(AppShortcut::ToggleZen)
    );
    assert_eq!(
        map_keystroke("c", None, true, true, false),
        InputAction::Shortcut(AppShortcut::CopyBuffer)
    );
    assert_eq!(
        map_keystroke("pageup", None, false, true, false),
        InputAction::Shortcut(AppShortcut::ScrollUp)
    );
    assert_eq!(
        map_keystroke("pagedown", None, false, true, false),
        InputAction::Shortcut(AppShortcut::ScrollDown)
    );
    assert_eq!(
        map_keystroke("h", None, true, true, false),
        InputAction::Ignore
    );
    assert_eq!(
        map_keystroke("l", None, true, true, false),
        InputAction::Ignore
    );
    assert_eq!(
        map_keystroke("i", None, true, true, false),
        InputAction::Ignore
    );
    assert_eq!(
        map_keystroke("y", None, true, true, false),
        InputAction::Shortcut(AppShortcut::PasteClipboard)
    );
}

#[test]
fn ctrl_shift_y_pastes_and_ctrl_shift_v_does_not() {
    let paste = InputAction::Shortcut(AppShortcut::PasteClipboard);
    assert_eq!(map_keystroke("y", None, true, true, false), paste);
    assert_eq!(map_keystroke("Y", None, true, true, false), paste);
    assert_eq!(
        map_keystroke("v", None, true, true, false),
        map_keystroke("q", None, true, true, false)
    );
}

#[test]
fn shift_insert_pastes_and_other_insert_chords_are_unchanged() {
    let paste = InputAction::Shortcut(AppShortcut::PasteClipboard);
    assert_eq!(map_keystroke("insert", None, false, true, false), paste);
    assert_eq!(map_keystroke("Insert", None, false, true, false), paste);
    assert_eq!(map_keystroke("y", None, true, true, false), paste);
    for (c, s, a) in [
        (false, false, false),
        (true, false, false),
        (false, true, true),
        (true, true, false),
    ] {
        assert_ne!(map_keystroke("insert", None, c, s, a), paste, "{c}{s}{a}");
    }
}

#[test]
fn leader_moved_chords_are_ignored_and_plain_ctrl_keys_still_reach_pty() {
    assert_eq!(
        map_keystroke("y", None, true, true, false),
        InputAction::Shortcut(AppShortcut::PasteClipboard)
    );
    for (k, b) in [("h", 0x08u8), ("i", 0x09), ("l", 0x0c), ("m", 0x0d)] {
        assert_eq!(
            map_keystroke(k, None, true, false, false),
            InputAction::WritePty(vec![b]),
            "ctrl+{k}"
        );
        assert_eq!(
            map_keystroke(k, None, true, true, false),
            InputAction::Ignore,
            "ctrl+shift+{k}"
        );
    }
    // The GUI intercepts Ctrl+Space as the leader before this mapping runs.
    assert_eq!(
        map_keystroke("space", None, true, false, false),
        InputAction::WritePty(vec![0x00])
    );
}

#[test]
fn typing_mapped_keystrokes_executes_command_in_real_pty() {
    let dir = tempdir().unwrap();
    let session = PtySession::spawn(PtyConfig {
        cwd: dir.path().to_path_buf(),
        cols: 100,
        rows: 24,
        env: BTreeMap::new(),
        ..Default::default()
    })
    .unwrap();

    for ch in "echo ARVINE_TYPING_WORKS".chars() {
        let s = ch.to_string();
        if let InputAction::WritePty(bytes) = map_keystroke(&s, Some(&s), false, false, false) {
            session.write_input(&bytes).unwrap();
        }
    }
    if let InputAction::WritePty(bytes) = map_keystroke("enter", None, false, false, false) {
        session.write_input(&bytes).unwrap();
    }

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut screen_text = String::new();
    while Instant::now() < deadline {
        screen_text = session.snapshot().lines.join("\n");
        if screen_text.contains("ARVINE_TYPING_WORKS") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        screen_text.contains("ARVINE_TYPING_WORKS"),
        "expected typed command output in PTY, got:\n{screen_text}"
    );
}

#[test]
fn theme_is_pure_black_and_gray_with_toggleable_frosted_glass() {
    let solid = Theme::from_frosted(false);
    assert_eq!(
        solid.window_background(),
        WindowBackgroundAppearance::Opaque
    );
    assert_eq!(solid.bg_base_alpha(), 0xff);
    assert_eq!(solid.bg_sidebar_alpha(), 0xff);

    let frosted = Theme::from_frosted(true);
    assert_eq!(
        frosted.window_background(),
        WindowBackgroundAppearance::FrostedLiquidGlass
    );
    // Frosted surfaces must be genuinely translucent so OS Acrylic/Mica blur is visible.
    assert!(frosted.bg_base_alpha() <= 0x80);
    assert!(frosted.bg_pane_alpha() <= 0x99);
    assert!(frosted.bg_sidebar_alpha() <= 0x99);

    // Astryx semantic spacing & radius tokens stay strictly ordered.
    const {
        assert!(Space::XS < Space::SM && Space::SM < Space::MD && Space::MD < Space::LG);
        assert!(Radius::SM < Radius::MD && Radius::MD < Radius::LG && Radius::LG < Radius::PILL);
    }

    // Every structural surface color must be pure neutral black/gray (no blue tint: r == g == b).
    for (name, hex) in solid.neutral_surface_rgb_hexes() {
        let r = (hex >> 16) & 0xff;
        let g = (hex >> 8) & 0xff;
        let b = hex & 0xff;
        assert!(
            r == g && g == b,
            "surface '{name}' (#{hex:06x}) has non-neutral color tint (expected pure black/gray)"
        );
    }
}

#[test]
fn ui_prefs_persist_frosted_toggle_and_default_cleanly() {
    let dir = tempdir().unwrap();
    assert_eq!(load_ui_prefs(dir.path()), UiPrefs::default());

    let custom = UiPrefs {
        frosted: true,
        opacity_pct: 25,
        glass_style: arvine::theme::GlassStyle::Liquid,
        ..UiPrefs::default()
    };
    save_ui_prefs(dir.path(), &custom).unwrap();
    assert_eq!(load_ui_prefs(dir.path()), custom);

    // Corrupted ui.json falls back cleanly without panicking.
    std::fs::write(dir.path().join("ui.json"), "not valid json").unwrap();
    assert_eq!(load_ui_prefs(dir.path()), UiPrefs::default());
}

#[test]
fn cursor_marker_positions_accurately_including_utf8_and_mid_line() {
    assert_eq!(insert_cursor_marker("echo hi", 7), "echo hi█");
    assert_eq!(insert_cursor_marker("echo hi", 20), "echo hi█");
    assert_eq!(insert_cursor_marker("echo hi", 4), "echo█ hi");
    assert_eq!(insert_cursor_marker("", 0), "█");
    // Multi-byte UTF-8 characters must not split codepoints.
    assert_eq!(insert_cursor_marker("λx→y", 2), "λx█→y");
}

#[test]
fn compute_pane_grid_sizes_splits_proportionally_and_handles_edge_bounds() {
    let single = SplitNode::Leaf(1);
    let full = compute_pane_grid_sizes(&single, 1000.0, 760.0, FALLBACK_CELL_PX);
    let (c_full, r_full) = full[&1];
    assert!(c_full >= 100 && r_full >= 35, "got ({c_full}, {r_full})");

    // Shrinking canvas width (e.g. opening Barn/Diff drawer) reduces cols.
    let narrowed = compute_pane_grid_sizes(&single, 640.0, 760.0, FALLBACK_CELL_PX);
    assert!(narrowed[&1].0 < c_full);

    // Horizontal split with 0.3 / 0.7 ratio gives second pane wider cols.
    let split = SplitNode::Split {
        axis: SplitAxis::Horizontal,
        ratio: 0.3,
        first: Box::new(SplitNode::Leaf(1)),
        second: Box::new(SplitNode::Leaf(2)),
    };
    let sizes = compute_pane_grid_sizes(&split, 1200.0, 760.0, FALLBACK_CELL_PX);
    assert_eq!(sizes.len(), 2);
    assert!(sizes[&2].0 > sizes[&1].0);
    assert_eq!(sizes[&1].1, sizes[&2].1);

    // NaN / zero / negative dimensions never panic and clamp safely.
    let degenerate = compute_pane_grid_sizes(&single, f32::NAN, -50.0, FALLBACK_CELL_PX);
    let (c_min, r_min) = degenerate[&1];
    assert!(c_min >= 20 && r_min >= 6);
}

#[test]
fn command_palette_fuzzy_ranks_actions_and_live_workspaces() {
    let mut mgr = arvine_mux::workspace::WorkspaceManager::new();
    let (ws_id, _) = mgr.create_workspace("billing-api", std::path::PathBuf::from("."));
    let workspaces: Vec<_> = mgr.workspaces().into_iter().cloned().collect();
    let entries = build_palette_entries(&workspaces);

    // Empty query returns full catalog.
    assert_eq!(filter_palette(&entries, "").len(), entries.len());

    // Fuzzy query "glass" ranks Toggle Frosted Glass first.
    let glass = filter_palette(&entries, "glass");
    assert!(!glass.is_empty());
    assert_eq!(glass[0].action, PaletteAction::ToggleGlass);

    // Dynamic workspace jump target is searchable.
    let billing = filter_palette(&entries, "billing");
    assert!(billing
        .iter()
        .any(|e| e.action == PaletteAction::FocusWorkspace(ws_id)));

    // Unmatched gibberish returns empty cleanly.
    assert!(filter_palette(&entries, "zzzzqqqqxxxx").is_empty());
    assert!(entries
        .iter()
        .any(|e| e.action == PaletteAction::CopyBuffer));
    assert!(entries
        .iter()
        .any(|e| e.action == PaletteAction::ScrollBottom));
    assert!(entries
        .iter()
        .any(|e| e.action == PaletteAction::ToggleSync));
    assert!(entries
        .iter()
        .any(|e| e.action == PaletteAction::ToggleZoom));
    assert!(entries.iter().any(|e| e.action == PaletteAction::ToggleZen));
    const {
        assert!(arvine::palette::MAX_VISIBLE_PALETTE_ITEMS >= 8);
    }
}

#[test]
fn palette_fuzzy_search_finds_sync_zoom_and_zen_actions() {
    let entries = build_palette_entries(&[]);
    assert_eq!(
        filter_palette(&entries, "sync")[0].action,
        PaletteAction::ToggleSync
    );
    assert_eq!(
        filter_palette(&entries, "zoom")[0].action,
        PaletteAction::ToggleZoom
    );
    assert_eq!(
        filter_palette(&entries, "zen")[0].action,
        PaletteAction::ToggleZen
    );
}
