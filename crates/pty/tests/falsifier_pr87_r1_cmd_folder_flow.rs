#![allow(warnings, clippy::all)]
#![cfg(windows)]
//! A live cmd moves its pane: prompt, terminal, parser and workspace together.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use arvine_mux::osc::OscEvent;
use arvine_mux::workspace::{PaneId, WorkspaceId, WorkspaceManager};
use arvine_pty::{PtyConfig, PtySession};

fn same(a: &Path, b: &Path) -> bool {
    a.canonicalize().expect("a") == b.canonicalize().expect("b")
}

struct Pane {
    session: PtySession,
    mgr: WorkspaceManager,
    ws: WorkspaceId,
    id: PaneId,
    titles: Vec<String>,
    notices: Vec<String>,
}

impl Pane {
    fn wait(&mut self, what: &str, done: impl Fn(&Pane) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            for event in self.session.drain_events() {
                match event {
                    OscEvent::Cwd(path) => {
                        self.mgr.set_pane_cwd(self.ws, self.id, PathBuf::from(path));
                    }
                    OscEvent::Title(title) => self.titles.push(title),
                    OscEvent::Notification { body, .. } => self.notices.push(body),
                }
            }
            if done(self) {
                break;
            }
            let lines = self.session.snapshot().lines;
            assert!(Instant::now() < deadline, "{what}: {lines:?}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn cwd(&self) -> PathBuf {
        self.mgr.workspace(self.ws).expect("ws").panes[&self.id]
            .cwd
            .clone()
    }

    fn shows(&self, end: &str) -> bool {
        let lines = self.session.snapshot().lines;
        lines.iter().any(|l| l.trim_end().ends_with(end))
    }

    fn send(&self, line: &str) {
        self.session
            .write_input(format!("{line}\r").as_bytes())
            .expect("write");
    }
}

#[test]
fn keeps_a_cmd_pane_in_step_with_its_shell() {
    std::env::remove_var("PROMPT");
    let tmp = tempfile::tempdir().expect("tmp");
    let start = tmp.path().join("a b");
    let (one, two) = (start.join("one"), start.join("two;2"));
    std::fs::create_dir_all(&one).expect("one");
    std::fs::create_dir_all(&two).expect("two");
    let session = PtySession::spawn(PtyConfig {
        program: Some("cmd.exe".into()),
        cwd: start.clone(),
        cols: 250,
        ..Default::default()
    })
    .expect("spawn");
    let mut mgr = WorkspaceManager::new();
    let (ws, id) = mgr.create_workspace("w", tmp.path().to_path_buf());
    let mut pane = Pane {
        session,
        mgr,
        ws,
        id,
        titles: Vec::new(),
        notices: Vec::new(),
    };
    pane.wait("start folder", |p| same(&p.cwd(), &start));

    pane.send("cd one");
    pane.wait("cd", |p| same(&p.cwd(), &one));

    // A cmd started inside cmd goes on reporting.
    pane.send("cmd");
    pane.send(r#"cd "..\two;2""#);
    pane.wait("nested cmd", |p| same(&p.cwd(), &two));

    // A prompt chosen in the running shell wins.
    pane.send("prompt mine$G");
    pane.wait("own prompt", |p| p.shows("mine>"));
    pane.send(r"cd ..\one");
    pane.send("echo at %CD:~-3%");
    pane.wait("own prompt moved", |p| p.shows("at one"));
    assert!(same(&pane.cwd(), &two));

    assert_eq!(pane.notices, Vec::<String>::new());
    let long = |t: &String| t.to_lowercase().contains(r"\cmd.exe");
    assert!(!pane.titles.iter().any(long), "{:?}", pane.titles);
}
