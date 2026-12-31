//! The Code Peek icon is the vector drawing in the theme accent, not a fixed picture.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).expect(path)
}

fn files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            files(&path, found);
        } else {
            found.push(path);
        }
    }
}

/// Without whitespace, so that formatting does not matter.
fn squeeze(text: &str) -> String {
    text.split_whitespace().collect()
}

/// The top-level arguments of a call, from the squeezed text after its `(`.
fn arguments(call: &str) -> Vec<&str> {
    let (mut depth, mut from, mut found) = (0, 0, Vec::new());
    for (at, c) in call.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ',' | ')' if depth == 0 => {
                found.push(&call[from..at]);
                from = at + 1;
                if c == ')' {
                    break;
                }
            }
            _ => {}
        }
    }
    found.retain(|argument| !argument.is_empty());
    found
}

#[test]
fn code_peek_draws_the_vector_in_the_accent() {
    let icons = read("src/gui/icons.rs");
    let body = icons.split("pub fn code_peek(").nth(1).expect("code_peek");
    let body = squeeze(&body[..body.find("\n}").expect("end of fn")]);
    assert_eq!(body, "size:f32,t:Theme)->Svg{icon(CODE_PEEK,size,t.icon())");
    assert!(icons.contains("CODE_PEEK = \"scan-eye\""));
}

#[test]
fn the_drawing_is_real_vector_art() {
    let svg = read("assets/icons/scan-eye.svg");
    assert!(svg.starts_with("<svg"));
    assert!(["<path", "<circle", "<rect"]
        .iter()
        .any(|s| svg.contains(s)));
    assert!(!svg.contains("<image") && !svg.contains("data:"));
}

#[test]
fn the_fixed_picture_is_gone() {
    assert!(!root().join("assets/icons/code-peek.png").exists());
    let mut all = vec![root().join("build.rs")];
    files(&root().join("src"), &mut all);
    files(&root().join("assets"), &mut all);
    for path in all {
        let bytes = std::fs::read(&path).expect("read");
        let text = String::from_utf8_lossy(&bytes);
        for name in ["code-peek.png", "CODE_PEEK_PNG"] {
            assert!(!text.contains(name), "{}: {name}", path.display());
        }
    }
}

#[test]
fn every_caller_passes_the_theme_and_keeps_its_size() {
    let mut sources = Vec::new();
    files(&root().join("src"), &mut sources);
    let mut calls = 0;
    for path in sources {
        let text = squeeze(&std::fs::read_to_string(&path).expect("source"));
        for call in text.split("icons::code_peek(").skip(1) {
            let args = arguments(call);
            assert!(
                matches!(args[..], [_, theme] if theme == "t" || theme.ends_with("theme")),
                "{}: {args:?}",
                path.display()
            );
            calls += 1;
        }
    }
    assert!(calls > 0, "no caller found");
    for (path, call) in [
        ("src/gui/code_peek_view.rs", "icons::code_peek(20.,t)"),
        ("src/gui/code_peek_view.rs", "icons::code_peek(16.,t)"),
        ("src/gui/settings_overlay.rs", "icons::code_peek(14.0,t)"),
    ] {
        assert!(squeeze(&read(path)).contains(call), "{path}: {call}");
    }
}
