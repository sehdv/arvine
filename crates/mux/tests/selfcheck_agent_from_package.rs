//! Agents named by an npm package or by a tmux title.

use arvine_mux::workspace::{detect_agent_from_hint, AgentKind};

#[test]
fn packages_and_tmux_names_count_only_in_their_exact_form() {
    let claude = Some(AgentKind::Claude);
    let codex = Some(AgentKind::Codex);
    let agy = Some(AgentKind::Agy);
    let cases = [
        ("@openai/codex@^1", codex),
        ("@OpenAI/Codex@LATEST", codex),
        ("(@anthropic-ai/claude-code)", claude),
        ("\"@openai/codex\":", codex),
        ("run @anthropic-ai/claude-code.", claude),
        ("a:0:CODEX*", codex),
        ("a:1:codex.exe", codex),
        ("[a:1:agy]", agy),
        ("openai/codex", None),
        ("x/@openai/codex", None),
        (r"@openai\codex", None),
        ("@openai/codex/", None),
        ("@openai/codex@1/dist", None),
        (r"@openai/codex@1\dist", None),
        ("@openai/codex-x", None),
        ("@anthropic-ai/codex", None),
        ("@openai/claude-code", None),
        ("a:x:codex", None),
        ("a::codex", None),
        (":1:codex", None),
        ("1:codex", None),
        ("a:1:2:codex", None),
        ("a:1:~/codex", None),
        ("a:1:my-codex", None),
        // The first match wins.
        ("a:1:agy @openai/codex", agy),
        ("@openai/codex a:1:agy", codex),
    ];
    for (title, want) in cases {
        assert_eq!(detect_agent_from_hint(title), want, "title {title:?}");
    }
}

const NAMES: [(&str, AgentKind); 6] = [
    ("claude", AgentKind::Claude),
    ("claude-code", AgentKind::Claude),
    ("codex", AgentKind::Codex),
    ("openai-codex", AgentKind::Codex),
    ("agy", AgentKind::Agy),
    ("antigravity", AgentKind::Agy),
];

fn check(title: &str, want: Option<AgentKind>) -> usize {
    assert_eq!(detect_agent_from_hint(title), want, "title {title:?}");
    1
}

#[test]
fn packages_in_every_setting() {
    let packages = [
        ("@openai/codex", AgentKind::Codex),
        ("@anthropic-ai/claude-code", AgentKind::Claude),
    ];
    let versions = ["", "@latest", "@0.50.0", "@1.0.0-beta.2", "@^1", "@~1.2"];
    let leads = ["", "(", "[", "\"", "'", "<", "*", "\u{2733}"];
    let trails = ["", ")", "]", "\"", "'", ">", ":", ".", ",", "\u{2026}", "@"];
    let others = [
        "x{}", "@{}", ".{}", "x/{}", "./{}", "/{}", "C:\\{}", "npm:{}", "x={}", "{}/", "{}\\",
        "{}/src", "{}\\src",
    ];
    // Behind a version these would be part of it.
    let longer = ["{}x", "{}-x", "{}_x", "{}=1"];
    let mut ran = 0;
    for (package, kind) in packages {
        for other in longer {
            ran += check(&other.replace("{}", package), None);
        }
        for version in versions {
            let word = format!("{package}{version}");
            for name in [word.clone(), word.to_uppercase()] {
                for lead in leads {
                    for trail in trails {
                        ran += check(&format!("npx {lead}{name}{trail} -y"), Some(kind));
                    }
                }
            }
            for other in others {
                ran += check(&other.replace("{}", &word), None);
            }
        }
    }
    assert_eq!(ran, 2 * (4 + 6 * (2 * 8 * 11 + 13)));
}

#[test]
fn a_mention_still_names_the_agent() {
    let mut ran = 0;
    for (name, kind) in NAMES {
        for lead in ["@", "@@", "(@", "@(", "\"@", "@\""] {
            ran += check(&format!("ask {lead}{name}"), Some(kind));
        }
        for other in ["@/{}", "@~/{}", "@.{}", "@x/{}", "@{}@host", "@--{}"] {
            ran += check(&other.replace("{}", name), None);
        }
    }
    assert_eq!(ran, 6 * 12);
}

#[test]
fn a_tmux_name_is_read_like_a_word_of_its_own() {
    let counts = [
        "{}",
        "({})",
        "[{}]",
        "\"{}\"",
        "*{}*",
        "\u{2733}{}",
        "@{}",
        "{}.exe",
        "/bin/{}",
    ];
    let others = [
        ".{}", "--{}", "x{}", "{}x", "~/{}", "/{}", "@/{}", "{}.md", "x:{}",
    ];
    let mut ran = 0;
    for (name, kind) in NAMES {
        for lead in ["", "(", "["] {
            for session in ["0", "my-work", "caf\u{e9}", "me@host"] {
                for index in ["0", "12", "999999999999999999999999"] {
                    for (forms, want) in [(counts, Some(kind)), (others, None)] {
                        for form in forms {
                            let word = form.replace("{}", name);
                            ran += check(&format!("{lead}{session}:{index}:{word}"), want);
                        }
                    }
                }
            }
        }
        for index in ["", "x", "1a", "-1", "+1", "1.0", "\u{661}"] {
            ran += check(&format!("a:{index}:{name}"), None);
        }
    }
    assert_eq!(ran, 6 * (3 * 4 * 3 * 18 + 7));
}

#[test]
fn no_title_crashes() {
    let pieces = [
        "@",
        ":",
        "/",
        "\\",
        ".",
        " ",
        "1",
        "\u{e9}",
        "openai/codex",
        "anthropic-ai/claude-code",
    ];
    let mut ran = 0;
    for a in pieces {
        for b in pieces {
            for c in pieces {
                for d in pieces {
                    detect_agent_from_hint(&[a, b, c, d].concat());
                    ran += 1;
                }
            }
        }
    }
    assert_eq!(ran, 10_000);
    for long in ["a:1:", "@openai/codex@", "@", ":"] {
        detect_agent_from_hint(&long.repeat(100_000));
    }
}
