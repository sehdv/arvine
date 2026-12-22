//! Regressions: the shim must not break commands nobody asked to review, option values must not
//! count as pathspecs, and the Context page must list the skills Claude loads.

use std::path::Path;
use std::sync::{Arc, Mutex};

use arvine_mux::agent_context::{discover_context, ContextKind, ContextScope};
use arvine_mux::commit_tree::CommitTree;
use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::review::ReviewMode;
use arvine_mux::workspace::WorkspaceManager;

fn words(line: &str) -> Vec<String> {
    line.split(' ').map(String::from).collect()
}

/// The answers to `calls`, each `(mode, pane offset, program, args)`.
async fn answers(
    calls: Vec<(ReviewMode, u64, &str, Vec<String>)>,
) -> Vec<Result<IpcResponse, String>> {
    let dir = tempfile::tempdir().unwrap();
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let (workspace_id, pane) = mgr
        .lock()
        .unwrap()
        .create_workspace("w", dir.path().to_path_buf());
    let _server = IpcServer::start(dir.path(), mgr.clone()).await.unwrap();
    let client = IpcClient::from_home(dir.path()).unwrap();
    let mut out = Vec::new();
    for (mode, offset, program, args) in calls {
        mgr.lock().unwrap().set_review_mode(mode);
        let cmd = IpcCommand::Shim {
            workspace_id,
            pane_id: pane + offset,
            cwd: dir.path().to_path_buf(),
            program: program.to_string(),
            args,
        };
        out.push(client.send(&cmd).await);
    }
    out
}

/// An editor started from a pane keeps its environment after the pane closes or the app restarts.
#[tokio::test]
async fn with_review_off_a_commit_from_a_closed_pane_runs() {
    let got = answers(vec![(ReviewMode::No, 100, "git", words("commit -m x"))]).await;
    assert!(matches!(got[0], Ok(IpcResponse::PassThrough)), "{got:?}");
}

#[tokio::test]
async fn commands_the_mode_does_not_gate_are_never_refused() {
    let many: Vec<String> = words("commit -m x --")
        .into_iter()
        .chain((0..300).map(|i| format!("f{i}")))
        .collect();
    let long = vec!["commit".into(), "-m".into(), "x".repeat(20_000)];
    let merge = words("pr merge 5 --squash");
    let mut calls = Vec::new();
    for offset in [0, 100] {
        for mode in [ReviewMode::No, ReviewMode::Light] {
            for args in [words("commit -m x"), many.clone(), long.clone()] {
                calls.push((mode, offset, "git", args));
            }
        }
        calls.push((ReviewMode::No, offset, "gh", merge.clone()));
    }
    let names: Vec<String> = calls
        .iter()
        .map(|(mode, offset, program, args)| {
            format!("{mode:?} pane+{offset} {program} ({} args)", args.len())
        })
        .collect();
    let refused: Vec<_> = names
        .iter()
        .zip(answers(calls).await)
        .filter(|(_, got)| !matches!(got, Ok(IpcResponse::PassThrough)))
        .collect();
    assert!(refused.is_empty(), "{refused:#?}");
}

/// A repository with a change to `a.txt` in the worktree only.
fn unstaged() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &str| {
        let out = std::process::Command::new("git")
            .current_dir(dir.path())
            .args(words(args))
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args}: {out:?}");
    };
    git("init -q");
    for config in ["user.name t", "user.email t@t", "commit.gpgsign false"] {
        git(&format!("config {config}"));
    }
    std::fs::write(dir.path().join("a.txt"), "old\n").unwrap();
    std::fs::write(dir.path().join("t.txt"), "template\n").unwrap();
    git("add a.txt t.txt");
    git("commit -q -m base");
    std::fs::write(dir.path().join("a.txt"), "new\n").unwrap();
    dir
}

/// Whether `git <line>` would take the unstaged change.
fn takes_worktree(dir: &Path, line: &str) -> bool {
    let tree = CommitTree::new(dir, &words(line)).unwrap().unwrap();
    !tree.diff(&["--name-only"]).unwrap().is_empty()
}

#[test]
fn option_values_never_count_as_worktree_content() {
    let dir = unstaged();
    let mut wrong = Vec::new();
    for line in [
        "commit --trailer k:v -m x",
        "commit --trailer Reviewed-by:a -m x",
        "commit --fixup HEAD",
        "commit --squash HEAD -m x",
        "commit --reuse-message HEAD",
        "commit --reedit-message HEAD",
        "commit --template t.txt -m x",
        "commit --cleanup verbatim -m x",
        "commit -uno -m x",
        "commit --trailer=k:v --fixup=HEAD",
        "commit -C HEAD",
    ] {
        if takes_worktree(dir.path(), line) {
            wrong.push(line);
        }
        // A real pathspec after the same options still counts.
        let with_path = format!("{line} -- a.txt");
        assert!(takes_worktree(dir.path(), &with_path), "{with_path}");
    }
    assert!(wrong.is_empty(), "taken for pathspec commits: {wrong:#?}");
}

fn put(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "x").unwrap();
}

/// `(kind, scope, name)` of what is found for files at `rel` under the workspace and home.
fn found(rels: &[&str]) -> Vec<(ContextKind, ContextScope, String)> {
    let dir = tempfile::tempdir().unwrap();
    let (ws, home) = (dir.path().join("ws"), dir.path().join("home"));
    for rel in rels {
        put(&ws.join(rel));
        put(&home.join(rel));
    }
    discover_context(&ws, &home)
        .into_iter()
        .map(|e| (e.kind, e.scope, e.name))
        .collect()
}

#[test]
fn claude_skills_are_listed() {
    let got = found(&[".claude/skills/ship/SKILL.md"]);
    let want = (ContextKind::Skill, ContextScope::Global, "ship".to_string());
    assert!(got.contains(&want), "{got:?}");
}

#[test]
fn skills_and_rules_are_listed_from_both_agent_folders_in_both_scopes() {
    let got = found(&[
        ".claude/skills/one/SKILL.md",
        ".agents/skills/two/SKILL.md",
        ".claude/rules/three.md",
        ".agents/rules/four.md",
    ]);
    let mut missing = Vec::new();
    for scope in [ContextScope::Project, ContextScope::Global] {
        for (kind, name) in [
            (ContextKind::Skill, "one"),
            (ContextKind::Skill, "two"),
            (ContextKind::Rule, "three.md"),
            (ContextKind::Rule, "four.md"),
        ] {
            let want = (kind, scope, name.to_string());
            if !got.contains(&want) {
                missing.push(want);
            }
        }
    }
    assert!(missing.is_empty(), "missing {missing:#?}");
}
