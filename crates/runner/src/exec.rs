//! Runs external programs directly (no shell) with a timeout and capped output.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Most bytes kept from each of stdout and stderr.
pub const OUTPUT_CAP: usize = 1 << 20;
/// How long pipes may stay open after the child exits (a grandchild can hold them).
const PIPE_GRACE: Duration = Duration::from_millis(150);
const MAX_WORKERS: usize = 8;

/// One program invocation.
#[derive(Debug, Clone)]
pub struct Job {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub timeout: Duration,
}

/// What a finished or killed program left behind.
#[derive(Debug, Default)]
pub struct Output {
    /// Exit code; `None` when timed out or ended by a signal.
    pub code: Option<i32>,
    pub timed_out: bool,
    pub stdout: Captured,
    pub stderr: Captured,
}

#[derive(Debug, Default)]
pub struct Captured {
    pub bytes: Vec<u8>,
    /// Bytes past [`OUTPUT_CAP`] were dropped.
    pub truncated: bool,
}

/// Runs one job to completion or timeout. `Err` means it could not be started or waited on.
///
/// A relative program path is resolved against the job's `cwd`, a bare name on `PATH`.
/// On Windows either may leave out the extension.
pub fn run(job: &Job) -> io::Result<Output> {
    let mut command = hidden(Command::new(program(job)?));
    // Its own group, so a timeout can kill everything it started.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
        .args(&job.args)
        .current_dir(&job.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let (done, eof) = mpsc::channel();
    let stdout = capture(child.stdout.take(), done.clone());
    let stderr = capture(child.stderr.take(), done);

    let status = wait(&mut child, job.timeout)?;

    let deadline = Instant::now() + PIPE_GRACE;
    for _ in 0..2 {
        let left = deadline.saturating_duration_since(Instant::now());
        if eof.recv_timeout(left).is_err() {
            break;
        }
    }
    let take = |buf: Arc<Mutex<Captured>>| {
        std::mem::take(&mut *buf.lock().unwrap_or_else(PoisonError::into_inner))
    };
    Ok(Output {
        code: status.and_then(|s| s.code()),
        timed_out: status.is_none(),
        stdout: take(stdout),
        stderr: take(stderr),
    })
}

fn program(job: &Job) -> io::Result<PathBuf> {
    let program = Path::new(&job.program);
    if program.components().nth(1).is_none() && !job.program.to_string_lossy().contains(['/']) {
        #[cfg(windows)]
        if let Some(found) = on_path(program) {
            return Ok(found);
        }
        Ok(program.to_path_buf())
    } else {
        let path = if program.is_absolute() {
            program.to_path_buf()
        } else {
            std::path::absolute(job.cwd.join(program))?
        };
        #[cfg(windows)]
        if let Some(found) = runnable(&path) {
            return Ok(found);
        }
        Ok(path)
    }
}

/// The first match on `PATH`; std alone only tries `.exe`.
#[cfg(windows)]
fn on_path(name: &Path) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    // Relative entries would search the server's own directory.
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| runnable(&dir.join(name)))
}

/// `plain` if it names an extension and exists, else the first `PATHEXT` extension beside it.
/// An extensionless file is never picked: it is typically a shell script next to a `.cmd`.
#[cfg(windows)]
fn runnable(plain: &Path) -> Option<PathBuf> {
    // Only what CreateProcess can start; PATHEXT also lists scripts it cannot.
    const RUNNABLE: [&str; 4] = [".com", ".exe", ".bat", ".cmd"];
    if plain.extension().is_some() && plain.is_file() {
        return Some(plain.to_path_buf());
    }
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| RUNNABLE.join(";"));
    pathext
        .split(';')
        .map(str::to_ascii_lowercase)
        .filter(|e| RUNNABLE.contains(&e.as_str()))
        .find_map(|extension| {
            let mut file = plain.as_os_str().to_owned();
            file.push(extension);
            Some(PathBuf::from(file)).filter(|f| f.is_file())
        })
}

