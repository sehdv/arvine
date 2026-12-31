//! A request over the local connection asks the window to show one file of an open tab.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse, IpcServer};
use arvine_mux::show_file::FileToShow;
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceId, WorkspaceManager};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn write(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "one\ntwo\n").unwrap();
}

fn repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "trunk"]);
    write(&dir.join("base.txt"));
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "first"]);
}

/// A link to a folder: a junction on Windows, which needs no privilege.
fn link(from: &Path, to: &Path) {
    #[cfg(windows)]
    {
        let out = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(from)
            .arg(to)
            .output()
            .unwrap();
        assert!(out.status.success(), "mklink: {out:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, from).unwrap();
}

struct Rig {
    dir: TempDir,
    mgr: Arc<Mutex<WorkspaceManager>>,
    server: IpcServer,
    client: IpcClient,
}

/// Repositories `one` (with `sub` and the nested repository `inner`), `two`, `repo`,
/// `repo-old` and `loose`, which no test opens, and the plain folder `plain`.
async fn rig() -> Rig {
    let dir = tempdir().unwrap();
    for name in ["one", "one/inner", "two", "repo", "repo-old", "loose"] {
        repo(&dir.path().join(name));
    }
    for file in [
        "one/sub/deep/a b é.rs",
        "one/inner/in.txt",
        "two/second.txt",
        "repo-old/old.txt",
        "loose/none.txt",
        "plain/p.txt",
    ] {
        write(&dir.path().join(file));
    }
    let mgr = Arc::new(Mutex::new(WorkspaceManager::new()));
    let server = IpcServer::start(dir.path(), mgr.clone()).await.unwrap();
    let client = IpcClient::from_home(dir.path()).unwrap();
    Rig {
        dir,
        mgr,
        server,
        client,
    }
}

impl Rig {
    fn at(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.dir.path().to_path_buf(), |path, part| path.join(part))
    }

    fn open(&self, rel: &str) -> (WorkspaceId, PaneId) {
        let cwd = self.at(rel);
        self.mgr.lock().unwrap().create_workspace(rel, cwd)
    }

    fn focus(&self, tab: (WorkspaceId, PaneId)) {
        self.mgr.lock().unwrap().focus_pane(tab.0, tab.1).unwrap();
    }

    async fn ask(
        &self,
        path: PathBuf,
        line: Option<u32>,
        pane_id: Option<PaneId>,
    ) -> Result<IpcResponse, String> {
        let command = IpcCommand::ShowFile {
            path,
            line,
            pane_id,
        };
        self.client.send(&command).await
    }

    fn take(&self) -> Option<FileToShow> {
        self.mgr.lock().unwrap().take_file_to_show()
    }

    async fn accepted(&self, rel: &str, pane_id: Option<PaneId>) -> FileToShow {
        let resp = self.ask(self.at(rel), None, pane_id).await;
        assert!(matches!(resp, Ok(IpcResponse::Ok)), "{rel}: {resp:?}");
        self.take().unwrap()
    }

    fn check(&self, shown: &FileToShow, root: &str, path: &str) {
        assert_eq!(
            std::fs::canonicalize(&shown.root).unwrap(),
            std::fs::canonicalize(self.at(root)).unwrap(),
            "root of {path}"
        );
        assert!(!shown.root.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(shown.path, path);
    }

    /// The refusal text; nothing may wait afterwards and the revision stays.
    async fn refused(&self, path: PathBuf) -> String {
        let before = self.mgr.lock().unwrap().revision();
        let resp = self.ask(path.clone(), None, None).await;
        let Err(message) = resp else {
            panic!("{}: {resp:?}", path.display());
        };
        assert_eq!(self.take(), None, "{}", path.display());
        assert_eq!(self.mgr.lock().unwrap().revision(), before);
        message
    }
}

#[tokio::test]
async fn a_file_of_any_open_tab_is_accepted() {
    let r = rig().await;
    r.open("one/sub");
    r.open("two");
    let cases = [
        ("one/base.txt", "one", "base.txt", Some(7)),
        ("one/sub/deep/a b é.rs", "one", "sub/deep/a b é.rs", None),
        ("one/inner/in.txt", "one", "inner/in.txt", Some(1)),
        ("two/second.txt", "two", "second.txt", None),
        ("two/base.txt", "two", "base.txt", Some(u32::MAX)),
    ];
    for (file, root, path, line) in cases {
        let resp = r.ask(r.at(file), line, None).await;
        assert!(matches!(resp, Ok(IpcResponse::Ok)), "{file}: {resp:?}");
        let shown = r.take().unwrap();
        r.check(&shown, root, path);
        assert_eq!(shown.line, line, "{file}");
    }
    r.server.shutdown();
}

#[tokio::test]
async fn own_pane_then_its_tab_then_the_active_tab_then_the_others() {
    let r = rig().await;
    let outer = r.open("one");
    let inner = r.open("one/inner");
    let other = r.open("two");
    let file = "one/inner/in.txt";
    let cases = [
        (outer, None, "one", "inner/in.txt"),
        (inner, None, "one/inner", "in.txt"),
        // Neither the active tab nor the asking pane holds it: the others, in tab order.
        (other, None, "one", "inner/in.txt"),
        (other, Some(9999), "one", "inner/in.txt"),
        (outer, Some(inner.1), "one/inner", "in.txt"),
        (inner, Some(outer.1), "one", "inner/in.txt"),
    ];
    for (active, pane, root, path) in cases {
        r.focus(active);
        let shown = r.accepted(file, pane).await;
        r.check(&shown, root, path);
    }
    r.server.shutdown();
}

#[tokio::test]
async fn a_pane_in_another_repository_than_its_tabs_active_pane() {
    let r = rig().await;
    let (ws, first) = r.open("two");
    let second = {
        let mut mgr = r.mgr.lock().unwrap();
        let second = mgr.split_pane(ws, first, SplitAxis::Horizontal).unwrap();
        assert!(mgr.set_pane_cwd(ws, first, r.at("one/inner")));
        second
    };
    let active = r.open("one");
    r.focus(active);
    // The pane's own folder comes before the active tab.
    let shown = r.accepted("one/inner/in.txt", Some(first)).await;
    r.check(&shown, "one/inner", "in.txt");
    // A pane in `two` asks for the same file: the active tab is next.
    let shown = r.accepted("one/inner/in.txt", Some(second)).await;
    r.check(&shown, "one", "inner/in.txt");
    // Its tab's folder comes before the active tab too.
    {
        let mut mgr = r.mgr.lock().unwrap();
        assert!(mgr.set_pane_cwd(ws, first, r.at("plain")));
        assert!(mgr.set_pane_cwd(ws, second, r.at("one/inner")));
    }
    let shown = r.accepted("one/inner/in.txt", Some(first)).await;
    r.check(&shown, "one/inner", "in.txt");
    r.server.shutdown();
}

#[tokio::test]
async fn links_count_by_where_they_lead() {
    let r = rig().await;
    r.open("one");
    r.open("repo");
    link(&r.at("one/out"), &r.at("loose"));
    link(&r.at("plain/in"), &r.at("one/sub"));
    link(&r.at("one/meta"), &r.at("one/.git"));
    let shown = r.accepted("plain/in/deep/a b é.rs", None).await;
    r.check(&shown, "one", "sub/deep/a b é.rs");
    r.refused(r.at("one/out/none.txt")).await;
    r.refused(r.at("one/meta/config")).await;
    r.server.shutdown();
}

#[tokio::test]
async fn refusals_say_why_and_leave_nothing() {
    let r = rig().await;
    let none_open = r.refused(r.at("one/base.txt")).await;
    r.open("plain");
    assert_eq!(r.refused(r.at("plain/p.txt")).await, none_open);
    r.open("one");
    r.open("repo");

    let outside = [
        "loose/none.txt",
        "repo-old/old.txt",
        "two/second.txt",
        "plain/p.txt",
    ];
    for file in outside {
        assert_eq!(r.refused(r.at(file)).await, none_open, "{file}");
    }
    let dots = r.at("one").join("..").join("loose").join("none.txt");
    assert_eq!(r.refused(dots).await, none_open);

    let no_file = r.refused(r.at("one/missing.txt")).await;
    assert_eq!(r.refused(r.at("one/sub")).await, no_file);

    let relative = r.refused(PathBuf::from("base.txt")).await;
    assert_eq!(r.refused(PathBuf::new()).await, relative);
    assert_eq!(r.refused(PathBuf::from("no/such")).await, relative);

    let git_data = r.refused(r.at("one/.git/config")).await;
    assert_eq!(r.refused(r.at("one/inner/.git/HEAD")).await, git_data);
    if cfg!(windows) {
        assert_eq!(r.refused(r.at("one/.GIT/config")).await, git_data);
    }

    let kinds = BTreeSet::from([none_open, no_file, relative, git_data]);
    assert_eq!(kinds.len(), 4, "{kinds:?}");
    r.server.shutdown();
}

#[tokio::test]
async fn the_newest_request_waits_once_and_nothing_else_changes() {
    let r = rig().await;
    let first = r.open("one");
    r.open("two");
    r.focus(first);
    let state = || {
        let mut v = serde_json::to_value(&*r.mgr.lock().unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("revision");
        v
    };
    let before = state();
    let revision = r.mgr.lock().unwrap().revision();

    r.ask(r.at("one/base.txt"), None, None).await.unwrap();
    assert!(r.mgr.lock().unwrap().revision() > revision);
    r.ask(r.at("two/second.txt"), Some(2), Some(first.1))
        .await
        .unwrap();
    let refused = r.ask(r.at("loose/none.txt"), None, None).await;
    assert!(refused.is_err(), "{refused:?}");
    // Not saved with the tabs.
    assert_eq!(state(), before);

    let shown = r.take().unwrap();
    r.check(&shown, "two", "second.txt");
    assert_eq!(shown.line, Some(2));
    assert_eq!(r.take(), None);
    let text = std::fs::read_to_string(r.at("two/second.txt")).unwrap();
    assert_eq!(text, "one\ntwo\n");
    r.server.shutdown();
}

#[tokio::test]
async fn a_wrong_key_is_refused() {
    let r = rig().await;
    r.open("one");
    let info = std::fs::read_to_string(r.at("ipc.json")).unwrap();
    let mut info: Value = serde_json::from_str(&info).unwrap();
    info["key"] = json!("0".repeat(64));
    let home = tempdir().unwrap();
    std::fs::write(home.path().join("ipc.json"), info.to_string()).unwrap();
    let stranger = IpcClient::from_home(home.path()).unwrap();
    let command = IpcCommand::ShowFile {
        path: r.at("one/base.txt"),
        line: None,
        pane_id: None,
    };
    let resp = stranger.send(&command).await;
    assert!(resp.is_err(), "{resp:?}");
    assert_eq!(r.take(), None);
    r.server.shutdown();
}

#[test]
fn wire_format() {
    let short: IpcCommand =
        serde_json::from_value(json!({"cmd": "show_file", "path": "/a"})).unwrap();
    assert!(matches!(
        short,
        IpcCommand::ShowFile {
            line: None,
            pane_id: None,
            ..
        }
    ));
    let old = [
        json!({"cmd": "list_workspaces"}),
        json!({"cmd": "focus_pane", "workspace_id": 1, "pane_id": 2}),
        json!({"cmd": "pane_tail", "workspace_id": null, "pane_id": 2, "lines": 3}),
        json!({"cmd": "worktree_changed", "workspace_id": 1, "pane_id": 2, "path": "/w"}),
    ];
    for wire in old {
        let command: IpcCommand = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&command).unwrap(), wire);
    }
}

fn send_ok(resp: Result<IpcResponse, String>, case: &str) {
    assert!(matches!(resp, Ok(IpcResponse::Ok)), "{case}: {resp:?}");
}

#[tokio::test]
async fn names_that_only_look_like_git_data_are_shown() {
    let r = rig().await;
    r.open("one");
    let git_data = r.refused(r.at("one/.git/config")).await;
    let deep = format!("{}f.txt", "a-rather-long-folder-name/".repeat(9));
    let shown = [
        ".gitignore",
        ".gitattributes",
        ".github/workflows/ci.yml",
        "a.git",
        "x.git/y",
        ".git.bak/x",
        ".gitx/y",
        "git/config",
        "[1] (2) {3} & %PATH% ! ' ; , #.txt",
        "файл 中 🎉.rs",
        "no_extension",
        deep.as_str(),
    ];
    for path in shown {
        write(&r.at(&format!("one/{path}")));
    }
    std::fs::write(r.at("one/empty"), "").unwrap();
    std::fs::write(r.at("one/binary"), [0u8, 159, 146, 150]).unwrap();
    let mut cases = 0;
    for path in shown.into_iter().chain(["empty", "binary"]) {
        let file = r.at(&format!("one/{path}"));
        send_ok(r.ask(file, None, None).await, path);
        r.check(&r.take().unwrap(), "one", path);
        cases += 1;
    }
    assert_eq!(cases, 14);

    // A ".git" that is a file, or a folder that git did not make.
    write(&r.at("one/m/.git"));
    write(&r.at("one/n/.Git/x"));
    for path in ["one/m/.git", "one/n/.Git/x", "one/.git/info/exclude"] {
        assert_eq!(r.refused(r.at(path)).await, git_data, "{path}");
    }
    r.server.shutdown();
}

#[tokio::test]
async fn only_the_part_below_the_root_is_git_data() {
    let r = rig().await;
    repo(&r.at("h/.git/r"));
    r.open("h/.git/r");
    let shown = r.accepted("h/.git/r/base.txt", None).await;
    r.check(&shown, "h/.git/r", "base.txt");
    r.server.shutdown();
}

#[tokio::test]
async fn folders_that_hold_nothing_are_passed_over() {
    let r = rig().await;
    git(&r.at("plain"), &["init", "-q", "--bare", "bare.git"]);
    for folder in [
        "nowhere",
        "plain/bare.git",
        "one/.git",
        "plain",
        "two/second.txt",
    ] {
        r.open(folder);
    }
    let bare = r.refused(r.at("plain/bare.git/HEAD")).await;
    assert_eq!(r.refused(r.at("one/base.txt")).await, bare);
    r.open("one");
    r.open("one");
    let shown = r.accepted("one/base.txt", None).await;
    r.check(&shown, "one", "base.txt");
    r.server.shutdown();
}

#[tokio::test]
async fn an_empty_or_relative_folder_opens_nothing() {
    let r = rig().await;
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // git would answer for this repository if it were given such a folder.
    assert_eq!(std::env::current_dir().unwrap(), here);
    assert!(arvine_mux::git::repo_toplevel(Path::new("")).is_some());
    let mut panes = vec![None];
    for folder in ["", ".", "..", "src", "no/such"] {
        let (_, pane) = r.mgr.lock().unwrap().create_workspace("t", folder.into());
        panes.push(Some(pane));
    }
    for pane in panes {
        let resp = r.ask(here.join("Cargo.toml"), None, pane).await;
        assert!(resp.is_err(), "{pane:?}: {resp:?}");
    }
    assert_eq!(r.take(), None);
    r.mgr.lock().unwrap().create_workspace("t", here.clone());
    send_ok(r.ask(here.join("Cargo.toml"), None, None).await, "control");
    assert_eq!(r.take().unwrap().path, "crates/mux/Cargo.toml");
    r.server.shutdown();
}

#[tokio::test]
async fn a_linked_worktree_is_its_own_repository() {
    let r = rig().await;
    git(
        &r.at("one"),
        &["worktree", "add", "-q", "-b", "side", "../wt"],
    );
    r.open("wt");
    let shown = r.accepted("wt/base.txt", None).await;
    r.check(&shown, "wt", "base.txt");
    let outside = r.refused(r.at("one/base.txt")).await;
    assert_eq!(r.refused(r.at("two/base.txt")).await, outside);
    let git_data = r.refused(r.at("wt/.git")).await;
    assert_ne!(git_data, outside);
    r.server.shutdown();
}

#[tokio::test]
async fn the_order_holds_for_every_tab_and_asking_pane() {
    let mut cases = 0;
    for order in [["m0", "m0/m1"], ["m0/m1", "m0"]] {
        let r = rig().await;
        for name in ["m0", "m0/m1", "m0/m1/m2"] {
            repo(&r.at(name));
        }
        write(&r.at("m0/m1/m2/f.txt"));
        // A tab that holds nothing, with an unfocused pane in the innermost repository.
        let (ws, first) = r.open("two");
        let second = {
            let mut mgr = r.mgr.lock().unwrap();
            let second = mgr.split_pane(ws, first, SplitAxis::Vertical).unwrap();
            assert!(mgr.set_pane_cwd(ws, first, r.at("m0/m1/m2")));
            second
        };
        let a = r.open(order[0]);
        let b = r.open(order[1]);
        for (active, holds) in [((ws, second), order[0]), (a, order[0]), (b, order[1])] {
            let asking = [
                (None, holds),
                (Some(9999), holds),
                (Some(first), "m0/m1/m2"),
                (Some(second), holds),
                (Some(a.1), order[0]),
                (Some(b.1), order[1]),
            ];
            for (pane, root) in asking {
                r.focus(active);
                let case = format!("{order:?} active {active:?} pane {pane:?}");
                send_ok(r.ask(r.at("m0/m1/m2/f.txt"), None, pane).await, &case);
                let shown = r.take().unwrap();
                let below = &"m0/m1/m2/f.txt"[root.len() + 1..];
                assert_eq!(shown.path, below, "{case}");
                r.check(&shown, root, below);
                cases += 1;
            }
        }
        r.server.shutdown();
    }
    assert_eq!(cases, 36);
}

#[cfg(windows)]
#[tokio::test]
async fn other_windows_spellings_lead_to_the_same_answer() {
    use std::os::windows::ffi::OsStringExt;

    let r = rig().await;
    r.open("one");
    let plain = r.at("one/base.txt").to_string_lossy().into_owned();
    let spellings = [
        plain.to_uppercase(),
        plain.replace('\\', "/"),
        format!(r"\\?\{plain}"),
        format!("{plain}."),
    ];
    for spelling in &spellings {
        send_ok(r.ask(spelling.into(), None, None).await, spelling);
        r.check(&r.take().unwrap(), "one", "base.txt");
    }

    let git_data = r.refused(r.at("one/.git/config")).await;
    for path in ["one/.git./config", "one/.git::$INDEX_ALLOCATION/config"] {
        assert_eq!(r.refused(r.at(path)).await, git_data, "{path}");
    }

    // A stream name is never handed on as part of the path.
    std::fs::write(r.at("one/base.txt:hidden"), "x").unwrap();
    for path in ["one/base.txt:hidden", "one/base.txt::$DATA"] {
        match r.ask(r.at(path), None, None).await {
            Ok(_) => r.check(&r.take().unwrap(), "one", "base.txt"),
            Err(_) => assert_eq!(r.take(), None),
        }
    }
    for folder in ["one/.git", "one/sub"] {
        std::fs::write(r.at(&format!("{folder}:s")), "x").unwrap();
        r.refused(r.at(&format!("{folder}:s"))).await;
    }
    for device in ["NUL", "CON"] {
        r.refused(r.at("one").join(device)).await;
    }

    // A folder whose name is not UTF-8, reached through a name that is.
    let odd = r
        .at("one")
        .join(std::ffi::OsString::from_wide(&[0x61, 0xD800]));
    write(&odd.join("f.txt"));
    link(&r.at("one/to-odd"), &odd);
    r.refused(r.at("one/to-odd/f.txt")).await;
    r.server.shutdown();
}
