//! A second pass over redacted text changes nothing when a token stood beside a non-ASCII letter,
//! also behind a backslash and behind a value that another rule hides.
#![allow(warnings, clippy::all)]

use arvine_feed::{redact, redact_output};

const BODY: &str = "Zq81xY07wV93uT55rQ29pN41mL63kJ87";
const LETTERS: &[&str] = &["é", "ß", "я", "中", "٣", "Ω", "５", "한", "éßя中٣"];

/// The first pass hides the token and keeps `head` and `tail`; the second one changes nothing.
fn stable(text: &str, token: &str, head: &str, tail: &str) {
    for f in [redact as fn(&str) -> String, redact_output] {
        let once = f(text);
        assert!(!once.contains(token), "token shown: {text:?} -> {once:?}");
        assert!(once.starts_with(head), "{text:?} -> {once:?}");
        assert!(once.ends_with(tail), "{text:?} -> {once:?}");
        assert_eq!(f(&once), once, "second pass changes {text:?}");
    }
}

fn same(text: &str) {
    for f in [redact as fn(&str) -> String, redact_output] {
        assert_eq!(f(text), text);
    }
}

#[test]
fn a_token_behind_a_backslash_and_before_a_letter_is_settled_in_one_pass() {
    let token = format!("np{}{BODY}", "m_");
    stable(&format!("--token \\{token}é"), &token, "--token ", "");
}

#[test]
fn every_token_behind_a_backslash_and_before_a_letter_is_settled_in_one_pass() {
    let mut cases = 0;
    for (a, b) in [("np", "m_"), ("r", "k_live_"), ("r", "k_test_")] {
        let token = format!("{a}{b}{BODY}");
        for letter in LETTERS {
            for name in ["--token ", "--password ", "--api-key ", "Bearer ", "bearer"] {
                for tail in ["", " end", "\nlast line"] {
                    let head = format!("top line\n{name}");
                    let text = format!("{head}\\{token}{letter}{tail}");
                    stable(&text, &token, &head, tail);
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 3 * LETTERS.len() * 5 * 3);
}

#[test]
fn a_value_behind_a_hidden_value_and_a_token_is_settled_in_one_pass() {
    let token = format!("glp{}{BODY}", "at-");
    let text = format!("password: a/b {token}é = plain");
    stable(&text, &token, "password: [redacted] ", "");
}

#[test]
fn every_value_behind_a_hidden_value_and_a_token_is_settled_in_one_pass() {
    let mut cases = 0;
    for (a, b) in [("py", "pi-"), ("xa", "pp-"), ("s", "k-"), ("xo", "xb-")] {
        let token = format!("{a}{b}{BODY}");
        for letter in LETTERS {
            // The letter goes before the token: main shows all of these, so its second pass was stable.
            for word in [
                format!("{letter}{token}"),
                format!("{letter}{token}{letter}"),
            ] {
                for first in ["a/b", "p@ss", "x-y", "$HOME", "50%", "a+b"] {
                    for name in ["password", "api_key"] {
                        let head = format!("top line\n{name}: ");
                        let text = format!("{head}{first} {word} = plain\nlast line");
                        stable(&text, &token, &head, "\nlast line");
                        cases += 1;
                    }
                    // Without a secret name nothing but the token is secret.
                    let head = format!("note: {first} {letter}");
                    let text = format!("note: {first} {word} = plain");
                    stable(&text, &token, &head, " = plain");
                }
            }
        }
    }
    assert_eq!(cases, 4 * LETTERS.len() * 2 * 6 * 2);
}

#[test]
fn keeps_escaped_line_breaks_and_plain_values_readable() {
    // An escaped line break is no value, and what follows it is no secret.
    for text in [
        "Bearer \\next line é",
        "--token \\nnext é line",
        "--token \\r\\nnext 中",
        "see C:\\npm\\é and C:\\rk\\ß",
        "note: a/b é = plain",
        "x = a/b é = plain",
        "é\\n中\\té",
    ] {
        same(text);
    }
}