/// Runs jobs in parallel on at most [`MAX_WORKERS`] threads; results are in input order.
pub fn run_batch(jobs: &[Job]) -> Vec<io::Result<Output>> {
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(job) = jobs.get(i) else { break done };
            done.push((i, run(job)));
        }
    };
    let mut results: Vec<_> = thread::scope(|s| {
        let workers: Vec<_> = (0..jobs.len().min(MAX_WORKERS))
            .map(|_| s.spawn(worker))
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    });
    results.sort_by_key(|(i, _)| *i);
    results.into_iter().map(|(_, result)| result).collect()
}

/// Drains a pipe on its own thread. The thread is never joined: it may stay blocked
/// for as long as an orphaned grandchild holds the pipe.
fn capture(
    pipe: Option<impl Read + Send + 'static>,
    done: mpsc::Sender<()>,
) -> Arc<Mutex<Captured>> {
    let shared = Arc::new(Mutex::new(Captured::default()));
    let buf = shared.clone();
    thread::spawn(move || {
        let mut chunk = [0; 8192];
        if let Some(mut pipe) = pipe {
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut out = buf.lock().unwrap_or_else(PoisonError::into_inner);
                        let keep = n.min(OUTPUT_CAP - out.bytes.len());
                        out.bytes.extend_from_slice(&chunk[..keep]);
                        out.truncated |= keep < n;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        }
        // The receiver is gone if the grace period already ran out.
        let _ = done.send(());
    });
    shared
}

/// `None` means the timeout passed and the child was killed.
fn wait(child: &mut Child, timeout: Duration) -> io::Result<Option<ExitStatus>> {
    let start = Instant::now();
    let mut pause = Duration::from_millis(1);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let left = timeout.saturating_sub(start.elapsed());
        if left.is_zero() {
            break;
        }
        thread::sleep(pause.min(left));
        pause = (pause * 2).min(Duration::from_millis(10));
    }
    // Tree first: once the child is gone its descendants cannot be found by parent id.
    #[cfg(windows)]
    let _ = hidden(Command::new("taskkill"))
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    // The child is not reaped yet, so its id still names its process group.
    #[cfg(unix)]
    let _ = Command::new("kill")
        .args(["-s", "KILL", "--", &format!("-{}", child.id())])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    // Fails only if the child already exited, which the wait below handles.
    let _ = child.kill();
    child.wait()?;
    Ok(None)
}

