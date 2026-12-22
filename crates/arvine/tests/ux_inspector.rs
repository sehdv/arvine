use std::path::PathBuf;

use arvine::cli::parse_args;
use arvine::terminal_input::{map_keystroke, InputAction};

#[test]
fn map_keystroke_handles_altgr_alt_fallback_shift_tab_ctrl_punctuation_and_shift_fallback() {
    // 1. AltGr printable characters (Windows / international keyboards report control=true, alt=true
    //    with the translated printable glyph in key_char).
    for (key, glyph) in [
        ("q", "@"),
        ("7", "{"),
        ("0", "}"),
        ("<", "|"),
        ("ß", "\\"),
        ("e", "€"),
    ] {
        assert_eq!(
            map_keystroke(key, Some(glyph), true, false, true),
            InputAction::WritePty(glyph.as_bytes().to_vec()),
            "AltGr key '{key}' -> '{glyph}' must emit raw UTF-8 bytes"
        );
    }

    // 2. Alt+<key> when OS/GPUI omits key_char (readline word motion & deletion).
    for (key, expected) in [
        ("b", b"\x1bb".as_slice()),
        ("f", b"\x1bf".as_slice()),
        ("d", b"\x1bd".as_slice()),
        (".", b"\x1b.".as_slice()),
        ("backspace", b"\x1b\x7f".as_slice()),
    ] {
        assert_eq!(
            map_keystroke(key, None, false, false, true),
            InputAction::WritePty(expected.to_vec()),
            "Alt+{key} with key_char=None must emit ESC-prefixed sequence"
        );
    }
    // Alt+<key> with key_char present still works.
    assert_eq!(
        map_keystroke("b", Some("b"), false, false, true),
        InputAction::WritePty(b"\x1bb".to_vec())
    );

    // 3. Shift+Tab (Backtab) vs plain Tab.
    assert_eq!(
        map_keystroke("tab", None, false, true, false),
        InputAction::WritePty(b"\x1b[Z".to_vec()),
        "Shift+Tab must emit CSI Z (Backtab)"
    );
    assert_eq!(
        map_keystroke("tab", Some("\t"), false, true, false),
        InputAction::WritePty(b"\x1b[Z".to_vec()),
        "Shift+Tab with key_char must emit CSI Z (Backtab)"
    );
    assert_eq!(
        map_keystroke("tab", None, false, false, false),
        InputAction::WritePty(b"\t".to_vec())
    );

    // 4. Non-letter Ctrl control codes.
    for (key, expected) in [
        ("space", vec![0x00]),
        ("[", vec![0x1b]),
        ("\\", vec![0x1c]),
        ("]", vec![0x1d]),
    ] {
        assert_eq!(
            map_keystroke(key, None, true, false, false),
            InputAction::WritePty(expected),
            "Ctrl+{key} must emit its ASCII control byte"
        );
    }

    // 5. Shift+<letter> fallback when key_char is omitted must preserve uppercase.
    assert_eq!(
        map_keystroke("a", None, false, true, false),
        InputAction::WritePty(b"A".to_vec()),
        "Shift+a without key_char must emit uppercase 'A'"
    );
    assert_eq!(
        map_keystroke("z", None, false, true, false),
        InputAction::WritePty(b"Z".to_vec()),
        "Shift+z without key_char must emit uppercase 'Z'"
    );
    assert_eq!(
        map_keystroke("a", None, false, false, false),
        InputAction::WritePty(b"a".to_vec())
    );
}

fn substitute_placeholder(tok: &str) -> String {
    if let Some(first) = tok.split('|').next() {
        if tok.contains('|') {
            return substitute_placeholder(first);
        }
    }
    match tok {
        "PATH" | "<dir>" | "<path>" | "path" => ".".to_string(),
        "ID" | "<workspace_id>" | "<pane_id>" | "<ws>" | "<pane>" => "1".to_string(),
        "N" => "7878".to_string(),
        "<slug>" | "name" => "demo".to_string(),
        "<t>" | "<title>" => "build".to_string(),
        "<body>" => "done".to_string(),
        other if other.starts_with('<') && other.ends_with('>') => "val".to_string(),
        other => other.to_string(),
    }
}

fn expand_cli_synopsis(line: &str) -> Vec<Vec<String>> {
    // Strip leading "arvine" and any trailing "# comment".
    let code = line.split('#').next().unwrap_or("").trim();
    let rest = code.strip_prefix("arvine").unwrap_or("").trim();
    if rest.is_empty() {
        return vec![Vec::new()];
    }

    // Tokenize keeping bracketed `[...]` optional groups intact.
    let mut groups: Vec<(bool, String)> = Vec::new();
    let mut chars = rest.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == '[' {
            chars.next();
            let mut inner = String::new();
            for ch in chars.by_ref() {
                if ch == ']' {
                    break;
                }
                inner.push(ch);
            }
            groups.push((true, inner.trim().to_string()));
        } else {
            let mut tok = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() || ch == '[' {
                    break;
                }
                tok.push(ch);
                chars.next();
            }
            groups.push((false, tok));
        }
    }

    let materialize = |include_opt: Option<usize>| -> Vec<String> {
        let mut out = Vec::new();
        for (idx, (is_opt, content)) in groups.iter().enumerate() {
            if *is_opt && include_opt != Some(idx) {
                continue;
            }
            for part in content.split_whitespace() {
                out.push(substitute_placeholder(part));
            }
        }
        out
    };

    // Always test with all optional groups omitted, plus each optional group individually enabled.
    let mut variants = vec![materialize(None)];
    for (idx, (is_opt, _)) in groups.iter().enumerate() {
        if *is_opt {
            variants.push(materialize(Some(idx)));
        }
    }
    variants
}

