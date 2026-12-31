//! OSC 9;9 folder reports and short titles for shells that report their program path.

use arvine_mux::osc::{OscEvent, OscParser};

/// Feeds one OSC payload with either terminator, cut in two at every byte and
/// byte by byte; every way must give the same events.
fn feed(payload: &str) -> Vec<OscEvent> {
    let mut all: Option<Vec<OscEvent>> = None;
    for end in ["\x07", "\x1b\\"] {
        let stream = format!("\x1b]{payload}{end}");
        let bytes = stream.as_bytes();
        let mut runs: Vec<Vec<&[u8]>> = (0..=bytes.len())
            .map(|i| vec![&bytes[..i], &bytes[i..]])
            .collect();
        runs.push(bytes.chunks(1).collect());
        for run in runs {
            let mut parser = OscParser::new();
            let got: Vec<OscEvent> = run.iter().flat_map(|c| parser.feed(c)).collect();
            let want = all.get_or_insert_with(|| got.clone());
            assert_eq!(&got, want, "{payload:?} cut as {run:?}");
        }
    }
    all.unwrap_or_default()
}

#[test]
fn osc_9_9_reports_the_folder() {
    for path in [
        r"C:\Users\me",
        r"c:\",
        "D:/work/repo",
        r"C:\Program Files (x86)\a;b",
        "C:\\Users\\Jos\u{e9}\\\u{65e5}",
        "/",
        "/home/me/my repo",
        "C:\\a\"",
    ] {
        let want = vec![OscEvent::Cwd(path.into())];
        assert_eq!(feed(&format!("9;9;{path}")), want, "bare {path:?}");
        if !path.ends_with('"') {
            assert_eq!(feed(&format!("9;9;\"{path}\"")), want, "quoted {path:?}");
        }
    }
}

#[test]
fn osc_9_9_with_an_unusable_folder_gives_nothing() {
    for path in [
        "",
        "\"\"",
        "\"",
        "\"C:\\a",
        "..",
        ".",
        "repo",
        r"sub\dir",
        "C:",
        "C:repo",
        r"\repo",
        r"\\host\share",
        "//host/share",
        r"/\host\share",
        r"\/host/share",
        r"\\?\C:\a",
        "///x",
        " C:\\a",
        "~/x",
        "file:///tmp",
        "C:\\a\tb",
        "C:\\a\nb",
        "C:\\a\rb",
        "C:\\a\0b",
        "C:\\a\u{7f}",
        "C:\\a\u{85}",
        "/a\nb",
    ] {
        assert_eq!(feed(&format!("9;9;{path}")), vec![], "bare {path:?}");
        assert_eq!(feed(&format!("9;9;\"{path}\"")), vec![], "quoted {path:?}");
    }
}

#[test]
fn other_osc_9_bodies_stay_notifications() {
    for body in [
        "9",
        "9 ;C:\\a",
        " 9;C:\\a",
        "99;C:\\a",
        "4;1;50",
        "build done",
        "x;9;C:\\a",
    ] {
        let want = vec![OscEvent::Notification {
            title: None,
            body: body.trim().into(),
        }];
        assert_eq!(feed(&format!("9;{body}")), want, "{body:?}");
    }
}

#[test]
fn parser_recovers_after_a_refused_folder() {
    let mut parser = OscParser::new();
    let got = parser.feed(b"\x1b]9;9;\\\\host\\x\x07\x1b]9;9;/ok\x07");
    assert_eq!(got, vec![OscEvent::Cwd("/ok".into())]);
}

#[test]
fn a_program_path_in_a_title_becomes_the_program_name() {
    for (title, short) in [
        (r"C:\WINDOWS\system32\cmd.exe", "cmd"),
        (r"C:\WINDOWS\system32\cmd.exe - ping x", "cmd - ping x"),
        (
            r"C:\WINDOWS\system32\cmd.exe - ping  C:\b.exe",
            r"cmd - ping  C:\b.exe",
        ),
        (
            r"Administrator: C:\WINDOWS\system32\cmd.exe",
            "Administrator: cmd",
        ),
        (
            r"Administrator: C:\WINDOWS\system32\cmd.exe - ping x",
            "Administrator: cmd - ping x",
        ),
        (r"C:\Program Files\PowerShell\7\pwsh.exe", "pwsh"),
        (r"c:\Tools\My App.EXE", "My App"),
        ("D:/tools/nu.Exe", "nu"),
        (r"\\server\share\a b\tool.exe - run", "tool - run"),
        (r"C:\x - y\a.exe", "a"),
        (r"C:\a.exe.old\b.exe", "b"),
        ("C:\\\u{e9}\\\u{65e5}.exe - \u{e9}", "\u{65e5} - \u{e9}"),
        (r"C:\bin\claude.exe", "claude"),
    ] {
        for code in ["0", "2"] {
            let want = vec![OscEvent::Title(short.into())];
            assert_eq!(feed(&format!("{code};{title}")), want, "{title:?}");
        }
    }
}

