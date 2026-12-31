#![allow(warnings, clippy::all)]
//! Asks Cargo itself which options the workspace's builds pass to rustc: release builds of the
//! runner and its dependencies use thin LTO, one codegen unit and no symbols, panics unwind
//! everywhere, and dev builds get none of it.

use std::path::Path;
use std::process::Command;

/// The crates every build below must compile: the workspace's own and its dependencies.
const LIBS: [&str; 5] = [
    "arvine_runner",
    "regex",
    "regex_automata",
    "memchr",
    "walkdir",
];

/// Runs the Cargo that runs this test on the real workspace, with its own target folder, and
/// returns the rustc command lines it printed.
fn rustc_lines(target: &Path, args: &[&str]) -> Vec<String> {
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(args)
        .args([
            "-p",
            "arvine-runner",
            "--locked",
            "--offline",
            "-v",
            "--color",
            "never",
        ])
        .arg("--target-dir")
        .arg(target);
    // Only the workspace decides, not the shell that started the test.
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_uppercase();
        if name.starts_with("CARGO_PROFILE_") || name.ends_with("RUSTFLAGS") {
            cargo.env_remove(&key);
        }
    }
    let out = cargo.output().expect("cargo starts");
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "cargo {args:?} failed:\n{text}");
    text.lines()
        .filter(|l| l.contains("--crate-name"))
        .map(str::to_string)
        .collect()
}

/// The one command line that compiled `name`.
fn unit<'a>(lines: &'a [String], name: &str) -> &'a str {
    let start = format!("--crate-name {name} ");
    let found: Vec<&String> = lines.iter().filter(|l| l.contains(&start)).collect();
    assert_eq!(found.len(), 1, "{name} is compiled once, in {lines:#?}");
    found[0]
}

/// The values of rustc's `-C name=value`.
fn option<'a>(line: &'a str, name: &str) -> Vec<&'a str> {
    let start = format!("{name}=");
    line.split_whitespace()
        .map(|word| word.trim_matches(|c| c == '\'' || c == '"' || c == '`'))
        .filter_map(|word| word.strip_prefix(start.as_str()))
        .collect()
}

#[test]
fn keeps_release_settings_for_every_crate_and_unwinding_panics() {
    let target = tempfile::tempdir().unwrap();
    let release = rustc_lines(target.path(), &["build", "--release"]);
    for name in LIBS {
        let line = unit(&release, name);
        assert_eq!(option(line, "opt-level"), ["3"], "{name}: {line}");
        assert_eq!(option(line, "codegen-units"), ["1"], "{name}: {line}");
        assert_eq!(option(line, "strip"), ["symbols"], "{name}: {line}");
        // Without a `panic` option rustc unwinds on Windows, macOS and Linux.
        assert_eq!(option(line, "panic"), [""; 0], "{name}: {line}");
        assert_eq!(option(line, "overflow-checks"), [""; 0], "{name}: {line}");
        assert_eq!(option(line, "debug-assertions"), [""; 0], "{name}: {line}");
    }

    // LTO shows only where a program is linked: a test program built as release.
    let linked = rustc_lines(
        target.path(),
        &["test", "--release", "--no-run", "--test", "falsifier"],
    );
    let line = unit(&linked, "falsifier");
    assert_eq!(option(line, "lto"), ["thin"], "{line}");
    assert_eq!(option(line, "codegen-units"), ["1"], "{line}");
    assert_eq!(option(line, "strip"), ["symbols"], "{line}");
}

#[test]
fn keeps_dev_and_test_builds_without_release_settings() {
    let target = tempfile::tempdir().unwrap();
    let dev = rustc_lines(target.path(), &["build"]);
    let test = rustc_lines(target.path(), &["test", "--no-run", "--test", "falsifier"]);
    let mut lines: Vec<(&str, &str)> = LIBS.iter().map(|n| (*n, unit(&dev, n))).collect();
    lines.push(("falsifier", unit(&test, "falsifier")));
    assert_eq!(lines.len(), 6);
    for (name, line) in lines {
        for setting in ["opt-level", "lto", "codegen-units", "strip", "panic"] {
            assert_eq!(option(line, setting), [""; 0], "{name}, {setting}: {line}");
        }
        assert_eq!(option(line, "debuginfo").len(), 1, "{name}: {line}");
    }
}
