use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use arvine::shim::{find_real, install, program_name, worktree_target, APPROVED_ENV};
use arvine_mux::ipc::IpcServer;
use arvine_mux::review::ReviewMode;
use arvine_mux::workspace::WorkspaceManager;
use tempfile::{tempdir, TempDir};

const SUFFIX: &str = std::env::consts::EXE_SUFFIX;

/// A home with the built binary installed as its shims, and a repo with one staged file.
struct Rig {
    home: TempDir,
    repo: TempDir,
}

impl Rig {
    fn new() -> Self {
        let rig = Rig {
            home: tempdir().unwrap(),
            repo: tempdir().unwrap(),
        };
        install(rig.home.path(), Path::new(env!("CARGO_BIN_EXE_arvine"))).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "t"],
            &["config", "user.email", "t@t"],
            &["config", "commit.gpgsign", "false"],
        ] {
            assert!(rig.real(args).status.success(), "git {args:?}");
        }
        std::fs::write(rig.repo.path().join("a.txt"), "one").unwrap();
        assert!(rig.real(&["add", "a.txt"]).status.success());
        rig
    }

    fn real(&self, args: &[&str]) -> Output {
        Command::new("git")
            .current_dir(self.repo.path())
            .args(args)
            .output()
            .unwrap()
    }

    /// The shimmed `git` as a pane sees it; `pane` is `(workspace, pane)`.
    fn shim(&self, args: &[&str], pane: Option<(u64, u64)>, extra: &[(&str, &str)]) -> Output {
        let shims = self.home.path().join("shims");
        let inherited = std::env::var_os("PATH").unwrap();
        let path = std::iter::once(shims.clone()).chain(std::env::split_paths(&inherited));
        let mut command = Command::new(shims.join(format!("git{SUFFIX}")));
        command
            .current_dir(self.repo.path())
            .args(args)
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("ARVINE_HOME", self.home.path())
            .env_remove("ARVINE_WORKSPACE")
            .env_remove("ARVINE_PANE")
            .env_remove(APPROVED_ENV)
            .envs(extra.iter().copied());
        if let Some((ws, pane)) = pane {
            command
                .env("ARVINE_WORKSPACE", ws.to_string())
                .env("ARVINE_PANE", pane.to_string());
        }
        command.output().unwrap()
    }

    fn committed(&self) -> bool {
        self.real(&["rev-parse", "--verify", "-q", "HEAD"])
            .status
            .success()
    }

    async fn serve(&self) -> (IpcServer, (u64, u64)) {
        let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
        let ids = mgr
            .lock()
            .unwrap()
            .create_workspace("w", self.repo.path().to_path_buf());
        mgr.lock().unwrap().set_review_mode(ReviewMode::Heavy);
        let server = IpcServer::start(self.home.path(), mgr).await.unwrap();
        (server, ids)
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn only_git_and_gh_names_are_shims() {
    assert_eq!(program_name(Path::new("x/git.exe")), Some("git"));
    assert_eq!(program_name(Path::new("gh")), Some("gh"));
    assert_eq!(program_name(Path::new("arvine.exe")), None);
    assert_eq!(program_name(Path::new("git-lfs")), None);
}

#[test]
fn install_adds_both_shims_and_replaces_a_stale_one() {
    let dir = tempdir().unwrap();
    let exe = dir.path().join("app");
    std::fs::write(&exe, "v1").unwrap();
    install(dir.path(), &exe).unwrap();
    let shim = |name: &str| dir.path().join("shims").join(format!("{name}{SUFFIX}"));
    assert_eq!(std::fs::read_to_string(shim("gh")).unwrap(), "v1");
    std::fs::remove_file(&exe).unwrap();
    std::fs::write(&exe, "version 2").unwrap();
    install(dir.path(), &exe).unwrap();
    install(dir.path(), &exe).unwrap();
    assert_eq!(std::fs::read_to_string(shim("git")).unwrap(), "version 2");
}

#[test]
fn the_real_program_is_never_one_from_a_shims_directory() {
    let rig = Rig::new();
    let other = Rig::new();
    let own = rig.home.path().join("shims");
    let path: OsString =
        std::env::join_paths([own.clone(), other.home.path().join("shims")]).unwrap();
    assert_eq!(find_real("git", &path, &own), None);
    let out = rig.shim(&["status"], None, &[("PATH", path.to_str().unwrap())]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("no real git"), "{out:?}");
}

#[test]
fn without_a_pane_or_an_app_commands_pass_through() {
    let rig = Rig::new();
    let args = ["rev-parse", "--verify", "nope"];
    let through = rig.shim(&args, None, &[]);
    assert_eq!(through.status.code(), rig.real(&args).status.code());
    assert_eq!(through.stderr, rig.real(&args).stderr);
    // A pane but no app.
    assert!(rig
        .shim(&["commit", "-qm", "x"], Some((1, 1)), &[])
        .status
        .success());
    assert!(rig.committed());
}

#[test]
fn commands_that_cannot_be_gated_never_contact_the_app() {
    let rig = Rig::new();
    std::fs::write(rig.home.path().join("ipc.json"), "broken").unwrap();
    assert!(rig.shim(&["status"], Some((1, 1)), &[]).status.success());
    let gated = rig.shim(&["commit", "-qm", "x"], Some((1, 1)), &[]);
    assert!(!gated.status.success());
    assert!(!rig.committed());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gated_commit_waits_for_review_until_the_app_approves_it() {
    let rig = Rig::new();
    let (_server, pane) = rig.serve().await;
    let queued = rig.shim(&["commit", "-qm", "x"], Some(pane), &[]);
    assert_eq!(queued.status.code(), Some(75), "{queued:?}");
    let said = text(&queued.stdout);
    assert!(said.contains("Review #1 queued"), "{queued:?}");
    assert!(said.contains("NOT executed"), "{queued:?}");
    assert!(!rig.committed());

    let refused = rig.shim(&["commit", "-qm", "x"], Some((pane.0, 999)), &[]);
    assert!(!refused.status.success(), "{refused:?}");
    assert!(!rig.committed());

    let approved = rig.shim(&["commit", "-qm", "x"], Some(pane), &[(APPROVED_ENV, "1")]);
    assert!(approved.status.success(), "{approved:?}");
    assert!(rig.committed());
}

#[test]
fn worktree_calls_name_the_path_they_change() {
    let cwd = Path::new("repo");
    let target = |line: &str| {
        let args: Vec<String> = line.split(' ').map(String::from).collect();
        worktree_target(&args, cwd)
    };
    let under = |p: &str| Some(cwd.join(p));
    assert_eq!(target("worktree add -b topic ../wt main"), under("../wt"));
    assert_eq!(target("worktree remove --force ../wt"), under("../wt"));
    assert_eq!(
        target("-C sub -c a=b worktree add ../wt"),
        Some(PathBuf::from("repo/sub").join("../wt"))
    );
    assert_eq!(target("worktree prune"), Some(cwd.to_path_buf()));
    assert_eq!(target("worktree list"), None);
    assert_eq!(target("commit -m worktree"), None);
}
