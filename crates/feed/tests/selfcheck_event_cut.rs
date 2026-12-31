//! A feed event never shows part of a word that the 8192-byte input limit cut through, and never
//! shows more than the start of what the same limit would show without that rule. One exception:
//! a redacted text with no whitespace to cut back to is hidden whole.

use arvine_feed::{parse_hook, redact, FeedEvent};
use serde_json::json;

const LIMIT: usize = 8 * 1024;

fn event(tool: &str, command: &str) -> FeedEvent {
    let hook = json!({"tool_name": tool, "tool_input": {"command": command}});
    parse_hook(&hook.to_string()).expect("an event")
}

fn summary(command: &str) -> String {
    event("Bash", command).summary
}

/// `start`, then `fill` up to the byte where `rest` has to begin.
fn padded(start: &str, fill: char, until: usize, rest: &str) -> String {
    let pad = String::from(fill).repeat(until - start.len());
    format!("{start}{pad}{rest}")
}

fn body() -> String {
    "A1b2".repeat(9)
}

/// A word and how it looks when the whole of it is inside the limit.
type Word = (String, String);

fn words() -> Vec<Word> {
    let ghp = format!("idgh{}{}", "p_", body());
    let npm = format!("idnp{}{}", "m_", body());
    let plain = "hunter2-horse-battery".to_string();
    let wide = "ab\u{e9}\u{6f22}\u{1f600}cd".to_string();
    vec![
        (ghp, "id[redacted]".to_string()),
        (npm, "id[redacted]".to_string()),
        (plain.clone(), plain),
        (wide.clone(), wide),
    ]
}

#[test]
fn a_word_cut_at_any_byte_is_left_out() {
    for (word, whole) in words() {
        for fill in [' ', '\n', '\t'] {
            // `kept` bytes of the word are inside the limit.
            for kept in 0..=word.len() {
                let rest = format!("{word} tail");
                let got = summary(&padded("ls ", fill, LIMIT - kept, &rest));
                let want = if kept == word.len() {
                    format!("ls {whole}")
                } else {
                    "ls".to_string()
                };
                assert_eq!(got, want, "{word:?}, fill {fill:?}, kept {kept}");
            }
        }
    }
}

#[test]
fn a_token_alone_after_whitespace_leaves_an_empty_summary() {
    let word = format!("idgh{}{}", "p_", body());
    for kept in 1..word.len() {
        let got = summary(&padded("", ' ', LIMIT - kept, &word));
        assert_eq!(got, "", "kept {kept}");
    }
}

#[test]
fn the_tool_name_follows_the_same_rule() {
    for (word, _) in words() {
        for kept in 1..word.len() {
            let tool = padded("Bash", ' ', LIMIT - kept, &word);
            assert_eq!(event(&tool, "ls").tool, "Bash", "{word:?}, kept {kept}");
        }
    }
}

#[test]
fn text_within_the_limit_or_cut_between_words_is_unchanged() {
    let at = |until, rest: &str| padded("ls ", ' ', until, rest);
    let long = "a".repeat(9000);
    let shown = "a".repeat(200);
    let mut cases = vec![
        (at(LIMIT - 6, "abcdef"), "ls abcdef".to_string()),
        (at(LIMIT - 7, "abcdef"), "ls abcdef".to_string()),
        (long.clone(), shown),
        (format!("x {long}"), "x".to_string()),
        (format!(" {long}"), String::new()),
        (format!("\n{long}"), String::new()),
    ];
    for space in [' ', '\n', '\u{a0}', '\u{2028}'] {
        // The limit falls right before and right after the whitespace.
        let rest = format!("abc{space}def");
        let before = at(LIMIT - 3, &rest);
        let after = at(LIMIT - 3 - space.len_utf8(), &rest);
        cases.push((before, "ls abc".to_string()));
        cases.push((after, "ls abc".to_string()));
    }
    for (command, want) in cases {
        let end = &command[command.len() - 12..];
        assert_eq!(summary(&command), want, "{} bytes, {end:?}", command.len());
    }
}

/// The part of `raw` that is inside the input limit.
fn head_of(raw: &str) -> &str {
    let mut end = raw.len().min(LIMIT);
    while !raw.is_char_boundary(end) {
        end -= 1;
    }
    &raw[..end]
}

