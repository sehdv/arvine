#![allow(warnings, clippy::all)]
//! A reported folder stays on this machine as the operating system reads it, and a
//! refused report leaves the pane where it was.

use std::path::{Path, PathBuf};

use arvine_mux::osc::{OscEvent, OscParser};
use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

fn folders(payload: &str) -> Vec<String> {
    let stream = format!("\x1b]{payload}\x1b\\");
    let mut out = Vec::new();
    for event in OscParser::new().feed(stream.as_bytes()) {
        match event {
            OscEvent::Cwd(path) => out.push(path),
            other => panic!("{payload:?} gave {other:?}"),
        }
    }
    out
}

/// `std::path::absolute` asks Windows to resolve the spelling without touching the disk.
fn on_this_machine(path: &str) -> bool {
    let full = std::path::absolute(path).expect("absolute");
    let full = full.to_str().expect("utf-8").as_bytes().to_vec();
    if cfg!(windows) {
        full[0].is_ascii_alphabetic() && full[1] == b':' && full[2] == b'\\'
    } else {
        full[0] == b'/' && full.get(1) != Some(&b'/')
    }
}

#[test]
fn keeps_every_reported_folder_on_this_machine() {
    let pieces = ["/", "\\", ".", "..", "?", "??", "UNC", "localhost"];
    let mut last = vec![String::new()];
    let (mut tried, mut kept) = (0, 0);
    for _ in 0..5 {
        last = last
            .iter()
            .flat_map(|w| pieces.iter().map(move |p| format!("{w}{p}")))
            .collect();
        for tail in &last {
            let encoded = tail.replace('\\', "%5C").replace('?', "%3F");
            for payload in [
                format!("9;9;{tail}"),
                format!("9;9;\"{tail}\""),
                format!("9;9;C:/{tail}"),
                format!("7;file:///{encoded}"),
                format!("7;file://localhost{encoded}"),
                format!("7;file:///C:/{encoded}"),
            ] {
                tried += 1;
                for path in folders(&payload) {
                    // A drive path is a plain relative name away from Windows.
                    if cfg!(windows) || path.starts_with('/') {
                        assert!(on_this_machine(&path), "{payload:?} gave {path:?}");
                    }
                    kept += 1;
                }
            }
        }
    }
    assert_eq!(tried, 6 * (8 + 64 + 512 + 4096 + 32768));
    assert!(kept > 10_000, "only {kept} folders");
}

#[test]
fn keeps_the_pane_in_its_folder_after_a_refused_report() {
    let tmp = tempfile::tempdir().expect("tmp");
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b c"));
    std::fs::create_dir(&a).expect("a");
    std::fs::create_dir(&b).expect("b");
    let mut mgr = WorkspaceManager::new();
    let (ws, pane) = mgr.create_workspace("w", a.clone());
    let here = b.to_str().expect("utf-8");
    let stream = format!(
        "\x1b]9;9;\"{here}\"\x1b\\x\x1b]9;9;\\\\localhost\\x\x1b\\\x1b]7;file:////localhost/x\x07"
    );
    let mut reports = 0;
    for event in OscParser::new().feed(stream.as_bytes()) {
        match event {
            OscEvent::Cwd(path) => assert!(mgr.set_pane_cwd(ws, pane, PathBuf::from(path))),
            other => panic!("{other:?}"),
        }
        reports += 1;
    }
    assert_eq!(reports, 1);
    let split = mgr
        .split_pane(ws, pane, SplitAxis::Horizontal)
        .expect("split");
    let w = mgr.workspace(ws).expect("ws");
    assert_eq!(w.panes[&pane].cwd, b);
    assert_eq!(w.panes[&split].cwd, b);
}
