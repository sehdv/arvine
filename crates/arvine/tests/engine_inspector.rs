use std::path::PathBuf;

use arvine::palette::{build_palette_entries, filter_palette, fuzzy_score, PaletteAction};
use arvine_mux::workspace::WorkspaceManager;
use arvine_pty::{render_ansi_spans, CellColor};

#[test]
fn ansi_spans_extract_inverse_truecolor_256_16_and_text_attributes() {
    // 1. SGR 7 reverse video with default fg/bg, colored fg + default bg, and explicit fg+bg.
    let raw = concat!(
        "\x1b[7mSELECTED\x1b[0m ",
        "\x1b[7;38;2;255;100;50mWARN\x1b[0m ",
        "\x1b[7;31;44mBOTH\x1b[0m"
    );
    let lines = render_ansi_spans(raw.as_bytes(), 60, 2);
    let row0 = &lines[0];
    assert!(row0.len() >= 5, "expected coalesced spans, got: {row0:?}");

    assert_eq!(row0[0].text, "SELECTED");
    assert!(row0[0].inverse);
    assert_eq!(row0[0].fg, CellColor::Default);
    assert_eq!(row0[0].bg, CellColor::Default);

    assert_eq!(row0[2].text, "WARN");
    assert!(row0[2].inverse);
    assert_eq!(row0[2].fg, CellColor::Rgb(255, 100, 50));
    assert_eq!(row0[2].bg, CellColor::Default);

    assert_eq!(row0[4].text, "BOTH");
    assert!(row0[4].inverse);
    // Named colors stay indexes so the UI can theme them.
    assert_eq!(row0[4].fg, CellColor::Ansi(1));
    assert_eq!(row0[4].bg, CellColor::Ansi(4));

    // 2. Bold + italic + underline, dim + 256-color grayscale, and wide UTF-8 characters.
    let attrs = "\x1b[1;3;4m中文OK\x1b[0m \x1b[2;38;5;244mDIM\x1b[0m";
    let attr_lines = render_ansi_spans(attrs.as_bytes(), 40, 2);
    let sp0 = &attr_lines[0][0];
    assert_eq!(sp0.text, "中文OK");
    assert!(sp0.bold);
    assert!(sp0.italic);
    assert!(sp0.underline);

    let sp2 = &attr_lines[0][2];
    assert_eq!(sp2.text, "DIM");
    assert!(sp2.dim);
    assert_eq!(sp2.fg, CellColor::Rgb(128, 128, 128));
}