/// What the limit, redaction and line folding give with no word left out.
fn without_the_rule(raw: &str) -> String {
    let line = redact(head_of(raw))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut end = line.len().min(200);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line[..end].to_string()
}

/// `got` is the start of what shows without the rule. The one exception: the limit cut inside a
/// word, redaction changed a text that is left with no whitespace, and then only the mark shows.
fn check_against_old(command: &str, got: &str, case: &str) {
    let head = head_of(command);
    let hidden = redact(head);
    let inside = !head.ends_with(char::is_whitespace)
        && command[head.len()..].starts_with(|c: char| !c.is_whitespace());
    let changed = hidden != head || hidden.contains("[redacted]");
    if inside && changed && !hidden.contains(char::is_whitespace) {
        assert_eq!(got, "[redacted]", "{case}");
    } else {
        let old = without_the_rule(command);
        assert!(old.starts_with(got), "{case}: {got:?} {old:?}");
    }
}

#[test]
fn a_redacted_text_with_no_whitespace_is_hidden_whole_when_a_word_was_cut() {
    let ghp = format!("idgh{}{}", "p_", body());
    let npm = format!("idnp{}{}", "m_", body());
    // Redaction shrinks these far enough to show the cut end.
    for word in [&ghp, &npm] {
        let long = format!("token={};{word}", "a".repeat(LIMIT - 48));
        for extra in 1..word.len() {
            let start = &long[..long.len() - word.len()];
            let pad = "a".repeat(LIMIT - start.len() - extra);
            let command = format!("{}{pad};{word}", &start[..start.len() - 1]);
            assert_eq!(summary(&command), "[redacted]", "{word} {extra}");
        }
        // The only whitespace is inside a hidden value.
        let rest = format!("x\";{word}");
        for kept in 1..rest.len() {
            let command = padded("token=\"", ' ', LIMIT - kept, &rest);
            assert_eq!(summary(&command), "[redacted]", "{word} {kept}");
        }
    }
    // The mark was already in the text, and a short field.
    let marked = format!("[redacted];{}", "a".repeat(9000));
    assert_eq!(summary(&marked), "[redacted]");
    let tool = format!("token={}", "a".repeat(9000));
    assert_eq!(event(&tool, "ls").tool, "[redacted]");
}

#[test]
fn a_very_long_word_with_nothing_to_hide_keeps_its_start() {
    for letter in ["a", "\u{e9}", "\u{6f22}"] {
        let word = letter.repeat(9000);
        let shown = letter.repeat(200 / letter.len());
        assert_eq!(summary(&word), shown, "{letter}");
    }
}

#[test]
fn a_summary_is_always_the_start_of_the_one_without_the_rule() {
    let token = format!("gh{}{}", "p_", body());
    let texts = [
        "export X=hunter2".to_string(),
        format!("run token={token} now"),
        format!("curl -H 'Authorization: Bearer {token}' https://u:{token}@h.test/x"),
        "password: \"two words\" then more".to_string(),
        "-----BEGIN KEY----- abc def".to_string(),
        format!("\u{e9}\u{6f22} {}", "w ".repeat(150)),
    ];
    let tails = [
        "more words here",
        "cat ~/.codex/auth.json;more",
        "a .credentials.json b",
    ];
    for start in &texts {
        for tail in tails {
            for kept in 0..=tail.len() {
                let command = padded(start, ' ', LIMIT - kept, tail);
                let case = format!("{start:?} {tail:?} {kept}");
                check_against_old(&command, &summary(&command), &case);
            }
        }
    }
}

#[test]
fn a_file_name_in_the_cut_word_still_blanks_the_text() {
    for name in ["auth.json", ".credentials.json"] {
        let rest = format!("cat ~/.codex/{name};more");
        let command = padded("export X=hunter2", ' ', LIMIT + 2 - rest.len(), &rest);
        assert_eq!(summary(&command), "[redacted]", "{name}");
    }
}

/// Every character Rust calls whitespace.
fn spaces() -> Vec<char> {
    let all = (0..=0x10_ffff).filter_map(char::from_u32);
    all.filter(|c| c.is_whitespace()).collect()
}

