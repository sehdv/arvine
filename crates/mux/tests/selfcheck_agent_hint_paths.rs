//! Titles that name an agent, and titles that only contain a folder with its name.

use arvine_mux::workspace::{detect_agent_from_hint, AgentKind};

#[test]
fn a_title_names_an_agent_only_as_a_word_or_a_program() {
    let claude = Some(AgentKind::Claude);
    let codex = Some(AgentKind::Codex);
    let agy = Some(AgentKind::Agy);
    let cases = [
        // A word of its own.
        ("claude", claude),
        ("CLAUDE", claude),
        ("* claude - fix tests", claude),
        ("\u{2733} Claude Code", claude),
        ("\u{2733}claude", claude),
        ("claude: fix", claude),
        ("ask claude.", claude),
        ("claude-code", claude),
        ("[codex] review", codex),
        ("(openai-codex)", codex),
        ("\"agy\" chat", agy),
        ("Antigravity - main", agy),
        ("claude.exe", claude),
        ("codex.CMD --full-auto", codex),
        // The first match wins.
        ("codex asks claude", codex),
        // A program at the end of a path.
        (r"C:\tools\claude.exe --resume", claude),
        (r"C:\Users\me\AppData\Roaming\npm\codex.cmd", codex),
        (r"D:\x\agy.PS1", agy),
        (
            r#""C:\Program Files\Claude Code\claude.exe" --resume"#,
            claude,
        ),
        ("/usr/local/bin/codex", codex),
        ("/usr/bin/claude --resume", claude),
        ("bin/agy", agy),
        (r"C:\Tools\Bin\claude", claude),
        ("./node_modules/.bin/codex", codex),
        ("~/tools/antigravity.exe", agy),
        // A folder with the name.
        (r"C:\src\claude\app", None),
        (r"C:\src\claude", None),
        ("~/claude", None),
        ("/home/me/codex", None),
        ("/usr/bin/claude/", None),
        ("/opt/bin/claude/app", None),
        ("feat/codex", None),
        (r"C:\My Projects\claude\app", None),
        (r"C:\src\claude\My App", None),
        ("/home/me/claude stuff/x", None),
        ("/home/me/my agy/notes", None),
        (r"PS C:\work\codex> ", None),
        ("/srv/sbin/claude", None),
        ("https://claude.ai/code", None),
        // Part of a longer word.
        (".claude", None),
        ("claude.md", None),
        ("vim claude.rs", None),
        ("fix-claude-bug", None),
        ("claude_x", None),
        ("me@claude: ~", None),
        ("claudette", None),
        ("--codex", None),
        // Nothing to find.
        ("", None),
        ("pwsh", None),
        ("bash", None),
        (r"/ \ * - :", None),
    ];
    for (title, want) in cases {
        assert_eq!(detect_agent_from_hint(title), want, "title {title:?}");
    }
}

#[test]
fn every_name_in_every_setting() {
    let names = [
        ("claude", AgentKind::Claude),
        ("claude-code", AgentKind::Claude),
        ("codex", AgentKind::Codex),
        ("openai-codex", AgentKind::Codex),
        ("agy", AgentKind::Agy),
        ("antigravity", AgentKind::Agy),
    ];
    // `{}` is where the name goes.
    let counts = [
        "{}",
        "  {}\t",
        "x {}",
        "{} x",
        "[{}]",
        "*{}*",
        "{}:",
        "\"{}\"",
        "\u{2733} {}",
        "\u{2802}{}\u{2026}",
        "({}).",
        "{}.exe",
        "{}.CMD -x",
        "{}.ps1",
        "C:\\t\\{}.exe",
        "/t/{}.cmd",
        "\\\\srv\\s\\{}.ps1",
        "/bin/{}",
        "C:\\x\\Bin\\{}",
        "/a/.bin/{} -v",
        "bin\\{}",
        "\"C:\\Program Files\\a\\{}.exe\"",
        "/usr/bin/{}:",
    ];
    let never = [
        "/{}",
        "~/{}",
        "~\\{}",
        "./{}",
        "C:\\{}",
        "C:\\src\\{}",
        "C:\\src\\{}\\app",
        "/opt/bin/{}/app",
        "/bin/{}/",
        "C:\\x\\{}\\",
        "/sbin/{}",
        "/binx/{}",
        "feat/{}",
        "\\\\srv\\{}\\x",
        "C:\\My Projects\\{}\\app",
        "/a b/{} c/d",
        ".{}",
        "{}.md",
        "{}.exe.bak",
        "x{}",
        "{}x",
        "{}_x",
        "x-{}",
        "{}-",
        "--{}",
        "{}@host",
        "me@{}: ~",
        "{}.exe/x",
    ];
    let mut ran = 0;
    for (name, kind) in names {
        for name in [name.to_string(), name.to_uppercase()] {
            for (settings, want) in [(&counts[..], Some(kind)), (&never[..], None)] {
                for setting in settings {
                    let title = setting.replace("{}", &name);
                    assert_eq!(detect_agent_from_hint(&title), want, "title {title:?}");
                    ran += 1;
                }
            }
        }
    }
    assert_eq!(ran, 12 * (23 + 28));
}

#[test]
fn odd_titles_name_nothing_and_do_not_crash() {
    let long = "a/".repeat(100_000);
    for title in [
        "/",
        r"\\",
        "...",
        ".exe",
        "bin/.cmd",
        "\u{e9}/\u{2733}",
        "\0\u{1b}",
        &long,
    ] {
        assert_eq!(detect_agent_from_hint(title), None, "title {title:?}");
    }
}
