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
            // A glpat token with this body is a shape no word has, so it is hidden even here.
            if tok.starts_with(&["glp", "at-"].concat()) {
                check(&text, &format!("see {pre}[redacted] done"));
                continue;
            }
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
                // A glued glpat token is hidden, any other one is part of the word.
                if tok.starts_with(&["glp", "at-"].concat()) {
                    check(&text, &format!("see é{pre}[redacted]"));
                    continue;
                }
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

/// One token per shape that is hidden even right after an ASCII letter.
fn glued_tokens() -> Vec<String> {
    vec![
        ["gh", "p_", BODY, "wV93"].concat(),
        ["np", "m_", BODY, "wV93"].concat(),
        [
            "github",
            "_pat_",
            "Zq81xY07wV93uT55rQ29pN_",
            &"a1".repeat(30)[..59],
        ]
        .concat(),
        ["glp", "at-", BODY].concat(),
        // The only digit is past the first 20 characters of the body.
        ["glp", "at-", "abcdefghijklmnopqrstuvwx7"].concat(),
        ["s", "k-ant-", "api03-", BODY].concat(),
    ]
}

#[test]
fn a_glued_token_is_hidden_in_a_word_with_a_non_ascii_letter() {
    for tok in glued_tokens() {
        for (head, tail) in [
            ("é", ""),
            ("é", "é"),
            ("é.task-é", "٣"),
            ("中", "-more"),
            ("see é", "ß done"),
        ] {
            let text = format!("{head}{tok}{tail}");
            for out in [redact(&text), redact_output(&text)] {
                assert!(!out.contains(&tok), "{text:?} -> {out:?}");
                assert!(out.starts_with(&format!("{head}[redacted]")), "{out:?}");
                assert_eq!(redact(&out), out, "a second pass changes {text:?}");
            }
        }
    }
    for text in [
        "task-list-2024é",
        "étask-management and xtask-list-2024中",
        "xsk_é-disk-usage-summary",
    ] {
        check(text, text);
    }
}

#[test]
fn right_after_an_ascii_letter_the_glued_rule_alone_decides() {
    let [gh, npm, pat, glpat, late, ant] = <[String; 6]>::try_from(glued_tokens()).unwrap();
    for tail in ["é", "中-more"] {
        // An exact length shape with a letter stuck to it, and a digit found too late.
        for tok in [&gh, &npm, &late] {
            let text = format!("x{tok}{tail}");
            check(&text, &text);
        }
        // The others hide the rest of the run.
        for tok in [&pat, &glpat, &ant] {
            check(&format!("x{tok}{tail}"), "x[redacted]");
        }
    }
}

#[test]
fn a_gh_prefix_after_a_non_ascii_letter_needs_a_body() {
    for kind in ["p", "o", "u", "s", "r"] {
        let prefix = format!("gh{kind}_");
        for name in [
            "count_2024",
            "abcdefghij1",
            "abcdefghij1_klm",
            "report_for_2024",
        ] {
            let text = format!("é{prefix}{name}");
            check(&text, &text);
            // At a word start the prefix and length are enough.
            if name.len() >= 8 {
                check(&format!("é {prefix}{name}"), "é [redacted]");
            }
        }
        check(&format!("é{prefix}abcdefghij12"), "é[redacted]");
    }
}

#[test]
fn a_hidden_token_in_a_type_hides_the_value_on_the_first_pass() {
    let glpat = ["glp", "at-", BODY].concat();
    let sk = ["s", "k-", BODY].concat();
    let long = ["np", "m_", &BODY.repeat(8)].concat();
    let many = format!("{glpat} ").repeat(12);
    for head in [
        format!("is {glpat}"),
        format!("is {sk}é"),
        format!("is é{long}"),
        format!("is x{glpat}é"),
        many,
    ] {
        let text = format!("password: {head} = plain\nlast line");
        for out in [redact(&text), redact_output(&text)] {
            assert!(!out.contains("plain"), "{text:?} -> {out:?}");
            assert!(out.ends_with("\nlast line"), "{out:?}");
            assert_eq!(redact(&out), out, "a second pass changes {text:?}");
        }
        // Without a secret name the value is not secret.
        let shown = format!("note: {head} = plain");
        assert!(redact(&shown).ends_with(" = plain"), "{shown:?}");
    }
}
