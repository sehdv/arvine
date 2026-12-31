//! Tokens beside non-ASCII letters, together with the other rules: one marker for one hidden
//! stretch, and a second pass that changes nothing.
#![allow(warnings, clippy::all)]

use arvine_feed::{parse_hook, redact, redact_output, to_value};
use std::time::{Duration, Instant};

const BODY: &str = "Zq81xY07wV93uT55rQ29pN41mL63kJ87";
const MARK: &str = "[redacted]";
const LETTERS: &[&str] = &["é", "ß", "я", "中", "٣", "Ω", "５", "İ", "한", "éßя中٣"];

/// Every known shape, built from two halves so that the file holds no token.
fn tokens() -> Vec<String> {
    let mut all: Vec<String> = [
        ("github", "_pat_"),
        ("glp", "at-"),
        ("np", "m_"),
        ("py", "pi-"),
        ("s", "k_"),
        ("S", "G."),
        ("xa", "pp-"),
        ("h", "f_"),
        ("do", "p_v1_"),
        ("ya", "29."),
        ("s", "k_live_"),
        ("s", "k_test_"),
        ("p", "k_live_"),
        ("p", "k_test_"),
        ("r", "k_live_"),
        ("r", "k_test_"),
        ("s", "k-"),
        ("gh", "p_"),
        ("gh", "o_"),
        ("gh", "u_"),
        ("gh", "s_"),
        ("gh", "r_"),
        ("AI", "za"),
        ("xo", "xb-"),
        ("xo", "xa-"),
        ("xo", "xp-"),
        ("xo", "xr-"),
        ("xo", "xs-"),
    ]
    .iter()
    .map(|(a, b)| format!("{a}{b}{BODY}"))
    .collect();
    for p in ["AK", "AS"] {
        all.push(format!("{p}IAABCDEFGHIJ123456"));
    }
    all.push(format!("ey{}{BODY}", "JhbGciOiJIUzI1NiJ9.eyJzdWIiOiIx.sig"));
    assert_eq!(all.len(), 31);
    all
}

fn both(input: &str) -> [String; 2] {
    [redact(input), redact_output(input)]
}

fn check(input: &str, want: &str) {
    for out in both(input) {
        assert_eq!(out, want, "{input:?}");
    }
}

/// Private key blocks: closed, and cut off before the end.
fn keys() -> Vec<String> {
    let mut all = Vec::new();
    for label in ["A", "PRIVATE KEY", "RSA PRIVATE KEY", "OPENSSH PRIVATE KEY"] {
        all.push(format!(
            "-----{} {label}-----\nMIIabc\n-----END {label}-----",
            "BEGIN"
        ));
    }
    all
}

#[test]
fn a_token_after_a_letter_and_the_key_block_after_it_get_one_marker() {
    let token = format!("gh{}{BODY}", "p_");
    let key = &keys()[2];
    check(&format!("é{token}{key} end"), &format!("é{MARK} end"));
}

