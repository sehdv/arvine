//! The edges of the glued shapes: `ghr_` lengths and the Anthropic key kinds. Fake tokens are
//! built from pieces for the secret gate.

use arvine_feed::{parse_hook, redact, redact_output};
use serde_json::json;

/// `n` letters and digits, with digits from the second character on.
fn body(n: usize) -> String {
    "a1B2c3D4e5".chars().cycle().take(n).collect()
}

/// `n` letters with one digit at place `at`.
fn one_digit(n: usize, at: usize) -> String {
    let mut s = "x".repeat(n);
    s.replace_range(at..=at, "5");
    s
}

fn gh(kind: char) -> String {
    format!("gh{kind}{}", "_")
}

fn ant(kind: &str) -> String {
    ["sk-", "ant-", kind, "-"].concat()
}

/// `run` written after `id` is masked from `id` on, followed by `rest`.
fn masked(run: &str, rest: &str) {
    let input = format!("see id{run}{rest}");
    for f in [redact, redact_output] {
        let once = f(&input);
        assert_eq!(once, format!("see id[redacted]{rest}"), "{input}");
        assert_eq!(f(&once), once, "second pass: {input}");
    }
}

fn stays(run: &str) {
    let input = format!("see id{run} b");
    assert_eq!(redact(&input), input);
    assert_eq!(redact_output(&input), input);
}

#[test]
fn a_refresh_token_of_36_or_76_is_masked() {
    for token in [body(36), body(76), one_digit(76, 0), one_digit(76, 75)] {
        for rest in ["", " b", "/x", "\u{3002}"] {
            masked(&format!("{}{token}", gh('r')), rest);
        }
    }
}

#[test]
fn another_length_or_prefix_stays() {
    let prefix = gh('r');
    for n in [35, 37, 75, 77] {
        stays(&format!("{prefix}{}", body(n)));
    }
    stays(&format!("{prefix}{}", "x".repeat(76)));
    for after in ["a", "1", "\u{e9}"] {
        stays(&format!("{prefix}{}{after}", body(76)));
    }
    let others = ["p", "o", "u", "s"].map(|k| format!("gh{k}{}", "_"));
    for other in others.into_iter().chain([["np", "m_"].concat()]) {
        stays(&format!("{other}{}", body(76)));
    }
}

#[test]
fn a_letter_outside_ascii_at_any_place_does_not_stop_the_program() {
    for at in 0..=76 {
        let mut token = body(76);
        token.insert(at, '\u{e9}');
        let once = redact(&format!("id{}{token}", gh('r')));
        assert_eq!(redact(&once), once, "{at}");
    }
}

#[test]
fn only_a_known_kind_with_two_digits_is_masked() {
    for kind in ["api", "admin", "oat", "ort", "sid"] {
        masked(&format!("{}{}", ant(&format!("{kind}03")), body(20)), "");
        stays(&format!("{}{}", ant(&format!("{kind}03")), body(19)));
        for digits in ["", "3", "003"] {
            stays(&format!("{}{}", ant(&format!("{kind}{digits}")), body(40)));
        }
    }
    for kind in ["jdk17", "apis01", "ap01", "xapi01", "API03", "Oat01"] {
        stays(&format!("{}{}", ant(kind), body(40)));
    }
    stays("task-ant-jdk17-linux-x86_64-release");
}

// Below: many combinations, against the agreed rules written a second time.

/// The text is kept, or masked from `id` on with `token` gone, and a second pass changes nothing.
fn judge(input: &str, token: &str, mask: bool) {
    for f in [redact, redact_output] {
        let once = f(input);
        if mask {
            assert!(
                once.starts_with("see id[redacted]"),
                "{input:?} -> {once:?}"
            );
            assert!(!once.contains(token), "{input:?} -> {once:?}");
        } else {
            assert_eq!(once, input, "{input:?}");
        }
        assert_eq!(f(&once), once, "second pass: {input:?}");
    }
}

/// Masked: the letters and digits after the prefix are of a real length, one of them is a digit,
/// and no letter or digit follows.
#[test]
fn every_length_digit_place_and_follower_of_a_gh_or_npm_shape() {
    let followers = [
        "", "a", "1", "\u{e9}", "\u{6f22}", "\u{663}", "_", "-", ".", "/", "=", ":", "\"", "'",
        "\u{3002}", "\r\n", "\t", "_x1",
    ];
    let mut cases = 0;
    let mut hits = 0;
    for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "npm_"] {
        for n in 0..=90 {
            let mut bodies = vec![body(n), "x".repeat(n)];
            bodies.extend(
                [0, 34, 35, 36, 74, 75]
                    .iter()
                    .filter(|&&at| at < n)
                    .map(|&at| one_digit(n, at)),
            );
            for text in bodies {
                for follower in followers {
                    let after = format!("{text}{follower} b");
                    let len = after.bytes().take_while(u8::is_ascii_alphanumeric).count();
                    let real = len == 36 || (prefix == "ghr_" && len == 76);
                    let mask = real
                        && after[..len].bytes().any(|x| x.is_ascii_digit())
                        && !after[len..].starts_with(char::is_alphanumeric);
                    let token = format!("{prefix}{}", &after[..len]);
                    judge(&format!("see id{prefix}{after}"), &token, mask);
                    cases += 1;
                    hits += usize::from(mask);
                }
            }
        }
    }
    assert!(cases > 40_000 && hits > 300, "{cases} {hits}");
}