#[test]
fn every_kind_of_whitespace_separates_words_at_every_cut() {
    // U+200B and U+FEFF look like space but are part of a word.
    let word = "\u{3a9}\u{200b}\u{3a9}\u{feff}\u{3a9}";
    let mut run = 0;
    for space in spaces() {
        let rest = format!("{space}{word}{space}tail");
        let first = space.len_utf8() + word.len();
        for kept in 0..=rest.len() {
            let got = summary(&padded("ls", ' ', LIMIT - kept, &rest));
            let want = if kept == rest.len() {
                format!("ls {word} tail")
            } else if kept >= first {
                format!("ls {word}")
            } else {
                "ls".to_string()
            };
            assert_eq!(got, want, "{space:?}, kept {kept}");
            run += 1;
        }
    }
    assert!(run > 25 * 20, "{run}");
}

#[test]
fn no_shape_of_cut_word_shows_and_cuts_between_words_change_nothing() {
    let key = format!("-----{} KEY-----", "BEGIN");
    let starts = [
        "ls".to_string(),
        "export X=hunter2 ;".to_string(),
        "run password='one two' then".to_string(),
        "password=\"open quote".to_string(),
        "Authorization: Bearer".to_string(),
        "curl https://u:pw@h.test -u a:b".to_string(),
        "mysql --password".to_string(),
        "token:".to_string(),
        key,
        "def f(token: str = load(".to_string(),
        "echo \\n\\t caf\u{e9}".to_string(),
    ];
    // \u{3a9} stands only in the cut word.
    let words = [
        "\u{3a9}\u{3a9}\u{3a9}",
        "https://u:\u{3a9}\u{3a9}@h.test/x",
        "password=\"\u{3a9}\u{3a9}",
        "'\u{3a9}';\u{3a9}",
        "\u{3a9}\\n\u{3a9}",
        "\u{3a9}\"}]\u{3a9}",
        "--token=\u{3a9}\u{3a9}",
    ];
    let mut run = 0;
    for start in &starts {
        for word in words {
            for gap in [" ", "\r\n"] {
                let rest = format!("{gap}{word} z");
                for kept in gap.len()..=rest.len() {
                    let command = padded(start, ' ', LIMIT - kept, &rest);
                    let got = summary(&command);
                    let old = without_the_rule(&command);
                    let case = format!("{start:?} {word:?} {gap:?} {kept}: {got:?} {old:?}");
                    let inside = kept > gap.len() && kept < gap.len() + word.len();
                    if inside {
                        check_against_old(&command, &got, &case);
                        assert!(!got.contains('\u{3a9}'), "{case}");
                    } else {
                        assert_eq!(got, old, "{case}");
                    }
                    run += 1;
                }
            }
        }
    }
    assert!(run > 11 * 7 * 2 * 6, "{run}");
}

#[test]
fn other_payload_shapes_follow_the_same_rule() {
    let word = format!("idgh{}{}", "p_", body());
    // Args with no known key are joined with one space each.
    let mut parts = vec!["ls".to_string()];
    parts.extend(std::iter::repeat_n(" ".repeat(199), 40));
    parts.push(" ".repeat(99));
    let used: usize = parts.iter().map(|p| p.len() + 1).sum();
    for kept in 1..word.len() {
        let mut args = parts.clone();
        args.push(padded("", ' ', LIMIT - used - kept, &word));
        for hook in [
            json!({"tool_name": "Bash", "tool_input": args}),
            json!({"toolCall": {"name": "Bash", "args": args}}),
        ] {
            let got = parse_hook(&hook.to_string()).expect("an event").summary;
            assert_eq!(got, "ls", "kept {kept}");
        }
    }
}

#[test]
fn a_huge_command_keeps_its_start() {
    for unit in ["word ", "a b\r\n", "\u{6f22} ", "password=x ", "\u{2028}"] {
        let command = format!("ls {}", unit.repeat((4 << 20) / unit.len()));
        let got = summary(&command);
        assert!(got.starts_with("ls"), "{unit:?}: {got:?}");
        check_against_old(&command, &got, unit);
    }
}
