//! Regression, from the pane's shim to the approved run: a commit whose message is piped in
//! (`git commit -F - <<EOF`, the usual heredoc form of agents) must either land with that message
//! once approved, or be refused up front. It must not be held, reviewed and then fail.
#![allow(dead_code)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use arvine::{opener, shim, theme};
use arvine_mux::ipc::IpcServer;
use arvine_mux::review::ReviewMode;
use arvine_mux::workspace::WorkspaceManager;

#[path = "."]
mod gui {
    pub mod tooltips {
        use gpui::{AnyView, App, AppContext, Empty, Window};

        pub fn tip(_: crate::theme::Theme, _: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
            |_, cx| cx.new(|_| Empty).into()
        }
    }

    pub mod wiring {
        use super::diff_view::ParsedDiffLine;
        use gpui::{AnyView, App, Window};
        use std::rc::Rc;

        pub fn changed_lines(_: &[ParsedDiffLine]) -> Rc<Vec<ParsedDiffLine>> {
            Rc::default()
        }

        pub fn peek_tip(
            t: crate::theme::Theme,
            path: String,
            _: Rc<Vec<ParsedDiffLine>>,
        ) -> impl Fn(&mut Window, &mut App) -> AnyView {
            super::tooltips::tip(t, path)
        }
    }

    pub struct ArvineView {
        pub theme: crate::theme::Theme,
        pub selected_diff_file: Option<String>,
        pub diff_tab: diff_view::DiffTab,
    }

    #[path = "../src/gui/diff_view.rs"]
    pub mod diff_view;

    #[path = "../src/gui/code_peek.rs"]
    mod code_peek;

    /// Approves every file of the only pending review; returns what the pane is told.
    pub fn approve_all(
        mgr: &std::sync::Mutex<arvine_mux::workspace::WorkspaceManager>,
        home: &std::path::Path,
    ) -> String {
        let mut mgr = mgr.lock().unwrap();
        let review = mgr.reviews().next().cloned().expect("a pending review");
        let mut state = code_peek::CodePeekState::default();
        state.open(&review);
        let mut job = None;
        for file in &review.files {
            let rules = code_peek::Rules {
                require_deny_reason: false,
                auto_execute_approved: true,
                editor: Default::default(),
                home,
            };
            let approve = code_peek::Action::Approve(file.path.clone());
            job = state.handle(&mut mgr, approve, rules);
        }
        drop(mgr);
        format!("{:?}", code_peek::run_job(job.expect("a job to run")))
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .expect("run git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Runs `git <args>` through the shim in Heavy mode with `input` piped in and approves it if held.
/// `Err` unless it was refused up front or landed with the message `want`.
async fn commit(args: &[&str], input: &str, want: &str) -> Result<(), String> {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    shim::install(home.path(), Path::new(env!("CARGO_BIN_EXE_arvine"))).unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (ws, pane) = mgr
        .lock()
        .unwrap()
        .create_workspace("w", repo.to_path_buf());
    mgr.lock().unwrap().set_review_mode(ReviewMode::Heavy);
    let _server = IpcServer::start(home.path(), mgr.clone()).await.unwrap();

    git(repo, &["init", "-q"]);
    for (key, value) in [
        ("user.name", "t"),
        ("user.email", "t@example.com"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git(repo, &["config", key, value]);
    }
    std::fs::write(repo.join("a.txt"), "old\n").unwrap();
    git(repo, &["add", "a.txt"]);
    git(repo, &["commit", "-q", "-m", "init"]);
    std::fs::write(repo.join("a.txt"), "new\n").unwrap();
    git(repo, &["add", "a.txt"]);

    let name = format!("git{}", std::env::consts::EXE_SUFFIX);
    let mut child = Command::new(home.path().join("shims").join(name))
        .current_dir(repo)
        .args(args)
        .env("ARVINE_HOME", home.path())
        .env("ARVINE_WORKSPACE", ws.to_string())
        .env("ARVINE_PANE", pane.to_string())
        .env_remove(shim::APPROVED_ENV)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The shim may exit without reading it.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output().unwrap();
    if out.status.code() != Some(75) {
        let refused = !out.status.success() && mgr.lock().unwrap().reviews().next().is_none();
        return if refused {
            Ok(())
        } else {
            Err(format!("{args:?} was neither held nor refused: {out:?}"))
        };
    }
    let told = gui::approve_all(&mgr, home.path());
    let landed = git(repo, &["log", "-1", "--format=%s"]);
    if landed == want {
        Ok(())
    } else {
        Err(format!("{args:?} approved, HEAD is {landed:?}: {told}"))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_heredoc_commit_lands_with_its_message() {
    let got = commit(&["commit", "-F", "-"], "fix: piped\n", "fix: piped").await;
    assert_eq!(got, Ok(()));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_way_to_pass_a_message_survives_the_review() {
    let mut bad = Vec::new();
    for args in [
        &["commit", "-m", "fix: piped"][..],
        &["commit", "-F", "-"],
        &["commit", "-F-"],
        &["commit", "-qF", "-"],
        &["commit", "-aF", "-"],
        &["commit", "--file", "-"],
        &["commit", "--file=-"],
        &["commit", "--amend", "-F", "-"],
        &["commit", "-F", "-", "--", "a.txt"],
    ] {
        bad.extend(commit(args, "fix: piped\n", "fix: piped").await.err());
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
