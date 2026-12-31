#![allow(warnings, clippy::all)]
//! Titles that real programs set while an agent runs still name that agent, and
//! folders with an agent's name still do not.

use arvine_mux::osc::{OscEvent, OscParser};
use arvine_mux::workspace::{detect_agent_from_hint, AgentKind};

/// The way a pane learns its agent: the title escape is parsed, then the title is read.
fn agent(title: &str) -> Option<AgentKind> {
    let events = OscParser::new().feed(format!("\x1b]0;{title}\x07").as_bytes());
    assert_eq!(events.len(), 1, "title {title:?} gave {events:?}");
    match &events[0] {
        OscEvent::Title(got) => detect_agent_from_hint(got),
        other => panic!("title {title:?} gave {other:?}"),
    }
}

/// npm titles its window `npm exec <package>` while npx runs that package.
#[test]
fn npx_title_names_the_agent() {
    assert_eq!(agent("npm exec @openai/codex"), Some(AgentKind::Codex));
    assert_eq!(
        agent("npm exec @anthropic-ai/claude-code"),
        Some(AgentKind::Claude)
    );
}

#[test]
fn agent_packages_count_and_folders_like_them_do_not() {
    let packages = [
        ("@openai/codex", AgentKind::Codex),
        ("@anthropic-ai/claude-code", AgentKind::Claude),
    ];
    let runners = [
        "npm exec ",
        "npx ",
        "npx -y ",
        "bunx ",
        "pnpm dlx ",
        "C:\\WINDOWS\\system32\\cmd.exe - npx  ",
        "Administrator: C:\\WINDOWS\\system32\\cmd.exe - npx -y ",
        "",
    ];
    let versions = ["", "@latest", "@0.50.0", "@1.0.0-beta.2"];
    let tails = ["", " --help", " \"fix the tests\""];
    let mut ran = 0;
    for (package, kind) in packages {
        for runner in runners {
            for version in versions {
                for tail in tails {
                    let title = format!("{runner}{package}{version}{tail}");
                    assert_eq!(agent(&title), Some(kind), "title {title:?}");
                    ran += 1;
                }
            }
        }
    }
    assert_eq!(ran, 2 * 8 * 4 * 3);
    let folders = [
        "C:\\src\\node_modules\\@openai\\codex",
        "/home/me/node_modules/@openai/codex",
        "~/node_modules/@anthropic-ai/claude-code",
        "/x/node_modules/@anthropic-ai/claude-code/dist",
        "@openai/codex/src",
        "feat/codex",
        "npm exec @openai/agents",
        "npx @anthropic-ai/sdk",
        "npx prettier",
        "@",
        "@/",
        "@/@",
        "npx @\u{e9}/\u{65e5}",
    ];
    for title in folders {
        assert_eq!(agent(title), None, "title {title:?}");
    }
}

/// tmux titles the terminal `session:index:window - "title"` when set-titles is on,
/// and names the window after the running program.
#[test]
fn tmux_title_names_the_agent() {
    assert_eq!(agent("main:1:codex - \"host\""), Some(AgentKind::Codex));
}

#[test]
fn tmux_windows_count_and_other_colons_do_not() {
    let names = [
        ("claude", AgentKind::Claude),
        ("claude-code", AgentKind::Claude),
        ("codex", AgentKind::Codex),
        ("openai-codex", AgentKind::Codex),
        ("agy", AgentKind::Agy),
        ("antigravity", AgentKind::Agy),
    ];
    let mut ran = 0;
    for (name, kind) in names {
        for session in ["0", "main", "my-work", "caf\u{e9}"] {
            for index in ["0", "1", "12"] {
                for tail in [" - \"host\"", " - \"host\" (0,!)", " - \"\"", ""] {
                    let title = format!("{session}:{index}:{name}{tail}");
                    assert_eq!(agent(&title), Some(kind), "title {title:?}");
                    ran += 1;
                }
            }
        }
        for title in [
            format!("main:1:bash - \"~/{name}\""),
            format!("main:1:my-{name} - \"host\""),
            format!("main:1:{name}_x - \"host\""),
            format!("me@{name}: ~"),
            format!("me@host:~/{name}"),
            format!("me@host:/srv/{name}/app"),
            format!("https://{name}.ai/code"),
            format!("https://host:80/{name}"),
            format!("C:\\src\\{name}\\app"),
            format!("C:/src/{name}"),
        ] {
            assert_eq!(agent(&title), None, "title {title:?}");
        }
    }
    assert_eq!(ran, 6 * 4 * 3 * 4);
    for title in [":", "::", ":::", "a::", "0:0:", ": :"] {
        assert_eq!(agent(title), None, "title {title:?}");
    }
}