#[test]
fn other_titles_stay_unchanged() {
    for title in [
        r"C:\Users\me\repo",
        r"C:\a.exe.txt",
        r"C:\x.exe\y",
        "C:foo.exe",
        r"C:foo\a.exe",
        r".\a.exe",
        r"run C:\a.exe",
        "cmd.exe",
        "/usr/bin/a.exe",
        "//host/share/a.exe",
        r"C:\.exe",
        r"C:\dir\.exe - x",
        r"C:\u - edit C:\a.exe",
        r"C:\a | b.exe",
        r"\\?\C:\a.exe",
        r"Administrator: C:\Users\me",
        "Administrator: ",
        r"Admin: C:\a.exe",
        "C:\\\u{e9}.ex\u{e9}",
        "C:\\\u{65e5}",
        ".exe",
        "claude \u{b7} feat/mux",
    ] {
        let want = vec![OscEvent::Title(title.trim().into())];
        assert_eq!(feed(&format!("0;{title}")), want, "{title:?}");
    }
}

/// Every string of up to five of these pieces.
fn words(pieces: &[&str]) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut last = all.clone();
    for _ in 0..5 {
        last = last
            .iter()
            .flat_map(|w| pieces.iter().map(move |p| format!("{w}{p}")))
            .collect();
        all.extend_from_slice(&last);
    }
    all
}

fn title_of(title: &str) -> Vec<OscEvent> {
    OscParser::new().feed(format!("\x1b]0;{title}\x07").as_bytes())
}

#[test]
fn every_program_path_spelling_is_shortened_once() {
    let mut cases = 0;
    for prefix in ["", "Administrator: "] {
        for root in [r"C:\", "z:/", r"\\srv\share\"] {
            for dirs in ["", r"a\", r"Program Files (x86)\x - y\", "d.exe.d/"] {
                for name in ["cmd", "My Tool", "a.b", "\u{e9}\u{65e5}"] {
                    for ext in [".exe", ".EXE", ".eXe"] {
                        for tail in ["", " - ping x", " - \"q\" | C:\\b.exe", " /k"] {
                            let title = format!("{prefix}{root}{dirs}{name}{ext}{tail}");
                            let want = vec![OscEvent::Title(format!("{prefix}{name}{tail}"))];
                            assert_eq!(title_of(&title), want, "{title:?}");
                            assert_eq!(title_of(&format!("{prefix}{name}{tail}")), want);
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 2 * 3 * 4 * 4 * 3 * 4);
}

#[test]
fn a_path_later_in_a_title_keeps_the_title() {
    for start in [r"C:\Users\me", r"D:\work", r"\\srv\share"] {
        for sep in [" - ", " - edit ", " "] {
            for later in [r"\\s\h\a.exe", r"\bin\a.exe", "/usr/bin/a.exe"] {
                let title = format!("{start}{sep}{later}");
                let want = vec![OscEvent::Title(title.clone())];
                assert_eq!(title_of(&title), want, "{title:?}");
            }
        }
    }
}

#[test]
fn no_title_makes_the_parser_panic_or_grow() {
    let pieces = [".", "exe", "EXE", " ", "\\", "/", ":", "a", "\u{e9}"];
    let tails = words(&pieces);
    assert_eq!(tails.len(), 66_430);
    for root in ["", r"C:\", r"\\", "Administrator: C:/"] {
        for tail in &tails {
            let title = format!("{root}{tail}");
            for event in title_of(&title) {
                let OscEvent::Title(got) = event else {
                    panic!("{title:?} gave {event:?}");
                };
                assert!(got.len() <= title.trim().len(), "{title:?} gave {got:?}");
            }
        }
    }
}

#[test]
fn no_report_gives_a_folder_on_another_machine() {
    let pieces = ["/", "\\", "\"", "C", ":", "a", "?", "\t"];
    let paths = words(&pieces);
    assert_eq!(paths.len(), 37_449);
    let mut folders = 0;
    for path in &paths {
        let stream = format!("\x1b]9;9;{path}\x07");
        for event in OscParser::new().feed(stream.as_bytes()) {
            let OscEvent::Cwd(got) = event else {
                panic!("{path:?} gave {event:?}");
            };
            let sep = |c: char| c == '/' || c == '\\';
            let drive = got.starts_with(|c: char| c.is_ascii_alphabetic())
                && got[1..].starts_with(':')
                && got[2..].starts_with(sep);
            let rooted = got.starts_with('/') && !got[1..].starts_with(sep);
            assert!(drive || rooted, "{path:?} gave {got:?}");
            assert!(!got.contains(char::is_control), "{path:?} gave {got:?}");
            folders += 1;
        }
    }
    assert!(folders > 100, "only {folders} folders");
}
