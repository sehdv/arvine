//! Fails if the retired store names come back into crates or the README.

use std::path::{Path, PathBuf};

/// Path suffixes exempt from the scan (add entries here when a retired name is legitimately reused).
const ALLOWED: [&str; 3] = [
    "mux/tests/barn_hook_only.rs",
    "arvine/tests/barn_hook_only_cli.rs",
    "arvine/tests/board_cli.rs",
];

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            walk(&p, out);
        } else if matches!(p.extension().and_then(|x| x.to_str()), Some("rs" | "toml")) {
            out.push(p);
        }
    }
}

/// The old whiteboard store identifiers and the Barn write path are retired; the new
/// Whiteboard uses different names.
#[test]
fn retired_barn_and_whiteboard_store_names_are_gone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let words = [
        ["Whiteboard", "Entry"].concat(),
        ["MAX_", "WHITEBOARD_"].concat(),
        ["feed", "_owned"].concat(),
        ["is_", "reserved_key"].concat(),
        ["barn", "_set"].concat(),
        ["Barn", "Set"].concat(),
        ["arvine", " barn", " set"].concat(),
        ["FEED_", "KEY_PREFIX"].concat(),
    ];
    let mut files = Vec::new();
    walk(&root.join("crates"), &mut files);
    files.push(root.join("README.md"));
    let me = file!().replace('\\', "/");
    let mut bad = Vec::new();
    for p in files {
        let name = p.to_string_lossy().replace('\\', "/");
        if name.ends_with(&me) || name.ends_with("tests/barn_rename_guard.rs") {
            continue;
        }
        if ALLOWED.iter().any(|a| name.ends_with(a)) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            if words.iter().any(|w| line.contains(w.as_str())) {
                bad.push(format!("{name}:{}", i + 1));
            }
        }
    }
    assert!(bad.is_empty(), "retired names found:\n{}", bad.join("\n"));
}
