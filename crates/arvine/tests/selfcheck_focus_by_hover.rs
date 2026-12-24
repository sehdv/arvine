//! Only the hover handler may say that the focus followed the mouse: the wiring the table
//! tests in `gui/canvas.rs` cannot reach.

use std::path::{Path, PathBuf};

/// A source file without any whitespace, so line endings and wrapping do not matter.
fn squeezed(path: &Path) -> String {
    let src = std::fs::read_to_string(path).unwrap();
    src.split_whitespace().collect()
}

fn src() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn mouse_move_is_the_only_place_that_reports_a_hover() {
    let mut files = Vec::new();
    sources(&src(), &mut files);
    let uses: usize = files
        .iter()
        .map(|f| squeezed(f).matches(".hovered").count())
        .sum();
    // One write in the hover handler and one take in the render.
    assert_eq!(uses, 2);
    let mouse = squeezed(&src().join("gui/mouse.rs"));
    let from = mouse.find("fnmouse_move(").unwrap();
    let body = &mouse[from..from + mouse[from..].find("fnmouse_up_left(").unwrap()];
    assert!(body.contains("self.canvas_scroll.hovered=Some(pid);self.focus_pane_by_id(pid);"));
}

#[test]
fn every_render_takes_the_hover_and_nothing_guesses_it() {
    let canvas = squeezed(&src().join("gui/canvas.rs"));
    let take = canvas.find("self.canvas_scroll.hovered.take()");
    assert!(take.is_some() && take < canvas.find("letSome(ws)=ws.filter"));
    assert!(canvas.contains("self.canvas_scroll.pending=awaited(hovered,ws.active_pane);"));
    assert!(!canvas.contains("mouse_position"));
}