/// Masked: a known kind, 2 digits, `-`, then 20 body characters.
#[test]
fn every_kind_digit_count_and_body_of_an_anthropic_shape() {
    let kinds = [
        "", "api", "admin", "oat", "ort", "sid", "ap", "apii", "xapi", "Api", "API", "adm",
        "admins", "oa", "oort", "sidx", "jdk", "java", "step", "apiapi", "oatort", "a\u{e9}i",
    ];
    let digits = [
        "",
        "0",
        "00",
        "01",
        "10",
        "17",
        "99",
        "000",
        "123",
        "\u{663}\u{663}",
        "1a",
    ];
    let mut bodies = vec![body(19), body(20), body(21), body(95), "x".repeat(20)];
    bodies.push(format!("_-.{}", body(17)));
    for at in [0, 10, 19, 20] {
        for bad in ["\u{e9}", "\u{6f22}", "/", " ", "=", "+"] {
            let mut text = body(20);
            text.insert_str(at, bad);
            bodies.push(text);
        }
    }
    let mut cases = 0;
    let mut hits = 0;
    for kind in kinds {
        for number in digits {
            for sep in ["-", "_", "", "--"] {
                for text in &bodies {
                    // After "--" the second "-" is already part of the body.
                    let after = format!("{}{text}", sep.strip_prefix('-').unwrap_or(sep));
                    let good = after
                        .bytes()
                        .take_while(|&x| x.is_ascii_alphanumeric() || b"_-.".contains(&x))
                        .count();
                    let mask = ["api", "admin", "oat", "ort", "sid"].contains(&kind)
                        && ["00", "01", "10", "17", "99"].contains(&number)
                        && sep.starts_with('-')
                        && good >= 20;
                    let token = ["sk-", "ant-", kind, number, sep, text].concat();
                    judge(&format!("see id{token} b"), &token, mask);
                    cases += 1;
                    hits += usize::from(mask);
                }
            }
        }
    }
    assert_eq!(cases, 22 * 11 * 4 * 30);
    assert!(hits > 500, "{hits}");
}

/// A word that starts with a prefix is judged as before, whatever its kind or length.
#[test]
fn the_start_of_a_word_is_masked_as_before() {
    let mut all: Vec<String> = ["api03", "jdk17", "zzz", "api003", "xyz"].map(ant).to_vec();
    for n in [8, 35, 37, 75, 77, 90] {
        all.push(format!("{}{}", gh('r'), body(n)));
    }
    for token in all {
        for lead in ["", "a ", "x-", "x_", "x.", "x/", "x=", "a\r\n"] {
            let input = format!("{lead}{token}");
            let once = redact_output(&input);
            assert!(!once.contains(&token), "{input:?} -> {once:?}");
        }
    }
}

#[test]
fn a_long_glued_refresh_token_is_gone_in_every_context() {
    let token = format!("{}{}", gh('r'), body(76));
    let contexts = [
        "{t}",
        "key={t}",
        "key{t}=abc",
        "token: {t}",
        "--token {t}",
        "--password={t} run",
        "bearer {t}",
        "authorization {t}",
        "https://{t}@host/x",
        "https://user:{t}@host",
        "https://host/{t}?a=1",
        "{\"v\":\"{t}\"}",
        "'{t}'",
        "{t}\r\n{t}",
        "{t}|{t};{t}",
        "C:\\dir\\{t}\\file",
    ];
    for lead in ["id", "\u{e9}", "key", "--token"] {
        for context in contexts {
            let input = context.replace("{t}", &format!("{lead}{token}"));
            for f in [redact, redact_output] {
                let once = f(&input);
                assert!(!once.contains(&token), "{input:?} -> {once:?}");
                assert_eq!(f(&once), once, "{input:?}");
            }
            let hook = json!({"tool_name": "Bash", "tool_input": {"command": input}});
            let summary = parse_hook(&hook.to_string()).expect("an event").summary;
            assert!(!summary.contains(&token), "{input:?} -> {summary:?}");
        }
    }
}

/// Huge runs of bare prefixes, and of near misses, stay as they are.
#[test]
fn a_huge_run_of_near_misses_stays() {
    let near = [
        format!("a{}", gh('r')),
        format!("a{}{}_", gh('r'), body(75)),
        format!("a{}/", ant("api03")),
        format!("a{}/", ant("jdk17")),
    ];
    for unit in near {
        let input = format!("id{}", unit.repeat(200_000 / unit.len()));
        assert_eq!(redact_output(&input), input, "{unit:?}");
    }
}
