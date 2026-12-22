//! Arguments passed to a batch-file program (npm CLI shims such as codex.cmd, which
//! `resolve_program` picks on Windows) must reach it as data, never as cmd.exe syntax.
//! Flow prompts, hand-offs and `{{prev}}` output become such arguments.
#![cfg(windows)]

use std::time::{Duration, Instant};

use arvine_pty::{PtyConfig, PtySession};
use tempfile::tempdir;

fn run_shim(arg: &str, marker: &std::path::Path, dir: &std::path::Path, bare: bool) {
    let shim = dir.join("zshim.cmd");
    std::fs::write(&shim, "@echo off\r\necho ARG=%1\r\n").unwrap();
    let program = if bare {
        let path = format!(
            "{};{}",
            dir.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        arvine_pty::resolve_in("zshim", &path, ".COM;.EXE;.BAT;.CMD", &|p| p.exists())
    } else {
        shim.display().to_string()
    };
    let spawned = PtySession::spawn(PtyConfig {
        program: Some(program),
        args: vec![arg.to_string()],
        cwd: dir.to_path_buf(),
        cols: 120,
        rows: 30,
        ..Default::default()
    });
    let s = match spawned {
        Err(e) => {
            // Rejected up front (check_batch_args): the safe outcome.
            assert!(e.to_string().contains("cmd.exe"), "unexpected error: {e}");
            return;
        }
        Ok(s) => s,
    };
    let end = Instant::now() + Duration::from_secs(10);
    while s.exit_code().is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !marker.exists(),
        "argument {arg:?} was executed by cmd.exe and created {}",
        marker.display()
    );
}

#[test]
fn batch_program_args_are_not_shell_syntax() {
    for (i, tmpl) in [
        "a\" & echo x> {m} & \"",
        "a\"&&echo x>{m}&&\"",
        "a\" | echo x> {m} | \"",
        "a\"\r\necho x> {m}",
    ]
    .iter()
    .enumerate()
    {
        for bare in [false, true] {
            let d = tempdir().unwrap();
            let marker = d.path().join(format!("pwned{i}.txt"));
            let arg = tmpl.replace("{m}", &marker.display().to_string());
            run_shim(&arg, &marker, d.path(), bare);
        }
    }
}

#[test]
fn safe_batch_args_still_run() {
    let d = tempdir().unwrap();
    let shim = d.path().join("zshim.cmd");
    std::fs::write(&shim, "@echo off\r\necho ARG=%1\r\n").unwrap();
    let s = PtySession::spawn(PtyConfig {
        program: Some(shim.display().to_string()),
        args: vec!["hello-world".to_string()],
        cwd: d.path().to_path_buf(),
        cols: 120,
        rows: 30,
        ..Default::default()
    })
    .expect("safe arg must spawn");
    let end = Instant::now() + Duration::from_secs(10);
    let mut ok = false;
    while Instant::now() < end {
        if s.exit_code().is_some() && s.snapshot().lines.join("\n").contains("ARG=hello-world") {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(ok, "output: {:?}", s.snapshot().lines);
}