/// Keeps a console window from flashing up on Windows.
#[cfg_attr(not(windows), allow(unused_mut))]
fn hidden(mut command: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    const LONG: Duration = Duration::from_secs(30);

    /// A job running `script` in the platform shell.
    fn sh(dir: &Path, script: &str) -> Job {
        let (program, flags): (&str, &[&str]) = if cfg!(windows) {
            ("cmd", &["/d", "/c"])
        } else {
            ("sh", &["-c"])
        };
        Job {
            program: program.into(),
            args: flags.iter().chain([&script]).map(Into::into).collect(),
            cwd: dir.to_path_buf(),
            timeout: LONG,
        }
    }

    fn tmp() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    fn ok(job: &Job) -> Output {
        run(job).expect("run")
    }

    fn text(captured: &Captured) -> String {
        String::from_utf8_lossy(&captured.bytes).trim().to_owned()
    }

    #[test]
    fn captures_both_streams_and_the_exit_code_in_cwd() {
        let dir = tmp();
        fs::write(dir.path().join("in.txt"), "from-cwd").expect("write");
        let script = if cfg!(windows) {
            "type in.txt& echo err 1>&2& exit 3"
        } else {
            "cat in.txt; echo err >&2; exit 3"
        };
        let out = ok(&sh(dir.path(), script));
        assert_eq!((out.code, out.timed_out), (Some(3), false));
        assert_eq!(text(&out.stdout), "from-cwd");
        assert_eq!(text(&out.stderr), "err");
        assert!(!out.stdout.truncated && !out.stderr.truncated);
    }

    #[test]
    fn missing_program_is_an_error() {
        let dir = tmp();
        let job = Job {
            program: "arvine-no-such-program".into(),
            ..sh(dir.path(), "")
        };
        assert!(run(&job).is_err());
    }

    #[test]
    fn output_is_capped_per_stream() {
        let dir = tmp();
        fs::write(dir.path().join("big"), vec![b'a'; OUTPUT_CAP + 100_000]).expect("write");
        fs::write(dir.path().join("fits"), vec![b'b'; OUTPUT_CAP]).expect("write");
        let script = if cfg!(windows) {
            "type big& type fits 1>&2"
        } else {
            "cat big; cat fits >&2"
        };
        let out = ok(&sh(dir.path(), script));
        assert_eq!(out.code, Some(0));
        assert_eq!(out.stdout.bytes.len(), OUTPUT_CAP);
        assert!(out.stdout.truncated);
        assert_eq!(out.stderr.bytes.len(), OUTPUT_CAP);
        assert!(!out.stderr.truncated);
    }

    #[test]
    fn orphan_holding_the_pipe_does_not_stall() {
        let dir = tmp();
        let script = if cfg!(windows) {
            "echo hi& start /b ping -n 8 127.0.0.1"
        } else {
            "echo hi; sleep 7 &"
        };
        let start = Instant::now();
        let out = ok(&sh(dir.path(), script));
        assert!(start.elapsed() < Duration::from_secs(4));
        assert_eq!((out.code, out.timed_out), (Some(0), false));
        assert!(text(&out.stdout).starts_with("hi"));
    }

    #[test]
    fn timeout_kills_the_child_and_keeps_early_output() {
        let dir = tmp();
        let script = if cfg!(windows) {
            "echo early& ping -n 30 127.0.0.1 >nul"
        } else {
            "echo early; exec sleep 30"
        };
        let job = Job {
            timeout: Duration::from_millis(500),
            ..sh(dir.path(), script)
        };
        let start = Instant::now();
        let out = ok(&job);
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!((out.code, out.timed_out), (None, true));
        assert_eq!(text(&out.stdout), "early");
    }

    #[cfg(windows)]
    #[test]
    fn timeout_kills_the_grandchildren_too() {
        let dir = tmp();
        let inner = "ping -n 4 127.0.0.1 >nul\r\necho x>survived\r\n";
        fs::write(dir.path().join("inner.bat"), inner).expect("write");
        let job = Job {
            timeout: Duration::from_millis(500),
            ..sh(dir.path(), "cmd /d /c .\\inner.bat")
        };
        assert!(ok(&job).timed_out);
        thread::sleep(Duration::from_secs(5));
        assert!(!dir.path().join("survived").exists());
    }

    #[cfg(windows)]
    #[test]
    fn bare_names_resolve_on_path_through_pathext() {
        let found = |name: &str| {
            let path = on_path(Path::new(name))?;
            Some(path.file_name()?.to_string_lossy().to_ascii_lowercase())
        };
        assert_eq!(found("cmd").as_deref(), Some("cmd.exe"));
        assert_eq!(found("cmd.exe").as_deref(), Some("cmd.exe"));
        assert_eq!(found("arvine-no-such-program"), None);
    }

    #[test]
    fn batch_runs_in_parallel_and_keeps_input_order() {
        let dir = tmp();
        let jobs: Vec<_> = (0..MAX_WORKERS + 3)
            .map(|i| {
                // Earlier jobs sleep longer, so they finish last.
                let script = match (cfg!(windows), i < 3) {
                    (true, true) => format!("ping -n 3 127.0.0.1 >nul& echo {i}"),
                    (false, true) => format!("sleep 2; echo {i}"),
                    (_, false) => format!("echo {i}"),
                };
                sh(dir.path(), &script)
            })
            .collect();
        let start = Instant::now();
        let out: Vec<_> = run_batch(&jobs)
            .into_iter()
            .map(|r| text(&r.expect("run").stdout))
            .collect();
        // Three 2 s jobs back to back would take 6 s.
        assert!(start.elapsed() < Duration::from_secs(5));
        let want: Vec<_> = (0..jobs.len()).map(|i| i.to_string()).collect();
        assert_eq!(out, want);
        assert!(run_batch(&[]).is_empty());
    }
}
