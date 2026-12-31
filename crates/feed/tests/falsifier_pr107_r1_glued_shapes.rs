#![allow(warnings, clippy::all)]
//! Real tokens written straight after a letter or digit are masked, and ordinary names that only
//! look a little like one stay readable. Fake tokens are built from pieces for the secret gate.

use arvine_feed::{parse_hook, redact, redact_output};
use serde_json::json;

const LEADS: [&str; 6] = ["id", "Z", "7", "x\u{e9}", "\u{6f22}", "see my-id.v2"];

/// `n` characters of `set`, spread by a small generator, with a digit put at `at`.
fn mixed(set: &str, n: usize, seed: usize, at: usize) -> String {
    let set: Vec<char> = set.chars().collect();
    let mut state = seed as u64 + 1;
    let mut out = String::new();
    for i in 0..n {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let x = set[(state >> 33) as usize % set.len()];
        out.push(if i == at { '4' } else { x });
    }
    out
}

const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
const URL_SAFE: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-";

fn feed(input: &str) -> String {
    let hook = json!({"tool_name": "Bash", "tool_input": {"command": input}});
    parse_hook(&hook.to_string()).expect("an event").summary
}

/// `input` becomes `want` in every public function that masks text, and stays so.
fn check(input: &str, want: &str) {
    for (name, f) in [
        ("redact", redact as fn(&str) -> String),
        ("redact_output", redact_output),
    ] {
        let once = f(input);
        assert_eq!(once, want, "{name}: {input:?}");
        assert_eq!(f(&once), want, "{name}, second pass: {input:?}");
    }
    assert!(want.len() <= 200, "too long for a feed summary: {want:?}");
    let line = want.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(feed(input), line, "feed summary: {input:?}");
}

fn refresh_prefix() -> String {
    ["gh", "r_"].concat()
}

/// The refresh token GitHub prints in its own documentation (authorizing-oauth-apps.md): 76
/// letters and digits after the prefix.
fn documented_refresh_token() -> String {
    [
        refresh_prefix().as_str(),
        "1B4a2e77838347a7E420",
        "ce178F2E7c6912E16924",
        "6c34E1ccbF66C46812d1",
        "6D5B1A9Dc86A1498",
    ]
    .concat()
}

fn anthropic(kind: &str) -> String {
    ["sk-", "ant-", kind, "-"].concat()
}

#[test]
fn a_glued_github_refresh_token_is_masked() {
    let token = documented_refresh_token();
    assert_eq!(token.len(), 80);
    check(&format!("id{token}"), "id[redacted]");
}

#[test]
fn every_glued_github_refresh_token_is_masked_and_similar_names_stay() {
    // The same prefix inside names that are no token.
    let mut names = 0;
    for lead in LEADS {
        for body in [
            "",
            "x",
            "2024",
            "count_2024",
            "report_for_2024_and_every_other_year_that_has_one_or_more_open_entries_in_it",
            "a-b-c-2024",
        ] {
            let name = format!("{lead}{}{body}", refresh_prefix());
            check(&name, &name);
            names += 1;
        }
    }
    assert_eq!(names, 6 * 6);

    // A letter outside ASCII at every place must not stop the program.
    for at in 0..=76 {
        let body = mixed(LETTERS, 76, at, 3);
        let broken = format!("id{}{}\u{e9}{}", refresh_prefix(), &body[..at], &body[at..]);
        let once = redact(&broken);
        assert!(once.starts_with("id"), "{broken:?} -> {once:?}");
        assert_eq!(redact(&once), once, "{broken:?}");
    }

    let mut cases = 0;
    for at in 0..76 {
        let token = format!("{}{}", refresh_prefix(), mixed(LETTERS, 76, at, at));
        for lead in LEADS {
            for (rest, shown) in [
                ("", ""),
                (" b", " b"),
                ("\nnext", "\nnext"),
                ("/x", "/x"),
                (".x", ""),
                ("-x", ""),
            ] {
                check(
                    &format!("{lead}{token}{rest}"),
                    &format!("{lead}[redacted]{shown}"),
                );
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 76 * 6 * 6);
}

/// The newer installation token, `ghs_APPID_JWT`: its secret part is the JWT.
#[test]
fn keeps_the_secret_of_a_glued_installation_token_hidden() {
    let parts = [
        ["ey", "J", &mixed(LETTERS, 33, 1, 5)].concat(),
        mixed(LETTERS, 120, 2, 9),
        mixed(LETTERS, 86, 3, 40),
    ];
    let token = format!("{}{}_{}", ["gh", "s_"].concat(), 1234567, parts.join("."));
    for lead in LEADS {
        let input = format!("{lead}{token} b");
        for out in [redact(&input), redact_output(&input), feed(&input)] {
            for part in &parts {
                assert!(!out.contains(part.as_str()), "{lead:?} -> {out:?}");
            }
            assert!(out.starts_with(lead) && out.ends_with(" b"), "{out:?}");
        }
    }
}

#[test]
fn a_build_name_with_ant_and_a_jdk_version_stays_readable() {
    let name = "git checkout task-ant-jdk17-linux-x86_64-release";
    check(name, name);
}

#[test]
fn ordinary_ant_names_stay_and_anthropic_keys_are_masked() {
    let mut keys = 0;
    for kind in [
        "api03", "api04", "admin01", "oat01", "ort01", "sid01", "sid02",
    ] {
        for seed in 0..20 {
            let body = mixed(URL_SAFE, 93, seed, seed);
            let token = format!("{}{body}{}", anthropic(kind), "AA");
            for lead in LEADS {
                check(&format!("{lead}{token} b"), &format!("{lead}[redacted] b"));
                keys += 1;
            }
        }
    }
    assert_eq!(keys, 7 * 20 * 6);

    let mut names = 0;
    for word in ["task", "risk", "disk", "desk", "mask", "kiosk", "Task"] {
        for part in [
            "jdk17", "jdk21", "java11", "java17", "ivy25", "step01", "part02", "gcc13", "phase03",
            "week42", "test10",
        ] {
            for rest in [
                "compile-all-modules-again",
                "upgrade-the-build-scripts",
                "linux-x86_64-release.log",
                "linux-x86_64-Release-notes.md",
                "remove_unused_targets_2024",
            ] {
                for context in [
                    "{}",
                    "git checkout feat/{}",
                    "logs/{}/out.txt",
                    "see ({}), ok",
                ] {
                    let text = context.replace("{}", &format!("{word}-ant-{part}-{rest}"));
                    check(&text, &text);
                    names += 1;
                }
            }
        }
    }
    assert_eq!(names, 7 * 11 * 5 * 4);
}
