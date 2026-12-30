//! Does a pane run a command, or only an idle shell? Live checks against real shells.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use arvine_pty::busy::Running;
use arvine_pty::{PtyConfig, PtySession};

/// The variable that names the default shell.
const SHELL_VAR: &str = if cfg!(windows) { "COMSPEC" } else { "SHELL" };

/// Spawns and reads of `SHELL_VAR` take this, so no test sees another's changed value.
static ENV: Mutex<()> = Mutex::new(());

fn env() -> MutexGuard<'static, ()> {
    ENV.lock().unwrap_or_else(|e| e.into_inner())
}

fn config(program: Option<&str>, args: &[&str]) -> PtyConfig {
    PtyConfig {
        program: program.map(str::to_string),
        args: args.iter().map(|a| a.to_string()).collect(),
        ..Default::default()
    }
}

fn spawn(program: Option<&str>, args: &[&str]) -> PtySession {
    let config = config(program, args);
    let _env = env();
    PtySession::spawn(config).unwrap()
}

/// Polls with a fresh snapshot each time.
fn wait(secs: u64, done: impl Fn(&Running) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if done(&Running::now()) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    done(&Running::now())
}

fn idle(s: &PtySession, secs: u64) -> bool {
    wait(secs, |r| !s.runs_command(r))
}

fn busy(s: &PtySession, secs: u64) -> bool {
    wait(secs, |r| s.runs_command(r))
}

fn line(s: &PtySession, text: &str) {
    s.write_input(format!("{text}\r").as_bytes()).unwrap();
}

const LONG: &str = if cfg!(windows) {
    "ping -n 30 127.0.0.1"
} else {
    "sleep 30"
};

#[test]
fn default_shell_is_busy_only_while_a_command_runs() {
    let session = spawn(None, &[]);
    let other = spawn(None, &[]);
    assert!(idle(&session, 5), "new shell stays busy");
    assert!(idle(&other, 5), "second shell stays busy");

    for round in 0..2 {
        line(&session, LONG);
        assert!(busy(&session, 5), "round {round}: command not seen");
        let one = Running::now();
        assert!(session.runs_command(&one), "round {round}");
        assert!(!other.runs_command(&one), "round {round}: wrong pane");

        session.write_input(b"\x03").unwrap();
        assert!(idle(&session, 10), "round {round}: still busy after ctrl-c");
    }

    line(&session, "exit");
    assert!(wait(10, |_| session.exit_code().is_some()), "no exit");
    assert!(!session.runs_command(&Running::now()));
}

#[test]
fn a_shell_asked_for_without_arguments_is_idle() {
    #[cfg(windows)]
    let programs = ["cmd".to_string(), "CMD.EXE".to_string(), {
        let _env = env();
        std::env::var(SHELL_VAR).unwrap()
    }];
    #[cfg(not(windows))]
    let programs = ["sh".to_string(), "/bin/sh".to_string()];
    for program in programs {
        let session = spawn(Some(&program), &[]);
        assert!(idle(&session, 5), "{program}");
    }
}

/// A program and its arguments.
type Command<'a> = (&'a str, &'a [&'a str]);

#[test]
fn any_other_program_is_busy_until_it_ends() {
    // A shell with arguments, and a program that is no shell and waits for input.
    #[cfg(windows)]
    let (living, ending): ([Command; 2], Command) = (
        [("cmd.exe", &["/K"]), ("sort", &[])],
        ("cmd.exe", &["/C", "exit"]),
    );
    #[cfg(not(windows))]
    let (living, ending): ([Command; 2], Command) =
        ([("sh", &["-i"]), ("cat", &[])], ("sh", &["-c", "exit"]));

    for (program, args) in living {
        let session = spawn(Some(program), args);
        assert!(!idle(&session, 2), "{program} {args:?} reads idle");
        assert!(session.exit_code().is_none(), "{program} {args:?} ended");
    }

    let session = spawn(Some(ending.0), ending.1);
    assert!(wait(10, |_| session.exit_code().is_some()), "no exit");
    assert!(!session.runs_command(&Running::now()));
}

#[test]
fn only_the_default_shell_counts_whatever_its_name() {
    // A real shell under a name that is on no list.
    let dir = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    let (shell, keep_open) = {
        let shell = dir.path().join("myshell.exe");
        let _env = env();
        std::fs::copy(std::env::var(SHELL_VAR).unwrap(), &shell).unwrap();
        (shell, "/K")
    };
    #[cfg(not(windows))]
    let (shell, keep_open) = {
        let shell = dir.path().join("myshell");
        std::os::unix::fs::symlink("/bin/sh", &shell).unwrap();
        (shell, "-i")
    };
    let shell = shell.to_str().unwrap();

    let asked = spawn(Some(shell), &[]);
    let (default, with_args) = {
        let plain = config(None, &[]);
        let args = config(None, &[keep_open]);
        let _env = env();
        let before = std::env::var_os(SHELL_VAR);
        std::env::set_var(SHELL_VAR, shell);
        let spawned = (PtySession::spawn(plain), PtySession::spawn(args));
        match before {
            Some(value) => std::env::set_var(SHELL_VAR, value),
            None => std::env::remove_var(SHELL_VAR),
        }
        (spawned.0.unwrap(), spawned.1.unwrap())
    };

    assert!(idle(&default, 5), "default shell judged by its name");
    for (session, what) in [(&asked, "asked for"), (&with_args, "with arguments")] {
        assert!(!idle(session, 2), "{what} reads idle");
        assert!(session.exit_code().is_none(), "{what} ended");
    }
}
