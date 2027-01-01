//! What a pane whose program or shell could not be started says about it.

use arvine::gui::start_failure::reason_to_show;
use arvine_pty::{PtyConfig, PtySession};

fn shown(failure: &str) -> String {
    reason_to_show(Some(failure), false).unwrap_or_default()
}

#[test]
fn only_a_failure_without_a_session_is_shown() {
    let why = "could not start claude: not found";
    for (failure, has_session, expected) in [
        (None, false, false),
        (None, true, false),
        (Some(why), true, false),
        (Some(why), false, true),
    ] {
        let got = reason_to_show(failure, has_session);
        assert_eq!(got.is_some(), expected, "{failure:?} {has_session}");
    }
}

#[test]
fn the_program_and_the_error_stay_and_the_repeated_opening_goes() {
    for (failure, expected) in [
        ("could not start claude: not found", "claude: not found"),
        (
            "could not start shell: Zugriff verweigert ü 日本",
            "shell: Zugriff verweigert ü 日本",
        ),
        ("something else broke", "something else broke"),
        ("x: could not start y", "x: could not start y"),
        (
            "could not start a: could not start b",
            "a: could not start b",
        ),
    ] {
        assert_eq!(shown(failure), expected);
    }
}

#[test]
fn secrets_never_show_and_the_words_around_them_stay() {
    let token = ["ghp", "_", &"a1B2".repeat(9)].concat();
    let value = ["hunter", "2xyz"].concat();
    let assigned = ["API_", "KEY=", &value].concat();
    for (secret, text) in [
        (
            &token,
            format!("could not start git: bad token {token} here"),
        ),
        (&value, format!("could not start app: here\n{assigned}")),
        (&token, format!("{token} here")),
        (&token, format!("here {}{token}", "word ".repeat(195))),
        (&token, format!("here {}{token}", "w ".repeat(495))),
    ] {
        let got = shown(&text);
        // Not even the start of a secret that the length limit cuts through.
        assert!(!got.contains(&secret[..6]), "{got}");
        assert!(got.contains("here"), "{got}");
    }
}

#[test]
fn nothing_invisible_or_controlling_gets_through() {
    for c in [
        '\0',
        '\u{7}',
        '\u{8}',
        '\u{1b}',
        '\r',
        '\u{7f}',
        '\u{85}',
        '\u{9b}',
        '\u{ad}',
        '\u{200b}',
        '\u{200f}',
        '\u{2028}',
        '\u{202e}',
        '\u{2066}',
        '\u{feff}',
        '\u{e0041}',
        '\t',
    ] {
        let got = shown(&format!("could not start a: x{c}y"));
        assert!(!got.contains(c), "{c:?} in {got:?}");
        assert!(got.contains('x') && got.contains('y'), "{got:?}");
    }
    let got = shown("could not start a: \u{1b}[31mred\u{1b}]8;;http://x\u{7}");
    assert!(!got.chars().any(char::is_control), "{got:?}");
}

#[test]
fn several_lines_stay_several_lines() {
    assert_eq!(
        shown("could not start a: one\ntwo\r\nthree"),
        "a: one\ntwo\nthree"
    );
}

#[test]
fn a_long_reason_is_cut_and_says_so() {
    for long in [
        "x".repeat(100_000),
        "日".repeat(5_000),
        "line\n".repeat(5_000),
        "\n".repeat(5_000),
        "\u{202e}".repeat(5_000),
    ] {
        let got = shown(&format!("could not start a: {long}"));
        assert!(got.chars().count() <= 1001, "{}", got.chars().count());
        assert!(got.contains('…'));
        // The end stays: the system's reason comes last.
        assert!(shown(&format!("{long}why")).ends_with("why"));
    }
    let short = "y".repeat(500);
    assert_eq!(shown(&short), short);
}

/// What the gui stores when a real start fails.
fn real_failure(program: &str, args: &[String]) -> (String, String) {
    let cfg = PtyConfig {
        program: Some(program.to_string()),
        args: args.to_vec(),
        ..Default::default()
    };
    let error = match PtySession::spawn(cfg) {
        Ok(_) => panic!("{program} started"),
        Err(error) => error.to_string(),
    };
    (format!("could not start {program}: {error}"), error)
}

#[test]
fn a_real_failed_start_says_why_and_keeps_its_secrets() {
    let value = ["Zq9", "kT4mWx7", "Lp2vRn8"].concat();
    let long = "word ".repeat(600);
    let cases: [(&str, Vec<String>); 6] = [
        ("arvine-no-such-program", vec![]),
        ("arvine-no-such-ünïcode-日本", vec![]),
        (
            "arvine-no-such-program",
            vec!["--prompt".into(), long.clone()],
        ),
        ("arvine-no-such-program", vec![format!("--api-key={value}")]),
        (
            "arvine-no-such-program",
            vec!["--token".into(), value.clone()],
        ),
        (
            "arvine-no-such-program",
            vec![["API_", "KEY=", &value].concat(), long],
        ),
    ];
    for (program, args) in &cases {
        let (stored, error) = real_failure(program, args);
        let got = shown(&stored);
        // The reason is at the end of the error.
        let skip = error.chars().count().saturating_sub(30);
        let why: String = error.chars().skip(skip).collect();
        assert!(got.starts_with(program), "{got}");
        assert!(got.contains(why.trim_end()), "{why:?} missing in {got}");
        assert!(!got.contains(&value), "{got}");
        assert!(got.chars().count() <= 1001, "{}", got.chars().count());
    }
}

#[test]
fn a_secret_next_to_any_character_stays_hidden() {
    let body = "a1B2".repeat(9);
    let token = ["ghp", "_", &body].concat();
    let mut cases = 0;
    for edge in [
        " ", "\n", "\r\n", "\t", "\"", "'", "`", "=", ":", "(", "/", "\\", "\0", "\u{1b}",
        "\u{200b}", "\u{202e}", "\u{feff}",
    ] {
        for text in [
            format!("could not start a: x{edge}{token} end"),
            format!("could not start a: x {token}{edge}end"),
            format!("could not start {token}{edge}: end"),
        ] {
            let got = shown(&text);
            assert!(!got.contains(&body[..8]), "{edge:?}: {got:?}");
            cases += 1;
        }
    }
    assert_eq!(cases, 51);
}

#[test]
fn every_length_and_cut_position_is_safe() {
    let body = "a1B2".repeat(9);
    let token = ["ghp", "_", &body].concat();
    for pad in 0..1100 {
        for filler in ["x", "é", "日"] {
            let plain = filler.repeat(pad);
            let got = shown(&plain);
            if pad <= 1000 {
                assert_eq!(got, plain, "{filler} {pad}");
            } else {
                assert_eq!(got.chars().count(), 1001, "{filler} {pad}");
            }
            for text in [
                format!("{plain} {token}"),
                format!("{plain} {token} {}", "y".repeat(1100 - pad)),
            ] {
                let got = shown(&text);
                assert!(!got.contains(&body[..8]), "{filler} {pad}: {got}");
                assert!(got.chars().count() <= 1001, "{filler} {pad}");
            }
        }
    }
}