#[test]
fn readme_cli_examples_parse_against_cli_parser() {
    let readme_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../README.md");
    let readme = std::fs::read_to_string(&readme_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", readme_path.display()));

    let cli_section = readme
        .split("## CLI Commands")
        .nth(1)
        .expect("README.md should contain a `## CLI Commands` section");
    let code_block = cli_section
        .split("```")
        .nth(1)
        .expect("`## CLI Commands` should contain a fenced code block");

    let mut checked = 0usize;
    for raw_line in code_block.lines().skip(1) {
        let trimmed = raw_line.trim();
        if !trimmed.starts_with("arvine") {
            continue;
        }
        for args in expand_cli_synopsis(trimmed) {
            checked += 1;
            let parsed = parse_args(&args);
            assert!(
                parsed.is_ok(),
                "README CLI synopsis `{trimmed}` expanded to {:?} failed parse_args: {:?}",
                args,
                parsed.err()
            );
        }
    }
    assert!(
        checked >= 10,
        "expected to validate at least 10 README CLI invocations, checked {checked}"
    );
}

#[test]
fn map_keystroke_handles_shifted_c0_control_punctuation() {
    use arvine::terminal_input::AppShortcut;

    // On US keyboards, @ (Shift+2), ^ (Shift+6), and _ (Shift+-) are shifted keys.
    // Pressing Ctrl+@, Ctrl+^ (Vim alternate file), or Ctrl+_ (readline/bash undo)
    // sets control=true and shift=true, with key reported as either the shifted glyph
    // or the base key.
    let cases = [
        ("@", Some("@"), 0x00u8, "Ctrl+Shift+@"),
        ("@", None, 0x00u8, "Ctrl+Shift+@ (no key_char)"),
        ("2", Some("@"), 0x00u8, "Ctrl+Shift+2 with key_char=@"),
        ("2", None, 0x00u8, "Ctrl+Shift+2 (no key_char)"),
        ("^", Some("^"), 0x1eu8, "Ctrl+Shift+^"),
        ("^", None, 0x1eu8, "Ctrl+Shift+^ (no key_char)"),
        ("6", Some("^"), 0x1eu8, "Ctrl+Shift+6 with key_char=^"),
        ("6", None, 0x1eu8, "Ctrl+Shift+6 (no key_char)"),
        ("_", Some("_"), 0x1fu8, "Ctrl+Shift+_"),
        ("_", None, 0x1fu8, "Ctrl+Shift+_ (no key_char)"),
        ("-", Some("_"), 0x1fu8, "Ctrl+Shift+- with key_char=_"),
        ("-", None, 0x1fu8, "Ctrl+Shift+- (no key_char)"),
    ];

    for (key, key_char, expected, label) in cases {
        assert_eq!(
            map_keystroke(key, key_char, true, true, false),
            InputAction::WritePty(vec![expected]),
            "{label} must emit C0 control byte 0x{expected:02x}"
        );
    }

    // Unshifted C0 punctuation continues to emit the same control bytes.
    for (key, expected) in [
        ("space", 0x00u8),
        ("2", 0x00u8),
        ("[", 0x1bu8),
        ("\\", 0x1cu8),
        ("]", 0x1du8),
        ("6", 0x1eu8),
        ("-", 0x1fu8),
    ] {
        assert_eq!(
            map_keystroke(key, None, true, false, false),
            InputAction::WritePty(vec![expected]),
            "unshifted Ctrl+{key} must emit 0x{expected:02x}"
        );
    }

    // App shortcuts (Ctrl+Shift+<letter>) must still take precedence.
    assert_eq!(
        map_keystroke("n", None, true, true, false),
        InputAction::Shortcut(AppShortcut::NewWorkspace)
    );
    assert_eq!(
        map_keystroke("t", None, true, true, false),
        InputAction::Shortcut(AppShortcut::ToggleFrost)
    );
    assert_eq!(
        map_keystroke("y", None, true, true, false),
        InputAction::Shortcut(AppShortcut::PasteClipboard)
    );
}

#[test]
fn split_ratio_updates_grid_sizes_for_horizontal_vertical_and_nested_splits() {
    use arvine::layout::{compute_pane_grid_sizes, FALLBACK_CELL_PX};
    use arvine_mux::workspace::{SplitAxis, SplitNode, WorkspaceManager};

    // 1. Horizontal split resized via WorkspaceManager::resize_root updates cols proportionally.
    let mut mgr = WorkspaceManager::new();
    let (ws_id, p1) = mgr.create_workspace("demo", PathBuf::from("."));
    let p2 = mgr.split_pane(ws_id, p1, SplitAxis::Horizontal).unwrap();

    mgr.resize_root(ws_id, 0.25).unwrap();
    let layout = &mgr.workspace(ws_id).unwrap().layout;
    assert_eq!(layout.ratio(), Some(0.25));
    let narrow_first = compute_pane_grid_sizes(layout, 1600.0, 900.0, FALLBACK_CELL_PX);
    assert!(
        narrow_first[&p2].0 > narrow_first[&p1].0,
        "ratio=0.25 must give second horizontal pane more cols: {narrow_first:?}"
    );
    assert_eq!(narrow_first[&p1].1, narrow_first[&p2].1);

    mgr.resize_root(ws_id, 0.75).unwrap();
    let layout = &mgr.workspace(ws_id).unwrap().layout;
    let wide_first = compute_pane_grid_sizes(layout, 1600.0, 900.0, FALLBACK_CELL_PX);
    assert!(
        wide_first[&p1].0 > wide_first[&p2].0,
        "ratio=0.75 must give first horizontal pane more cols: {wide_first:?}"
    );

    // 2. Vertical split resized via WorkspaceManager::resize_root updates rows proportionally.
    let mut vmgr = WorkspaceManager::new();
    let (vws, vp1) = vmgr.create_workspace("vert", PathBuf::from("."));
    let vp2 = vmgr.split_pane(vws, vp1, SplitAxis::Vertical).unwrap();
    vmgr.resize_root(vws, 0.75).unwrap();
    let vlayout = &vmgr.workspace(vws).unwrap().layout;
    let vsizes = compute_pane_grid_sizes(vlayout, 1200.0, 1000.0, FALLBACK_CELL_PX);
    assert!(
        vsizes[&vp1].1 > vsizes[&vp2].1,
        "ratio=0.75 must give first vertical pane more rows: {vsizes:?}"
    );
    assert_eq!(vsizes[&vp1].0, vsizes[&vp2].0);

    // 3. Nested splits with non-finite ratios never panic and respect inner ratios.
    let nested = SplitNode::Split {
        axis: SplitAxis::Horizontal,
        ratio: f32::INFINITY,
        first: Box::new(SplitNode::Leaf(1)),
        second: Box::new(SplitNode::Split {
            axis: SplitAxis::Vertical,
            ratio: 0.25,
            first: Box::new(SplitNode::Leaf(2)),
            second: Box::new(SplitNode::Leaf(3)),
        }),
    };
    let nsizes = compute_pane_grid_sizes(&nested, 1600.0, 1000.0, FALLBACK_CELL_PX);
    assert_eq!(nsizes.len(), 3);
    assert!(
        nsizes[&3].1 > nsizes[&2].1,
        "nested vertical split ratio=0.25 must give bottom pane more rows: {nsizes:?}"
    );
}

#[test]
fn render_split_applies_split_ratio_to_rendered_children() {
    let gui_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/gui/mod.rs");
    let src = std::fs::read_to_string(&gui_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", gui_path.display()));

    let fn_start = src
        .find("fn render_split(")
        .expect("crates/arvine/src/gui/mod.rs should define fn render_split");
    let after_fn = &src[fn_start..];
    let split_arm_start = after_fn
        .find("SplitNode::Split")
        .expect("fn render_split should match SplitNode::Split");
    let split_arm = &after_fn[split_arm_start..];
    let arrow_pos = split_arm
        .find("=>")
        .expect("SplitNode::Split match arm should contain `=>`");
    let pattern = &split_arm[..arrow_pos];
    let body_end = split_arm
        .find("impl Render for ArvineView")
        .unwrap_or(split_arm.len());
    let body = &split_arm[arrow_pos..body_end];

    // The SplitNode::Split match pattern must bind `ratio` (not discard it via `..` or `ratio: _`)
    // and the arm body must use that ratio to proportion the rendered `first` and `second` panes.
    let binds_ratio =
        pattern.contains("ratio") && !pattern.contains("ratio: _") && !pattern.contains("ratio:_");
    assert!(
        binds_ratio,
        "ArvineView::render_split ignores `SplitNode::Split.ratio` in pattern `{pattern}`; \
         Ctrl+Space h/l (leader) updates ws.layout.ratio and sync_pty_sizes resizes PTYs by ratio, \
         so render_split must also apply ratio to visual split children"
    );

    let uses_ratio_in_body = body.contains("ratio")
        || body.contains("relative(")
        || body.contains("flex_grow")
        || body.contains("flex_basis");
    assert!(
        uses_ratio_in_body,
        "ArvineView::render_split binds `ratio` but does not apply it to size split children"
    );
}
