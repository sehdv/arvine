//! A known token written straight before a non-ASCII letter or digit is still a token.
use arvine_feed::{redact, redact_output};
use std::time::{Duration, Instant};

const BODY: &str = "Zq81xY07wV93uT55rQ29pN41mL63kJ87";
const LETTERS: &[&str] = &["é", "ß", "я", "中", "٣", "Ω", "５", "éßя中٣"];
const MARK: &str = "[redacted]";

/// Prefixes (in two halves, so the file holds no token) of the shapes whose body must be clean,
/// with the shortest body.
const BODY_SHAPES: &[([&str; 2], usize)] = &[
    (["github", "_pat_"], 20),
    (["glp", "at-"], 16),
    (["np", "m_"], 30),
    (["py", "pi-"], 30),
    (["s", "k_"], 24),
    (["S", "G."], 30),
    (["xa", "pp-"], 10),
    (["h", "f_"], 30),
    (["do", "p_v1_"], 30),
    (["ya", "29."], 30),
    (["s", "k_live_"], 10),
    (["s", "k_test_"], 10),
    (["p", "k_live_"], 10),
    (["p", "k_test_"], 10),
    (["r", "k_live_"], 10),
    (["r", "k_test_"], 10),
];

fn prefix_tokens() -> Vec<String> {
    let mut all: Vec<String> = [
        ["s", "k-"],
        ["gh", "p_"],
        ["gh", "o_"],
        ["gh", "u_"],
        ["gh", "s_"],
        ["gh", "r_"],
        ["AI", "za"],
        ["xo", "xb-"],
        ["xo", "xa-"],
        ["xo", "xp-"],
        ["xo", "xr-"],
        ["xo", "xs-"],
    ]
    .iter()
    .map(|p| p.concat() + BODY)
    .collect();
    for p in ["AK", "AS"] {
        all.push([p, "IA", "ABCDEFGHIJ123456"].concat());
    }
    all.push(["ey", "JhbGciOiJIUzI1NiJ9.eyJzdWIiOiIx.sig", BODY].concat());
    all
}

/// Every token, and whether a letter may follow it inside the hidden range.
fn tokens() -> Vec<(String, bool)> {
    let body = BODY_SHAPES.iter().map(|(p, _)| (p.concat() + BODY, false));
    body.chain(prefix_tokens().into_iter().map(|t| (t, true)))
        .collect()
}

fn check(input: &str, want: &str) {
    assert_eq!(redact(input), want, "redact({input:?})");
    assert_eq!(redact_output(input), want, "redact_output({input:?})");
    assert_eq!(redact(want), want, "a second pass changes {input:?}");
}

/// The tokens joined by `l`, and what must be left of them. `after_letter`: a non-ASCII letter
/// stands before the first one. Right after such a letter the glued rule matches a glpat token (the
/// only one here that it knows), and its match hides the rest of the run.
fn joined(list: &[&(String, bool)], l: &str, end: &str, after_letter: bool) -> (String, String) {
    let text: Vec<&str> = list.iter().map(|t| t.0.as_str()).collect();
    let mut want = String::new();
    for (n, (_, runs_on)) in list.iter().enumerate() {
        want += MARK;
        let glued = (n > 0 || after_letter) && list[n].0.starts_with(&["glp", "at-"].concat());
        if *runs_on || glued {
            return (text.join(l) + end, want);
        }
        want += if n + 1 < list.len() { l } else { end };
    }
    (text.join(l) + end, want)
}

