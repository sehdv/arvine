//! `redact` stays linear and gives the recorded results (the earlier quadratic version's, plus
//! the secrets it missed when whitespace preceded the separator, and typed values). A missing closer
//! hides only the indented block in those newer layouts, and the rest of the text otherwise.

use arvine_feed::redact;
use std::time::{Duration, Instant};

const PIECES: &[&str] = &[
    "key",
    "token",
    "cookie",
    "bearer",
    "basic",
    "=",
    ":",
    " ",
    " ",
    "\"",
    "'",
    "\\",
    "{",
    "[",
    "}",
    "]",
    "&",
    ";",
    "|",
    "&&",
    "\n",
    "n",
    "-u",
    "-p",
    "--token",
    "--user",
    "docker",
    "login",
    "sshpass",
    "mysql",
    "configure",
    "set",
    "://",
    "@",
    "/",
    ".",
    "-",
    "_",
    "a1",
    "ghp_",
    "sk-",
    "sk_live_",
    "github_pat_",
    "eyJ",
    "AKIA",
    "xoxb-",
    "AIza",
    "npm_",
    "0123456789",
    "ABCDEFGHIJ",
    "é",
    "auth",
];

#[test]
fn results_match_the_previous_implementation() {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for _ in 0..40_000 {
        let input: String = (0..next(40)).map(|_| PIECES[next(PIECES.len())]).collect();
        for byte in redact(&input).bytes().chain([0]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
    // Recorded again when a token written before a non-ascii letter started to be hidden.
    assert_eq!(hash, 7_373_678_660_536_057_281);
}

#[test]
fn a_megabyte_is_redacted_in_linear_time() {
    for unit in [
        "word ",
        ".",
        "-",
        "a",
        "a.",
        "-eyJ",
        "-sk-",
        ".ghp_",
        "-github_pat_",
        "key=",
        "key={",
        "key=[ ",
        "cookie:",
        "key=\\\"a",
        "token=a\\b",
        "--token { ",
        "-u { ",
        "bearer{",
        "configure set key { ",
    ] {
        let input = unit.repeat((1 << 20) / unit.len());
        let start = Instant::now();
        redact(&input);
        let took = start.elapsed();
        assert!(took < Duration::from_secs(10), "{unit:?} took {took:?}");
    }
}
