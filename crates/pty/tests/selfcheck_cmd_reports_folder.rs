//! A cmd pane reports its folder after every command and its prompt looks the same.

use arvine_pty::cmd_prompt;

const REPORTING: &str = r"$E]9;9;$P$E\$P$G";

#[test]
fn only_an_interactive_cmd_without_a_user_prompt_gets_the_reporting_one() {
    let cmds: &[&str] = &[
        "cmd",
        "cmd.exe",
        "CMD.EXE",
        "Cmd",
        r"C:\Windows\system32\cmd.exe",
        r"C:\WINDOWS\System32\cmd.EXE",
        "C:/Windows/system32/cmd.exe",
    ];
    let others: &[&str] = &[
        "",
        "powershell.exe",
        "pwsh",
        "sh",
        "/bin/sh",
        "cmd.cmd",
        "cmd.bat",
        "cmd.com",
        "mycmd.exe",
        "cmd.exe.bak",
        r"C:\cmd\sh.exe",
        r"C:\cmd.exe\node.exe",
    ];
    let unrelated = [
        ("PATH", "x"),
        ("PROMPT_COMMAND", "x"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("MYPROMPT", "x"),
    ];
    for program in cmds {
        assert_eq!(
            cmd_prompt(program, &[], unrelated),
            Some(REPORTING),
            "{program}"
        );
        assert_eq!(cmd_prompt(program, &[], []), Some(REPORTING), "{program}");
        for args in [&["/C", "x"][..], &["/K"], &["/D"], &[""]] {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            assert_eq!(
                cmd_prompt(program, &args, unrelated),
                None,
                "{program} {args:?}"
            );
        }
    }
    for program in others {
        assert_eq!(cmd_prompt(program, &[], unrelated), None, "{program}");
    }
}

#[test]
fn a_prompt_the_user_chose_stays_and_the_default_counts_as_unset() {
    for name in ["PROMPT", "prompt", "Prompt"] {
        for value in ["$P$G", "$p$g", "$P$g"] {
            let got = cmd_prompt("cmd.exe", &[], [(name, value)]);
            assert_eq!(got, Some(REPORTING), "{name}={value}");
        }
        for value in [
            "$G", "$P$G ", " $P$G", "$P$G$G", "$P", "", "mine$G", REPORTING,
        ] {
            let got = cmd_prompt("cmd.exe", &[], [("PATH", "x"), (name, value)]);
            assert_eq!(got, None, "{name}={value:?}");
        }
    }
}

#[cfg(windows)]
mod live {
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    use arvine_mux::osc::OscEvent;
    use arvine_pty::{PtyConfig, PtySession};

    fn spawn(
        program: Option<&str>,
        args: &[&str],
        prompt: Option<(&str, &str)>,
    ) -> (tempfile::TempDir, PtySession) {
        // A runner started from cmd may carry its own PROMPT.
        static CLEAN: std::sync::Once = std::sync::Once::new();
        CLEAN.call_once(|| std::env::remove_var("PROMPT"));
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().join("a b");
        std::fs::create_dir_all(cwd.join("sub")).unwrap();
        let env: BTreeMap<String, String> = prompt
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let session = PtySession::spawn(PtyConfig {
            program: program.map(str::to_string),
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd,
            // Wide enough that no prompt wraps.
            cols: 250,
            env,
            ..Default::default()
        })
        .unwrap();
        (dir, session)
    }

    /// Waits for a screen line ending in `end`, collecting the events seen on the way.
    fn line_ending(s: &PtySession, end: &str, events: &mut Vec<OscEvent>) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let lines = s.snapshot().lines;
            events.extend(s.drain_events());
            if let Some(line) = lines.iter().find(|l| l.trim_end().ends_with(end)) {
                return line.trim_end().to_string();
            }
            assert!(
                Instant::now() < deadline,
                "no line ends in {end:?}: {lines:?}"
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// The folder in an OSC 9;9 report, before or after the parser learns it.
    fn folder(event: &OscEvent) -> Option<&str> {
        match event {
            OscEvent::Cwd(path) => Some(path),
            OscEvent::Notification { body, .. } => body.strip_prefix("9;"),
            OscEvent::Title(_) => None,
        }
    }

    #[test]
    fn cmd_reports_the_new_folder_and_shows_a_plain_prompt() {
        // The default shell, a bare name, and a configured default prompt.
        for (program, prompt) in [
            (None, None),
            (Some("cmd"), None),
            (Some("cmd.exe"), Some(("Prompt", "$p$g"))),
        ] {
            let (_dir, s) = spawn(program, &[], prompt);
            let mut events = Vec::new();
            line_ending(&s, r"a b>", &mut events);
            s.write_input(b"cd sub\r").unwrap();
            let line = line_ending(&s, r"a b\sub>", &mut events);
            assert_eq!(line.chars().nth(1), Some(':'), "stray text: {line:?}");
            assert!(!line.contains("]9;9") && !line.contains("$E"), "{line:?}");
            let deadline = Instant::now() + Duration::from_secs(10);
            while !events
                .iter()
                .any(|e| folder(e).is_some_and(|p| p.ends_with(r"a b\sub")))
            {
                assert!(Instant::now() < deadline, "{program:?}: {events:?}");
                std::thread::sleep(Duration::from_millis(30));
                events.extend(s.drain_events());
            }
        }
    }

    #[test]
    fn folder_names_with_cmd_and_non_ascii_characters_arrive_whole() {
        let (dir, s) = spawn(Some("cmd.exe"), &[], None);
        let mut events = Vec::new();
        line_ending(&s, r"a b>", &mut events);
        for name in [
            "x (1) [2]",
            "a&b",
            "c^d",
            "semi;colon",
            "g$P$G",
            "héllo 日本",
        ] {
            let path = dir.path().join(name);
            std::fs::create_dir(&path).unwrap();
            let cd = format!("cd /d \"{}\"\r", path.display());
            s.write_input(cd.as_bytes()).unwrap();
            let end = format!("\\{name}");
            let deadline = Instant::now() + Duration::from_secs(20);
            while !events
                .iter()
                .any(|e| folder(e).is_some_and(|p| p.ends_with(&end)))
            {
                assert!(Instant::now() < deadline, "{name}: {events:?}");
                std::thread::sleep(Duration::from_millis(30));
                events.extend(s.drain_events());
            }
        }
    }

    #[test]
    fn a_configured_prompt_is_shown_and_reports_nothing() {
        let (_dir, s) = spawn(Some("cmd.exe"), &[], Some(("PROMPT", "mine$G")));
        let mut events = Vec::new();
        line_ending(&s, "mine>", &mut events);
        s.write_input(b"cd sub\r").unwrap();
        s.write_input(b"echo done\r").unwrap();
        line_ending(&s, "done", &mut events);
        assert!(events.iter().all(|e| folder(e).is_none()), "{events:?}");
    }

    #[test]
    fn cmd_with_arguments_keeps_its_prompt_variable() {
        let (_dir, s) = spawn(Some("cmd.exe"), &["/C", "set PROMPT & echo done"], None);
        line_ending(&s, "done", &mut Vec::new());
        let screen = s.snapshot().lines.join("\n");
        assert!(screen.contains("PROMPT=$P$G"), "{screen}");
        assert!(!screen.contains("]9;9"), "{screen}");
    }
}
