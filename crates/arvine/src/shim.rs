//! The `git` and `gh` shims: the arvine binary under another name, first on a pane's `PATH`.
//! It runs the real program, after asking the app about commands that can need a review.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use arvine_mux::ipc::{IpcClient, IpcCommand, IpcResponse};
use arvine_mux::review::{classify, ReviewMode};

/// Set by the app when it runs a command the user approved, so it is not queued again.
/// The app must set it on that one child only; `main` clears it before opening the GUI.
pub const APPROVED_ENV: &str = "ARVINE_SHIM_APPROVED";

const PROGRAMS: [&str; 2] = ["git", "gh"];
/// Marks a shims directory, so one `ARVINE_HOME`'s shim never picks another's as the real program.
const MARKER: &str = ".arvine-shims";
/// Exit code of a held command (`EX_TEMPFAIL`): it has not run, so it must not read as success.
const HELD_EXIT: i32 = 75;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);

/// `git` or `gh` when this process was started under that name.
pub fn program_name(argv0: &Path) -> Option<&'static str> {
    let stem = argv0.file_stem()?.to_str()?;
    PROGRAMS.into_iter().find(|p| stem.eq_ignore_ascii_case(p))
}

/// Puts `exe` into `$ARVINE_HOME/shims` as `git` and `gh`, replacing stale copies.
pub fn install(home: &Path, exe: &Path) -> std::io::Result<()> {
    let shims = home.join("shims");
    std::fs::create_dir_all(&shims)?;
    std::fs::write(shims.join(MARKER), "")?;
    let source = std::fs::metadata(exe)?;
    for name in PROGRAMS {
        let target = shims.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        if let Ok(old) = std::fs::metadata(&target) {
            if old.len() == source.len() && old.modified()? >= source.modified()? {
                continue;
            }
            // A running shim cannot be deleted on Windows, but it can be renamed.
            if std::fs::remove_file(&target).is_err() {
                std::fs::rename(&target, target.with_extension("old"))?;
            }
        }
        if std::fs::hard_link(exe, &target).is_err() {
            std::fs::copy(exe, &target)?;
        }
    }
    Ok(())
}

/// First `name` executable on `path` outside any shims directory.
pub fn find_real(name: &str, path: &std::ffi::OsStr, shims: &Path) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty() && dir != shims && !dir.join(MARKER).exists())
        .map(|dir| dir.join(&file))
        .find(|candidate| is_executable(candidate))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// The worktree a `git worktree add|remove|prune` call changes, as an absolute path when `cwd` is.
pub fn worktree_target(args: &[String], cwd: &Path) -> Option<PathBuf> {
    let mut args = args.iter().map(String::as_str);
    let mut dir = cwd.to_path_buf();
    loop {
        match args.next()? {
            "-C" => dir.push(args.next()?),
            "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env"
            | "--super-prefix" | "--attr-source" => {
                args.next()?;
            }
            "worktree" => break,
            flag if flag.starts_with('-') => {}
            _ => return None,
        }
    }
    match args.next()? {
        "prune" => Some(dir),
        "add" | "remove" => loop {
            match args.next()? {
                "-b" | "-B" | "--reason" => {
                    args.next()?;
                }
                "--" => return args.next().map(|p| dir.join(p)),
                flag if flag.starts_with('-') => {}
                path => return Some(dir.join(path)),
            }
        },
        _ => None,
    }
}

/// Runs one shimmed call and returns its exit code.
pub fn run(home: &Path, name: &str, args: Vec<OsString>) -> i32 {
    match try_run(home, name, args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("arvine: {message}");
            1
        }
    }
}

fn try_run(home: &Path, name: &str, args: Vec<OsString>) -> Result<i32, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let real = find_real(name, &path, &home.join("shims"))
        .ok_or_else(|| format!("no real {name} found on PATH outside the arvine shims"))?;
    let words: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let id = |key| std::env::var(key).ok()?.parse::<u64>().ok();
    let pane = id("ARVINE_WORKSPACE").zip(id("ARVINE_PANE"));
    let cwd = std::env::current_dir().map_err(|e| format!("current directory: {e}"))?;

    if let Some((workspace_id, pane_id)) = pane {
        // Heavy is the widest mode: anything it lets through needs no round trip.
        if std::env::var_os(APPROVED_ENV).is_none()
            && classify(ReviewMode::Heavy, name, &words, &cwd).is_some()
        {
            let command = IpcCommand::Shim {
                workspace_id,
                pane_id,
                cwd: cwd.clone(),
                program: name.to_string(),
                args: words.clone(),
            };
            match ask(home, &command)? {
                None | Some(IpcResponse::PassThrough) => {}
                Some(IpcResponse::ReviewQueued { id }) => {
                    println!(
                        "arvine: Review #{id} queued — user is reviewing in Code Peek. \
                         The command was NOT executed yet."
                    );
                    return Ok(HELD_EXIT);
                }
                Some(other) => return Err(format!("unexpected answer: {other:?}")),
            }
        }
    }

    let changed = pane
        .filter(|_| name == "git")
        .zip(worktree_target(&words, &cwd));
    let mut command = Command::new(&real);
    command.args(&args);
    // On Unix, becoming the real program keeps its signals and exit status exact.
    #[cfg(unix)]
    if changed.is_none() {
        use std::os::unix::process::CommandExt;
        return Err(format!("run {}: {}", real.display(), command.exec()));
    }
    let status = command
        .status()
        .map_err(|e| format!("run {}: {e}", real.display()))?;
    if let Some(((workspace_id, pane_id), path)) = changed.filter(|_| status.success()) {
        let command = IpcCommand::WorktreeChanged {
            workspace_id,
            pane_id,
            path,
        };
        // The git command already succeeded; a missed refresh must not fail it.
        let _ = ask(home, &command);
    }
    Ok(status.code().unwrap_or(1))
}

/// `Ok(None)` when the app is not running.
fn ask(home: &Path, command: &IpcCommand) -> Result<Option<IpcResponse>, String> {
    if !home.join("ipc.json").exists() {
        return Ok(None);
    }
    let client = IpcClient::from_home(home)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    match runtime.block_on(client.send_with_connect_timeout(command, Some(CONNECT_TIMEOUT))) {
        Ok(response) => Ok(Some(response)),
        // Nothing listens: a stale ipc.json left by an app that is gone.
        Err(e) if e.starts_with("connect ipc") => Ok(None),
        Err(e) => Err(e),
    }
}