#[test]
fn render_split_inverse_video_does_not_leave_transparent_fg() {
    let gui_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/gui/mod.rs");
    let src = std::fs::read_to_string(&gui_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", gui_path.display()));

    let fn_start = src
        .find("fn render_split(")
        .expect("crates/arvine/src/gui/mod.rs should define fn render_split");
    let fn_end = src[fn_start..]
        .find("impl Render for ArvineView")
        .map(|off| fn_start + off)
        .unwrap_or(src.len());
    let body = &src[fn_start..fn_end];

    // If render_split handles `sp.inverse` inline using transparent `rgba(0x00000000)` as
    // `default_bg` and calls `std::mem::swap(&mut fg, &mut bg)`, `default_bg` is moved into `fg`
    // (making text completely invisible with alpha=0) whenever `sp.bg == CellColor::Default`.
    // Guarding on `if bg == default_bg` after the swap never fires because `fg` was opaque.
    if let Some(inv_pos) = body.find("if sp.inverse") {
        let inv_block_end = body[inv_pos..]
            .find("if sp.dim")
            .map(|off| inv_pos + off)
            .unwrap_or((inv_pos + 400).min(body.len()));
        let inv_block = &body[inv_pos..inv_block_end];

        let uses_transparent_default_bg = body.contains("rgba(0x00000000)");
        let swaps_fg_bg = inv_block.contains("swap(&mut fg, &mut bg)")
            || inv_block.contains("swap(&mut bg, &mut fg)");
        let checks_bg_after_swap = inv_block.contains("if bg == default_bg");
        let checks_fg_after_swap =
            inv_block.contains("if fg == default_bg") || inv_block.contains("fg == default_bg");

        assert!(
            !(uses_transparent_default_bg
                && swaps_fg_bg
                && checks_bg_after_swap
                && !checks_fg_after_swap),
            "render_split inverse-video block swaps transparent default_bg (0x00000000) into `fg` \
             and then checks `if bg == default_bg` instead of `if fg == default_bg`, leaving \
             SGR 7 reverse-video text completely transparent/invisible:\n{inv_block}"
        );
    }
}

#[test]
fn palette_catalog_and_fuzzy_scoring_cover_static_actions_and_dynamic_targets() {
    let mut mgr = WorkspaceManager::new();
    let (ws1, p1) = mgr.create_workspace("alpha-service", PathBuf::from("."));
    let p2 = mgr
        .split_pane(ws1, p1, arvine_mux::workspace::SplitAxis::Horizontal)
        .unwrap();
    let workspaces: Vec<_> = mgr.workspaces().into_iter().cloned().collect();
    let entries = build_palette_entries(&workspaces);

    // 12 static actions + 1 workspace + 2 panes = 15 entries (> 12).
    assert!(
        entries.len() > 12,
        "expected > 12 palette entries with an active workspace, got {}",
        entries.len()
    );
    assert!(entries
        .iter()
        .any(|e| e.action == PaletteAction::FocusWorkspace(ws1)));
    assert!(entries
        .iter()
        .any(|e| e.action == PaletteAction::FocusPane(ws1, p2)));

    // Exact > prefix > substring > subsequence ordering.
    let exact = fuzzy_score("split", "split").unwrap();
    let prefix = fuzzy_score("split pane right", "split").unwrap();
    let substr = fuzzy_score("do split pane", "split").unwrap();
    let subseq = fuzzy_score("s_p_l_i_t", "split").unwrap();
    assert!(exact > prefix && prefix > substr && substr > subseq);
    assert_eq!(fuzzy_score("anything", "   "), Some(0));
    assert_eq!(fuzzy_score("café", "fé"), fuzzy_score("café", "fé"));

    // Empty query preserves full catalog order.
    let all = filter_palette(&entries, "");
    assert_eq!(all.len(), entries.len());
}

#[test]
fn command_palette_keyboard_selection_matches_rendered_list_bounds() {
    let mod_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/gui/mod.rs");
    let panels_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/gui/panels.rs");
    let mod_src = std::fs::read_to_string(&mod_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", mod_path.display()));
    let panels_src = std::fs::read_to_string(&panels_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", panels_path.display()));

    let key_start = mod_src
        .find("fn handle_palette_key(")
        .expect("crates/arvine/src/gui/mod.rs should define fn handle_palette_key");
    let key_end = mod_src[key_start..]
        .find("fn handle_key_down(")
        .map(|off| key_start + off)
        .unwrap_or(mod_src.len());
    let key_body = &mod_src[key_start..key_end];

    let overlay_start = panels_src
        .find("fn render_palette_overlay(")
        .expect("crates/arvine/src/gui/panels.rs should define fn render_palette_overlay");
    let overlay_end = panels_src[overlay_start..]
        .find("fn render_barn_drawer(")
        .map(|off| overlay_start + off)
        .unwrap_or(panels_src.len());
    let overlay_body = &panels_src[overlay_start..overlay_end];

    // 1. If render_palette_overlay truncates the displayed list with `.take(N)`,
    //    handle_palette_key's "enter" arm must apply the same cap so Enter never executes
    //    an unrendered entry different from the highlighted row.
    let overlay_caps_to_12 = overlay_body.contains(".take(12)");
    if overlay_caps_to_12 {
        let enter_start = key_body
            .find("\"enter\"")
            .expect("handle_palette_key should handle enter");
        let enter_body = &key_body[enter_start..];
        assert!(
            enter_body.contains(".take(12)") || enter_body.contains("PALETTE"),
            "render_palette_overlay truncates visible entries with `.take(12)` while \
             handle_palette_key's \"enter\" arm indexes the uncapped list, causing Enter \
             to execute an unrendered item instead of the highlighted row"
        );
    }

    // 2. Pressing "down" must clamp `palette_selected` against the match count rather than
    //    incrementing unboundedly (which causes `up` to appear stuck and desyncs selection).
    let down_start = key_body
        .find("\"down\"")
        .expect("handle_palette_key should handle down");
    let down_end = key_body[down_start..]
        .find("\"backspace\"")
        .map(|off| down_start + off)
        .unwrap_or((down_start + 200).min(key_body.len()));
    let down_arm = &key_body[down_start..down_end];

    let clamps_down = down_arm.contains(".min(")
        || down_arm.contains("clamp(")
        || down_arm.contains("len()")
        || down_arm.contains("filter_palette");
    assert!(
        clamps_down,
        "handle_palette_key's \"down\" arm increments `palette_selected` without clamping \
         to the filtered match count:\n{down_arm}"
    );
}
