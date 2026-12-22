//! The batch-argument guard must apply to every program spelling that ends up
//! launching a .bat/.cmd file, not only the ones `resolve_program` rewrites:
//! a full path without extension, and a bare name found through the pane's own PATH.
#![cfg(windows)]

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use arvine_pty::{PtyConfig, PtySession};
use tempfile::tempdir;

fn assert_not_executed(program: String, env: BTreeMap<String, String>, dir: &std::path::Path) {
    let marker = dir.join("pwned.txt");
    let arg = format!("a\" & echo x> {} & \"", marker.display());
    let spawned = PtySession::spawn(PtyConfig {
        program: Some(program.clone()),
        args: vec![arg],
        cwd: dir.to_path_buf(),
        cols: 120,
        rows: 30,
        env,
        ..Default::default()
    });
    if let Ok(s) = spawned {
        let end = Instant::now() + Duration::from_secs(10);
        while s.exit_code().is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    assert!(
        !marker.exists(),
        "program {program:?} ran a batch file and cmd.exe executed the argument"
    );
}

#[test]
fn full_path_without_extension_is_guarded() {
    let d = tempdir().unwrap();
    std::fs::write(d.path().join("zshim2.cmd"), "@echo off\r\necho ARG=%1\r\n").unwrap();
    let program = d.path().join("zshim2").display().to_string();
    assert_not_executed(program, BTreeMap::new(), d.path());
}

#[test]
fn bare_name_on_pane_env_path_is_guarded() {
    let d = tempdir().unwrap();
    std::fs::write(d.path().join("zshim3.cmd"), "@echo off\r\necho ARG=%1\r\n").unwrap();
    let mut env = BTreeMap::new();
    env.insert(
        "PATH".to_string(),
        format!(
            "{};{}",
            d.path().display(),
            std::env::var("PATH").unwrap_or_default()
        ),
    );
    assert_not_executed("zshim3".to_string(), env, d.path());
}
