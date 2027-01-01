//! Showing a requested file: the wiring that only a window can run, checked in the source.

use std::path::{Path, PathBuf};

fn gui() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui")
}

/// A source file without its comment lines and without any whitespace.
fn code(path: &Path) -> String {
    let source = std::fs::read_to_string(path).expect("source is readable");
    source
        .replace("\r\n", "\n")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect()
}

/// Every source file under `dir`, as one text.
fn all_code(dir: &Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(dir).expect("source folder") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            all.push_str(&all_code(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            all.push_str(&code(&path));
        }
    }
    all
}

/// The braces, with what is in them, that open first at or after `from`.
fn block(code: &str, from: usize) -> &str {
    let open = from + code[from..].find('{').expect("a block");
    let mut depth = 0usize;
    for (at, c) in code[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &code[open..=open + at];
                }
            }
            _ => {}
        }
    }
    panic!("the block does not end");
}

/// The body that follows `start` in a file of src/gui.
fn body(file: &str, start: &str) -> String {
    let code = code(&gui().join(file));
    block(&code, code.find(start).expect(start)).to_owned()
}

fn shown() -> String {
    body("file_page.rs", "fnshow_requested_file(")
}

/// The calls that close what is in the way, by what each one closes.
const CLOSES: [(&str, &str); 7] = [
    ("the search", "toggle_palette("),
    ("the settings", "show_view_settings=false"),
    ("a drag in the settings", "end_dragging_opacity("),
    ("the app menu", "show_menu=false"),
    ("a half-typed worktree name", "worktree_input=None"),
    ("the context menu", "close_context_menu("),
    ("the Edits menu", ".opened("),
];

#[test]
fn the_window_takes_the_request_on_a_wake_and_nowhere_else() {
    let all = all_code(&gui());
    let calls =
        all.matches("show_requested_file").count() - all.matches("fnshow_requested_file").count();
    assert_eq!(calls, 1, "one call in src/gui");
    assert_eq!(all.matches("take_file_to_show(").count(), 1);

    let main = code(&gui().join("mod.rs"));
    let wait = main.find(".notified().await").expect("the wake loop waits");
    let start = main[..wait].rfind("loop{").expect("the wake loop");
    assert!(block(&main, start).contains(".show_requested_file("));
    let render = body("mod.rs", "fnrender(");
    assert!(!render.contains("show_requested_file"));
}

#[test]
fn without_a_request_nothing_is_closed_or_opened() {
    let shown = shown();
    let take = shown.find("take_file_to_show(").expect("takes the request");
    let leave = shown.find("return").expect("leaves without a request");
    assert!(take < leave, "the request is taken first");
    for (what, call) in CLOSES {
        let close = shown.find(call).expect(what);
        assert!(leave < close, "{what} closes without a request");
    }
    let open = shown.find("open_file_page(").expect("opens the page");
    assert!(leave < open);
}

#[test]
fn everything_in_the_way_closes_before_the_page_opens() {
    let shown = shown();
    let open = shown.find("open_file_page(").expect("opens the page");
    for (what, call) in CLOSES {
        let close = shown.find(call).expect(what);
        assert!(close < open, "{what} closes after the page opens");
    }
    let menu = body("mouse.rs", "fnclose_context_menu(");
    assert!(menu.contains("context_menu=None"), "{menu}");
}

#[test]
fn a_closed_search_stays_closed_and_the_edits_view_is_not_switched() {
    let shown = shown();
    // One call toggles the search, the other chooses a view: each needs its condition.
    for (condition, call) in [
        ("show_palette", "toggle_palette("),
        ("PeekView::Edits", ".opened("),
    ] {
        let at = shown.find(call).expect(call);
        let before = &shown[..at];
        assert!(before.contains(condition), "{call} without {condition}");
        let depth = before.matches('{').count() - before.matches('}').count();
        assert!(depth > 1, "{call} is not inside a condition");
    }
}

#[test]
fn the_window_is_not_raised_and_no_tab_changes() {
    let shown = shown();
    for never in [
        "activate",
        "focus",
        "select_workspace",
        "next_unread",
        ".tab.",
        "window",
    ] {
        assert!(!shown.contains(never), "{never}");
    }
}