#[test]
fn one_hidden_stretch_after_any_letter_has_one_marker() {
    let mut cases = 0;
    for token in tokens() {
        for letter in LETTERS {
            for key in keys() {
                for (head, tail) in [("", ""), ("see ", " end"), ("a\n", "\nb"), ("x-", ", z")] {
                    // One stretch without a gap: one marker.
                    check(
                        &format!("{head}{letter}{token}{key}{tail}"),
                        &format!("{head}{letter}{MARK}{tail}"),
                    );
                    // A gap, or no token at all, stays as it is.
                    for gap in [" ", ", ", "\n", "/"] {
                        check(
                            &format!("{head}{letter}{token}{gap}{key}{tail}"),
                            &format!("{head}{letter}{MARK}{gap}{MARK}{tail}"),
                        );
                    }
                    check(
                        &format!("{head}{letter}{key}{tail}"),
                        &format!("{head}{letter}{MARK}{tail}"),
                    );
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 31 * LETTERS.len() * 4 * 4);
}

#[test]
fn a_second_pass_leaves_the_value_behind_a_token_alone() {
    let token = format!("glp{}{BODY}", "at-");
    let text = format!("password: is {token}é = plain");
    let once = redact(&text);
    assert!(!once.contains(&token), "{once:?}");
    assert_eq!(redact(&once), once, "{text:?}");
}

#[test]
fn a_second_pass_changes_nothing_for_any_token_beside_a_letter() {
    let long = "Zq81xY07".repeat(30);
    let mut all = tokens();
    all.extend(tokens().iter().map(|t| format!("{t}{long}")));
    let mut cases = 0;
    for (n, token) in all.iter().enumerate() {
        // The long ones are slow, so they get fewer letters.
        let letters = if n < 31 { LETTERS } else { &LETTERS[..2] };
        for letter in letters {
            for glued in [
                format!("{letter}{token}"),
                format!("{token}{letter}"),
                format!("{letter}{token}{letter}"),
            ] {
                for name in ["password", "api_key", "Cookie_x"] {
                    for (mid, end) in [
                        ("is ", " = plain"),
                        ("a b ", " = \"plain\""),
                        ("T<x> ", " = f(1), z"),
                        ("is ", " , plain"),
                    ] {
                        let text = format!("top line\n{name}: {mid}{glued}{end}\nlast line");
                        for once in both(&text) {
                            assert!(!once.contains(token), "{text:?} -> {once:?}");
                            assert!(once.starts_with("top line\n"), "{text:?} -> {once:?}");
                            assert!(once.ends_with("\nlast line"), "{text:?} -> {once:?}");
                            assert_eq!(redact(&once), once, "{text:?}");
                            assert_eq!(redact_output(&once), once, "{text:?}");
                        }
                        cases += 1;
                    }
                }
                // No secret name: the value is not secret in any pass.
                let shown = format!("note: is {glued} = plain");
                for once in both(&shown) {
                    assert!(once.ends_with(" = plain"), "{shown:?} -> {once:?}");
                    assert_eq!(redact(&once), once, "{shown:?}");
                }
            }
        }
    }
    assert_eq!(cases, 31 * (LETTERS.len() + 2) * 3 * 3 * 4);
}

#[test]
fn keeps_text_without_a_secret_as_it_is() {
    for text in [
        "[redacted][redacted]",
        "é[redacted][redacted]é and [redacted] [redacted]",
        "task-management é risk-assessment-report中",
        "note: naïve = plain, 中文 = 说明",
        "é-----é ----- BEGIN -----",
        "npm_é hf_中 glpat-я sk_ß eyJé AKIA中 xoxb-",
        "\u{feff}é\r\n\tя  中\u{a0}٣",
        "e\u{301} 😀é",
        "",
    ] {
        check(text, text);
    }
}

#[test]
fn keeps_values_of_the_other_rules_hidden_beside_letters() {
    let mut cases = 0;
    for token in tokens() {
        for letter in LETTERS {
            for glued in [
                format!("{letter}{token}"),
                format!("{token}{letter}"),
                format!("{letter}{token}{letter}{token}{letter}"),
            ] {
                for (head, tail) in [
                    ("password=", ""),
                    ("password = \"", "\" x"),
                    ("cookie: a=1; b=", "; c=pa55w0rd"),
                    ("--token ", " x"),
                    ("mysql -p", " x"),
                    ("curl -u me:", " x"),
                    ("https://me:", "@host/x"),
                    ("Authorization: Bearer ", " x"),
                    ("var password string = \"", "\""),
                    ("{\"api_key\":\"", "\"}"),
                ] {
                    let text = format!("{head}{glued}{tail}");
                    for out in both(&text) {
                        assert_eq!(out.matches(MARK).count(), 1, "{text:?} -> {out:?}");
                        assert!(!out.contains(&token), "{text:?} -> {out:?}");
                        assert!(!out.contains(letter), "{text:?} -> {out:?}");
                        assert!(!out.contains("pa55w0rd"), "{text:?} -> {out:?}");
                    }
                    let hook = serde_json::json!({
                        "tool_name": "Bash", "tool_use_id": glued,
                        "tool_input": { "command": text },
                    });
                    let event = parse_hook(&hook.to_string()).expect("an event");
                    assert_eq!(event.call_id, None, "{glued:?}");
                    assert!(!to_value(&event).contains(&token), "{text:?}");
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 31 * LETTERS.len() * 3 * 10);
}

#[test]
fn keeps_mixed_long_words_linear() {
    let npm = format!("np{}{BODY}", "m_");
    let ghp = format!("gh{}{BODY}", "p_");
    for unit in [
        format!("é.{npm}-{ghp}é"),
        format!("key={npm}é "),
        format!("{npm}é:"),
        format!("https://{npm}é@"),
        format!("é{npm}-----{} A-----", "BEGIN"),
        "é.eyJ.中".to_string(),
        "é-sk_-npm_".to_string(),
    ] {
        let input = unit.repeat((1 << 20) / unit.len());
        let start = Instant::now();
        let out = redact(&input);
        let took = start.elapsed();
        assert!(took < Duration::from_secs(20), "{unit:?} took {took:?}");
        assert!(!out.contains(&npm), "{unit:?}");
    }
}
