//! Regressions: what the open buttons do. Opening a worktree folder must never launch it (on macOS
//! `open -- X.app` runs the bundle), and the README must describe what the buttons really do.
//! Each check accepts any of several fixes.

use std::path::Path;

fn read(rel: &str) -> String {
    let path = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

/// Source without comments, so that a comment alone cannot satisfy a check.
fn code(src: &str) -> String {
    src.lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text tells macOS or its bundles apart before opening.
fn handles_bundles(text: &str) -> bool {
    [
        "macos",
        "MacOs",
        "\"app\"",
        ".app\"",
        "extension()",
        "bundle",
    ]
    .iter()
    .any(|t| text.contains(t))
}

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).expect("read source");
            out.push((path.display().to_string(), code(&text)));
        }
    }
}

#[test]
fn worktree_folder_button_never_launches_an_app_bundle() {
    let src = code(&read("src/gui/worktrees_view.rs"));
    let (_, rest) = src.split_once("\"wt-reveal\"").expect("folder button");
    let (button, _) = rest.split_once("\"wt-rm\"").expect("remove button");
    assert!(
        !button.contains("open_with_system") || handles_bundles(button),
        "a worktree folder named X.app is a directory, and macOS launches it"
    );
}

#[test]
fn no_system_open_of_a_repo_path_ignores_app_bundles() {
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut bad = Vec::new();
    for (file, src) in files {
        for (at, _) in src.match_indices("open_with_system(") {
            let from = src[..at].rfind("fn ").unwrap_or(0);
            // The handler, not the whole view function: the guard belongs next to the call.
            let near = src[from..at].rfind("on_mouse_down(").unwrap_or(0) + from;
            if !handles_bundles(&src[near..at]) {
                bad.push(format!("{file}:{}", src[..at].lines().count()));
            }
        }
    }
    assert!(bad.is_empty(), "unguarded system open: {bad:?}");
}

#[test]
fn readme_describes_the_diff_file_button() {
    let readme = read("../../README.md");
    let line = readme
        .lines()
        .find(|l| l.starts_with("- **Git diff**"))
        .expect("git diff feature");
    let opens = code(&read("src/gui/diff_view.rs")).contains("open_with_system(");
    assert!(
        opens || !line.contains("default app"),
        "the button only reveals the file in the file explorer: {line}"
    );
}

#[test]
fn readme_promises_no_removed_open_action() {
    let readme = read("../../README.md").to_lowercase();
    let opens_files = code(&read("src/gui/diff_view.rs")).contains("open_with_system(")
        || code(&read("src/gui/code_peek.rs")).contains("open_with_system(");
    let stale: Vec<&str> = [
        "default app",
        "open in editor",
        "in your editor",
        "prune stale",
    ]
    .into_iter()
    .filter(|claim| !opens_files && readme.contains(claim))
    .collect();
    assert!(stale.is_empty(), "README still promises: {stale:?}");
}
