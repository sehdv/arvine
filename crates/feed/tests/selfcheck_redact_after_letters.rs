//! A known token written straight after a non-ASCII letter or digit is still a token.
use arvine_feed::{redact, redact_output};
use std::time::{Duration, Instant};

const BODY: &str = "Zq81xY07wV93uT55rQ29pN41mL63kJ87";

/// One token per shape the redactor knows, built here so the file holds none.
fn tokens() -> Vec<String> {
    let plain: &[&[&str]] = &[
        &["github", "_pat_"],
        &["glp", "at-"],
        &["np", "m_"],
        &["py", "pi-"],
        &["s", "k_"],
        &["S", "G."],
        &["xa", "pp-"],
        &["h", "f_"],
        &["do", "p_v1_"],
        &["ya", "29."],
        &["s", "k_live_"],
        &["s", "k_test_"],
        &["p", "k_live_"],
        &["p", "k_test_"],
        &["r", "k_live_"],
        &["r", "k_test_"],
        &["s", "k-"],
        &["gh", "p_"],
        &["gh", "o_"],
        &["gh", "u_"],
        &["gh", "s_"],
        &["gh", "r_"],
        &["AI", "za"],
        &["xo", "xb-"],
        &["xo", "xa-"],
        &["xo", "xp-"],
        &["xo", "xr-"],
        &["xo", "xs-"],
    ];
    let mut all: Vec<String> = plain.iter().map(|p| p.concat() + BODY).collect();
    for p in ["AK", "AS"] {
        all.push([p, "IA", "ABCDEFGHIJ123456"].concat());
    }
    all.push(["ey", "JhbGciOiJIUzI1NiJ9.eyJzdWIiOiIx.sig", BODY].concat());
    all
}

/// Letters and digits outside ASCII, alone and several in a row.
const BEFORE: &[&str] = &["é", "ß", "я", "中", "٣", "Ω", "５", "éßя中٣"];

fn check(input: &str, want: &str) {
    assert_eq!(redact(input), want, "redact({input:?})");
    assert_eq!(redact_output(input), want, "redact_output({input:?})");
}

#[test]
fn a_token_after_a_non_ascii_letter_or_digit_is_hidden() {
    for tok in tokens() {
        for pre in BEFORE {
            // At the start, inside a line, after a line break, after an ASCII letter.
            for head in ["", "see ", "first line\n", "a", "x-"] {
                let lead = format!("{head}{pre}");
                check(&format!("{lead}{tok}"), &format!("{lead}[redacted]"));
                check(
                    &format!("{lead}{tok} done"),
                    &format!("{lead}[redacted] done"),
                );
            }
            check(
                &format!("{pre}{tok} and {pre}{tok}"),
                &format!("{pre}[redacted] and {pre}[redacted]"),
            );
        }
    }
}

#[test]
fn a_token_after_an_ascii_letter_or_digit_is_part_of_a_word() {
    for tok in tokens() {
        for pre in ["a", "Z", "7", "éa", "中7"] {
            let text = format!("see {pre}{tok} done");
            check(&text, &text);
        }
    }
}

#[test]
fn ordinary_words_stay_as_they_are() {
    for text in [
        "task-management-tool",
        "risk-assessment-report",
        "the café-owner's desk-organiser",
        "élan naïveté Straße привет 中文说明 ٣٤٥",
        "crème-brûlée_recipe.v2",
        "Ärger-im-Büro.txt",
        "éxoxo",
        "Señor AIza",
        "naïve sk- prefix",
        "übertask-management-tool",
        "éxdisk-usage-summary",
        concat!("x", "gh", "p_Zq81xY07wV93"),
    ] {
        check(text, text);
    }
}

#[test]
fn many_tokens_shapes_after_non_ascii_letters_stay_linear() {
    let eyj = ["é-", "ey", "J"].concat();
    let sk = ["é-", "s", "k-"].concat();
    let ghp = ["é.", "gh", "p_"].concat();
    let pat = ["中-", "github", "_pat_"].concat();
    for unit in ["é", "é.", &eyj, &sk, &ghp, &pat] {
        let input = unit.repeat((1 << 20) / unit.len());
        let start = Instant::now();
        redact(&input);
        let took = start.elapsed();
        assert!(took < Duration::from_secs(10), "{unit:?} took {took:?}");
    }
}

#[test]
fn every_non_ascii_letter_and_digit_before_a_token_leaves_it_hidden() {
    let tok = ["gh", "p_", BODY].concat();
    let mut seen = 0;
    for pre in ('\u{80}'..=char::MAX).filter(|c| c.is_alphanumeric()) {
        check(&format!("{pre}{tok}"), &format!("{pre}[redacted]"));
        seen += 1;
    }
    assert!(seen > 10_000, "{seen}");
}

#[test]
fn no_character_before_a_token_shows_it_unless_it_is_an_ascii_letter_or_digit() {
    let others = [
        '\u{301}', '\u{200b}', '\u{feff}', '\u{a0}', '—', '«', '😀', '…',
    ];
    for tok in tokens() {
        for pre in (0..128).map(char::from).chain(others) {
            let text = format!("see é{pre}{tok}");
            if pre.is_ascii_alphanumeric() {
                check(&text, &text);
                continue;
            }
            for out in [redact(&text), redact_output(&text)] {
                assert!(!out.contains(&tok), "{text:?} -> {out:?}");
                assert!(out.contains("[redacted]"), "{text:?} -> {out:?}");
                assert_eq!(redact(&out), out, "a second pass changes {text:?}");
            }
        }
    }
}

#[test]
fn glued_tokens_with_a_fixed_prefix_are_all_hidden() {
    let prefixed: &[&[&str]] = &[&["gh", "p_"], &["s", "k-"], &["AI", "za"], &["xo", "xb-"]];
    for first in prefixed {
        for second in tokens() {
            let a = first.concat() + BODY;
            check(&format!("é{a}é{second}"), "é[redacted]");
        }
    }
}

#[test]
fn a_hook_event_never_carries_a_token_written_after_a_non_ascii_letter() {
    for tok in tokens() {
        for pre in BEFORE {
            let text = format!("{pre}{tok}");
            let hook = serde_json::json!({
                "tool_name": text,
                "tool_use_id": text,
                "tool_input": { "command": format!("echo {text}\r\n{text}") },
            });
            let Some(event) = arvine_feed::parse_hook(&hook.to_string()) else {
                panic!("no event for {hook}");
            };
            let out = arvine_feed::to_value(&event);
            assert!(!out.contains(&tok), "{out}");
        }
    }
}