#[test]
fn tokens_beside_non_ascii_letters_are_hidden() {
    let all = tokens();
    for a in &all {
        for l in LETTERS {
            for end in ["", *l] {
                let lists: [&[&(String, bool)]; 3] = [&[a], &[a, a], &[a, a, a]];
                for list in lists {
                    for head in ["", *l] {
                        let (text, want) = joined(list, l, end, !head.is_empty());
                        check(
                            &format!("see {head}{text} done"),
                            &format!("see {head}{want} done"),
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn every_pair_of_joined_tokens_is_hidden() {
    let all = tokens();
    for a in &all {
        for b in &all {
            for l in ["é", "中", "٣"] {
                let (text, want) = joined(&[a, b], l, "", false);
                check(&text, &want);
            }
        }
    }
}

#[test]
fn every_non_ascii_letter_and_digit_ends_a_token() {
    let tok = ["np", "m_", BODY].concat();
    for l in ('\u{80}'..=char::MAX).filter(|c| c.is_alphanumeric()) {
        check(&format!("{tok}{l}"), &format!("{MARK}{l}"));
    }
}

#[test]
fn a_letter_inside_a_token_hides_the_part_that_still_has_the_shape() {
    for (prefix, min) in BODY_SHAPES {
        let prefix = prefix.concat();
        let tok = prefix.clone() + BODY;
        for l in LETTERS {
            for k in 1..tok.len() {
                let (head, rest) = tok.split_at(k);
                let text = format!("{head}{l}{rest}");
                let known = k >= prefix.len() + min
                    && head[prefix.len()..].contains(|c: char| c.is_ascii_digit());
                let want = if known {
                    format!("{MARK}{l}{rest}")
                } else {
                    text.clone()
                };
                check(&text, &want);
            }
        }
    }
}

#[test]
fn prefix_shapes_still_hide_the_letters_after_them() {
    for head in [["s", "k-"], ["gh", "p_"], ["AI", "za"], ["xo", "xb-"]] {
        // Too short without the letters, which count toward the length.
        check(&(head.concat() + "ab" + "é中ßяΩ" + "cdefghijklmnop"), MARK);
    }
}

#[test]
fn a_token_that_another_rule_hides_gets_one_marker() {
    for (tok, _) in tokens() {
        for l in LETTERS {
            check(&format!("token={tok}{l}"), &format!("token={MARK}"));
            check(&format!("--token {tok}{l} x"), &format!("--token {MARK} x"));
        }
    }
    // A token shape after a clean one, and the other rule's value goes on past them.
    for a in body_tokens() {
        for b in prefix_tokens() {
            let both = format!("{a}-{b}é");
            check(&format!("token={both}@x y"), &format!("token={MARK} y"));
            check(&format!("cookie: {both}@x y"), &format!("cookie: {MARK}"));
            check(&format!("see {both} y"), &format!("see {MARK} y"));
        }
    }
}

#[test]
fn what_was_no_token_stays() {
    let glued = ["a", "np", "m_", BODY, "é"].concat();
    for text in [
        "task-management-toolé",
        "risk_assessment_report中",
        "the café-owner's desk-organiser",
        "élan naïveté Straße привет 中文说明 ٣٤٥",
        "npm_é hf_中 glpat-я sk_ß",
        glued.as_str(),
    ] {
        check(text, text);
    }
    check("naïvebearer of news", "naïvebearer of news");
    check("pässword_key=hunter2é", "pässword_key=[redacted]");
}

/// The old token rule, cut down: the code is gone, and the random test must know what it hid.
fn hidden_before(run: &str) -> Option<usize> {
    let shaped = |w: &str| {
        let long = |n: usize| w.chars().count() >= n;
        let has = |list: &[&str]| list.iter().any(|p| w.starts_with(p));
        BODY_SHAPES.iter().any(|(p, min)| {
            w.strip_prefix(p.concat().as_str()).is_some_and(|b| {
                b.len() >= *min && b.is_ascii() && b.contains(|c: char| c.is_ascii_digit())
            })
        }) || (has(&["sk-"]) && long(10))
            || (has(&["ghp_", "gho_", "ghu_", "ghs_", "ghr_"]) && long(12))
            || (has(&["AIza"]) && long(20))
            || (has(&["AKIA", "ASIA"])
                && long(20)
                && w.chars()
                    .take(20)
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
            || (has(&["xoxb-", "xoxa-", "xoxp-", "xoxr-", "xoxs-"]) && long(10))
            || (has(&["eyJ"]) && long(20) && {
                let parts: Vec<&str> = w.split('.').collect();
                parts.len() >= 3 && parts[..3].iter().all(|p| !p.is_empty())
            })
    };
    run.char_indices().map(|(p, _)| p).find(|&p| {
        let (head, w) = run.split_at(p);
        // Directly after a non-ASCII letter a `gh?_` prefix needs 12 letters and digits.
        let short_gh = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"].iter().any(|g| {
            w.strip_prefix(g).is_some_and(|b| {
                !b.as_bytes()
                    .get(..12)
                    .is_some_and(|t| t.iter().all(u8::is_ascii_alphanumeric))
            })
        });
        !head.ends_with(|c: char| c.is_ascii_alphanumeric())
            && !(head.ends_with(char::is_alphanumeric) && short_gh)
            && shaped(w)
    })
}

#[test]
fn nothing_hidden_before_shows_now() {
    let mut pieces: Vec<String> = BODY_SHAPES.iter().map(|(p, _)| p.concat()).collect();
    pieces.extend(prefix_tokens().iter().map(|t| t[..4].to_string()));
    pieces.extend([BODY, &BODY[..12], "ABCDEFGHIJ123456", "abc", "7"].map(String::from));
    pieces.extend([".", "-", "_", " ", "é", "中", "٣"].map(String::from));
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut hidden = 0;
    for _ in 0..100_000 {
        let text: String = (0..next(14))
            .map(|_| pieces[next(pieces.len())].as_str())
            .collect();
        let out = redact(&text);
        assert_eq!(redact(&out), out, "a second pass changes {text:?}");
        let words = text.split(' ').zip(out.split(' '));
        assert_eq!(text.split(' ').count(), out.split(' ').count(), "{text:?}");
        for (word, shown) in words {
            let Some(from) = hidden_before(word) else {
                continue;
            };
            hidden += 1;
            // What is still shown must lie, in order, before the old start.
            let Some(kept) = shown.strip_suffix(MARK) else {
                panic!("{word:?} -> {shown:?}");
            };
            let mut left = &word[..from];
            for part in kept.split(MARK) {
                let Some(at) = left.find(part) else {
                    panic!("{word:?} -> {shown:?}");
                };
                left = &left[at + part.len()..];
            }
        }
    }
    assert!(hidden > 10_000, "{hidden}");
}

/// Tokens with a clean body, built as in `tokens`.
fn body_tokens() -> Vec<String> {
    BODY_SHAPES.iter().map(|(p, _)| p.concat() + BODY).collect()
}

#[test]
fn every_non_ascii_letter_and_digit_joins_and_surrounds_tokens() {
    let all = body_tokens();
    let mut seen = 0;
    for l in ('\u{80}'..=char::MAX).filter(|c| c.is_alphanumeric()) {
        let (a, b) = (&all[seen % all.len()], &all[(seen + 7) % all.len()]);
        let list = [&(a.clone(), false), &(b.clone(), false)];
        let l = l.to_string();
        let (text, want) = joined(&list, &l, &l, true);
        check(&format!("{l}{text}"), &format!("{l}{want}"));
        seen += 1;
    }
    assert!(seen > 10_000, "{seen}");
}

#[test]
fn any_ascii_character_between_a_token_and_a_letter_leaves_it_hidden() {
    let mut cases = 0;
    for tok in body_tokens() {
        for c in (0..128).map(char::from) {
            let out = redact_output(&format!("see {tok}{c}é x"));
            assert!(!out.contains(&tok), "{c:?} -> {out:?}");
            // Part of the body: it goes with the token.
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                assert_eq!(out, format!("see {MARK}é x"), "{c:?}");
            }
            cases += 1;
        }
    }
    assert_eq!(cases, BODY_SHAPES.len() * 128);
}

#[test]
fn punctuation_around_the_joining_letter_stays_outside_the_next_token() {
    let all = body_tokens();
    for a in &all {
        for b in &all {
            for sep in ["", ".", "-", "_"] {
                // Before the letter it is part of the first token, after it of neither.
                check(
                    &format!("{a}{sep}é{sep}{b}"),
                    &format!("{MARK}é{sep}{MARK}"),
                );
            }
        }
    }
}

#[test]
fn mixed_triples_hide_every_token() {
    let all = tokens();
    let n = all.len();
    let mut cases = 0;
    for (i, a) in all.iter().enumerate() {
        for (j, b) in all.iter().enumerate() {
            let list = [a, b, &all[(i * 7 + j * 3 + 1) % n]];
            let (text, want) = joined(&list, "中", "", false);
            check(&text, &want);
            cases += 1;
        }
    }
    assert_eq!(cases, n * n);
}

#[test]
fn a_token_before_a_letter_is_hidden_wherever_it_is_written() {
    for tok in body_tokens() {
        for l in ["é", "٣"] {
            let t = format!("{tok}{l}");
            for (before, after) in [
                ("C:\\Users\\x\\", "\\file"),
                ("line\r\n", "\r\nnext"),
                ("{\"v\":\"", "\"}"),
                ("'", "'"),
                ("https://", "@host/path"),
                ("echo ", " | cat"),
                ("bearer ", ""),
                ("API_KEY=", " x"),
                ("--token=", ""),
                ("-----BEGIN A-----\nx\n-----END A-----", ""),
            ] {
                let text = format!("{before}{t}{after}");
                for out in [redact(&text), redact_output(&text)] {
                    assert!(!out.contains(&tok), "{text:?} -> {out:?}");
                    assert_eq!(redact(&out), out, "a second pass changes {text:?}");
                }
            }
            let hook = serde_json::json!({
                "tool_name": t,
                "tool_use_id": t,
                "tool_input": { "command": format!("echo {t}\r\n{t}") },
            });
            let Some(event) = arvine_feed::parse_hook(&hook.to_string()) else {
                panic!("no event for {hook}");
            };
            let out = arvine_feed::to_value(&event);
            assert!(!out.contains(&tok), "{out}");
        }
    }
}

#[test]
fn long_words_of_joined_pieces_stay_linear() {
    let npm = ["np", "m_", BODY, "é"].concat();
    let npm_short = ["np", "m_é"].concat();
    let sk = ["s", "k_é"].concat();
    let hf = ["h", "f_", BODY, "中-"].concat();
    let both = ["s", "k_live_", BODY, "é.", "gh", "p_é"].concat();
    for unit in ["é", "a中", &npm, &npm_short, &sk, &hf, &both] {
        let input = unit.repeat((1 << 20) / unit.len());
        let start = Instant::now();
        redact(&input);
        let took = start.elapsed();
        assert!(took < Duration::from_secs(10), "{unit:?} took {took:?}");
    }
}
