//! `arvine pane key`: the bytes of each key word, the refused words, the parser and one run
//! against a real IPC server.
//!
//! Plain keys are written from the xterm control sequence table. Keys with a modifier are what
//! the window sends, which is not always what xterm sends.

use std::sync::{Arc, Mutex};

use arvine::cli::{parse_args, run_ipc_command, Command};
use arvine_mux::ipc::IpcServer;
use arvine_mux::pane_io::{PaneIo, PaneTail};
use arvine_mux::workspace::{PaneId, SplitAxis, WorkspaceManager};

fn parse(words: &[&str]) -> Result<Command, String> {
    let args: Vec<String> = ["pane", "key"]
        .iter()
        .chain(words)
        .map(|w| w.to_string())
        .collect();
    parse_args(&args)
}

/// What `pane key 4 <keys>` would send.
fn sent(keys: &[&str]) -> String {
    match parse(&[&["4"], keys].concat()) {
        Ok(Command::PaneKey(k)) => {
            assert_eq!((k.workspace_id, k.pane_id), (None, 4), "{keys:?}");
            k.text
        }
        other => panic!("{keys:?}: {other:?}"),
    }
}

fn usage() -> String {
    parse_args(&["bogus".to_string()]).unwrap_err()
}

#[test]
fn every_key_word_has_its_bytes() {
    for (word, bytes) in [
        ("enter", "\r"),
        ("esc", "\x1b"),
        ("escape", "\x1b"),
        ("tab", "\t"),
        ("space", " "),
        ("backspace", "\x7f"),
        ("delete", "\x1b[3~"),
        ("up", "\x1b[A"),
        ("down", "\x1b[B"),
        ("right", "\x1b[C"),
        ("left", "\x1b[D"),
        ("home", "\x1b[H"),
        ("end", "\x1b[F"),
        ("pageup", "\x1b[5~"),
        ("pagedown", "\x1b[6~"),
        // Names and modifiers in any case.
        ("ENTER", "\r"),
        ("Esc", "\x1b"),
        ("PageDown", "\x1b[6~"),
        ("CTRL+c", "\x03"),
        ("Shift+TAB", "\x1b[Z"),
        // A single character keeps its case.
        ("a", "a"),
        ("A", "A"),
        ("1", "1"),
        ("+", "+"),
        ("-", "-"),
        (" ", " "),
        ("é", "é"),
        ("É", "É"),
        ("日", "日"),
        // Ctrl.
        ("ctrl+a", "\x01"),
        ("ctrl+c", "\x03"),
        ("ctrl+C", "\x03"),
        ("ctrl+z", "\x1a"),
        ("ctrl+[", "\x1b"),
        ("ctrl+\\", "\x1c"),
        ("ctrl+]", "\x1d"),
        ("ctrl+^", "\x1e"),
        ("ctrl+shift+^", "\x1e"),
        ("ctrl+_", "\x1f"),
        ("ctrl+-", "\x1f"),
        ("ctrl+@", "\x00"),
        ("ctrl+2", "\x00"),
        ("ctrl+shift+space", "\x00"),
        ("ctrl+up", "\x1b[A"),
        // Shift.
        ("shift+a", "A"),
        ("shift+A", "A"),
        ("shift+é", "É"),
        ("shift+enter", "\x1b[13;2u"),
        ("shift+space", " "),
        ("shift+up", "\x1b[A"),
        // Alt.
        ("alt+b", "\x1bb"),
        ("alt+B", "\x1bB"),
        ("alt+shift+b", "\x1bB"),
        ("shift+alt+b", "\x1bB"),
        ("alt++", "\x1b+"),
        ("alt+1", "\x1b1"),
        ("alt+backspace", "\x1b\x7f"),
        ("alt+space", " "),
        ("alt+enter", "\r"),
        // Modifiers in any order.
        ("ctrl+alt+enter", "\r"),
        ("alt+ctrl+enter", "\r"),
        ("alt+shift+pageup", "\x1b[5~"),
    ] {
        assert_eq!(sent(&[word]), bytes, "{word:?}");
    }
}

#[test]
fn keys_are_joined_in_order() {
    assert_eq!(
        sent(&["esc", "g", "g", "up", "ctrl+c", "enter", "-"]),
        "\x1bgg\x1b[A\x03\r-"
    );
    // After the pane every word is a key.
    assert_eq!(sent(&["4", "2"]), "42");
}

#[test]
fn a_bad_word_is_a_usage_error_naming_it() {
    let mut bad: Vec<String> = [
        "foo",
        "f1",
        "insert",
        "shift+insert",
        "ab",
        "entr",
        "ctrl+",
        "alt+",
        "+c",
        "c+ctrl",
        "ctrl+ctrl+c",
        "shift+alt+shift+b",
        "meta+a",
        "ctrl-c",
        "^C",
        "\x1b",
        "\r",
        "\x1b[A",
        "--enter",
        "--workspace",
        // No bytes.
        "ctrl++",
        "ctrl+1",
        "ctrl+é",
        "ctrl+alt+c",
        "ctrl+shift+a",
        // The leader key of the window.
        "ctrl+space",
        "CTRL+Space",
        // With shift these are another character, which depends on the keyboard.
        "shift+1",
        "shift+-",
        "shift++",
        "shift+^",
        "shift+ß",
        "shift+日",
        "alt+shift+1",
        // Shortcuts of the window.
        "shift+pageup",
        "shift+pagedown",
        "ctrl+shift+C",
        "shift+ctrl+v",
    ]
    .map(str::to_string)
    .to_vec();
    bad.extend("ndewgrbpsztcy".chars().map(|c| format!("ctrl+shift+{c}")));
    let usage = usage();
    for word in &bad {
        // Also after a good key.
        let err = parse(&["4", "a", word]).unwrap_err();
        assert!(err.replace(&usage, "").contains(word), "{word:?}: {err}");
        assert!(err.contains(&usage), "{word:?}: {err}");
    }
    assert!(parse(&["4", ""]).is_err());
}

#[test]
fn pane_key_parses_its_workspace_and_pane() {
    for words in [
        &["--workspace", "2", "4", "a"][..],
        &["--workspace", "2", "4", "a", "ctrl+c"][..],
    ] {
        match parse(words) {
            Ok(Command::PaneKey(k)) => assert_eq!((k.workspace_id, k.pane_id), (Some(2), 4)),
            other => panic!("{words:?}: {other:?}"),
        }
    }
    for words in [
        &[][..],
        &["4"],
        &["a"],
        &["x", "a"],
        &["-1", "a"],
        &["--workspace"],
        &["--workspace", "2"],
        &["--workspace", "2", "4"],
        &["--workspace", "x", "4", "a"],
        &["--workspace", "1", "--workspace", "1", "4", "a"],
        &["4", "--workspace", "2", "a"],
        &["--enter", "4", "a"],
    ] {
        assert!(parse(words).is_err(), "{words:?}");
    }
}

#[test]
fn pane_key_is_named_and_leaves_pane_send_alone() {
    assert!(usage().contains("arvine pane key"));
    assert!(include_str!("../../../README.md").contains("arvine pane key"));
    let send = ["pane", "send", "4", "ctrl+c", "--enter"].map(str::to_string);
    assert!(matches!(
        parse_args(&send),
        Ok(Command::PaneSend { pane_id: 4, enter: true, text, .. }) if text == "ctrl+c"
    ));
}

/// Records what is typed into a pane; pane 2 has ended.
struct FakeIo(Arc<Mutex<Vec<(PaneId, String, bool)>>>);

impl PaneIo for FakeIo {
    fn send(&self, pane: PaneId, text: &str, enter: bool) -> Result<(), String> {
        if pane == 2 {
            return Err("the program has ended".to_string());
        }
        self.0.lock().unwrap().push((pane, text.to_string(), enter));
        Ok(())
    }

    fn tail(&self, _pane: PaneId, _max_lines: usize) -> Result<PaneTail, String> {
        Err("not used".to_string())
    }
}

#[tokio::test]
async fn the_pane_gets_all_keys_in_one_message_or_nothing() {
    let home = tempfile::tempdir().unwrap();
    let mut mgr = WorkspaceManager::new();
    let (ws, first) = mgr.create_workspace("one", home.path().to_path_buf());
    let ended = mgr.split_pane(ws, first, SplitAxis::Horizontal).unwrap();
    assert_eq!((first, ended), (1, 2));
    let sent = Arc::new(Mutex::new(Vec::new()));
    let _server = IpcServer::start_with_io(
        home.path(),
        Arc::new(Mutex::new(mgr)),
        Arc::new(FakeIo(sent.clone())),
    )
    .await
    .unwrap();
    let ask = |words: String| {
        let home = home.path().to_path_buf();
        async move {
            let args: Vec<String> = words.split(' ').map(str::to_string).collect();
            run_ipc_command(&home, &parse_args(&args)?).await
        }
    };

    let out = ask("pane key 1 esc ctrl+c A up enter".to_string()).await;
    assert_eq!(out, Ok("sent to pane 1".to_string()));
    let want = vec![(1, "\x1b\x03A\x1b[A\r".to_string(), false)];
    assert_eq!(*sent.lock().unwrap(), want);

    assert!(ask("pane key 1 a b nope".to_string()).await.is_err());
    let long = " a".repeat(16385);
    assert!(ask(format!("pane key 1{long}")).await.is_err());
    // A pane that is gone or has ended: the same error as `pane send`.
    for target in ["99", "2", "--workspace 99 1"] {
        let key = ask(format!("pane key {target} a")).await.unwrap_err();
        let send = ask(format!("pane send {target} a")).await.unwrap_err();
        assert_eq!(key, send, "{target}");
    }
    assert_eq!(*sent.lock().unwrap(), want);
}

// Attack tests.

/// The expected bytes, written from the rules: `None` is a usage error.
fn model(key: &str, ctrl: bool, shift: bool, alt: bool) -> Option<String> {
    let esc = |s: &str| {
        if alt {
            format!("\x1b{s}")
        } else {
            s.to_string()
        }
    };
    let plain = |s: &str| Some(s.to_string());
    match key {
        "enter" if shift && !ctrl && !alt => plain("\x1b[13;2u"),
        "enter" => plain("\r"),
        "esc" | "escape" => plain("\x1b"),
        "tab" => plain(if shift { "\x1b[Z" } else { "\t" }),
        "space" if ctrl && !alt && !shift => None,
        "space" if ctrl && !alt => plain("\0"),
        "space" => plain(" "),
        "backspace" if alt && !ctrl => plain("\x1b\x7f"),
        "backspace" => plain("\x7f"),
        "delete" => plain("\x1b[3~"),
        "up" => plain("\x1b[A"),
        "down" => plain("\x1b[B"),
        "right" => plain("\x1b[C"),
        "left" => plain("\x1b[D"),
        "home" => plain("\x1b[H"),
        "end" => plain("\x1b[F"),
        "pageup" | "pagedown" if shift && !ctrl && !alt => None,
        "pageup" => plain("\x1b[5~"),
        "pagedown" => plain("\x1b[6~"),
        _ => {
            let c = key.chars().next()?;
            if ctrl {
                if alt || (shift && "ndewgrbpsztcy".contains(c.to_ascii_lowercase())) {
                    return None;
                }
                let code = match c {
                    '@' | '2' => 0,
                    '[' => 0x1b,
                    '\\' => 0x1c,
                    ']' => 0x1d,
                    '^' | '6' => 0x1e,
                    '_' | '-' => 0x1f,
                    'a'..='z' | 'A'..='Z' if !shift => c.to_ascii_lowercase() as u8 - b'a' + 1,
                    _ => return None,
                };
                return Some((code as char).to_string());
            }
            if !shift {
                return Some(esc(key));
            }
            let upper = match c {
                'a'..='z' | 'A'..='Z' => c.to_ascii_uppercase().to_string(),
                'é' | 'É' => "É".to_string(),
                'ẞ' => "ẞ".to_string(),
                'İ' => "İ".to_string(),
                'µ' => "\u{39c}".to_string(),
                _ => return None,
            };
            Some(esc(&upper))
        }
    }
}

/// Every order of every set of modifiers, as (names, ctrl, shift, alt).
fn modifier_orders() -> Vec<(Vec<&'static str>, bool, bool, bool)> {
    let names = ["ctrl", "shift", "alt"];
    let mut orders: Vec<Vec<&str>> = vec![Vec::new()];
    let mut i = 0;
    while i < orders.len() {
        let held = orders[i].clone();
        for name in names.iter().filter(|n| !held.contains(n)) {
            orders.push([&held[..], &[name]].concat());
        }
        i += 1;
    }
    orders
        .into_iter()
        .map(|o| {
            let has = |n| o.contains(&n);
            let (c, s, a) = (has("ctrl"), has("shift"), has("alt"));
            (o, c, s, a)
        })
        .collect()
}

fn styled(name: &str, style: usize) -> String {
    match style {
        0 => name.to_string(),
        1 => name.to_uppercase(),
        _ => name[..1].to_uppercase() + &name[1..],
    }
}

#[test]
fn every_modifier_order_and_case_agrees_with_the_rules() {
    let chars = (' '..='~')
        .chain("éÉßẞµİ日😀\u{301}\u{200b}".chars())
        .map(|c| c.to_string());
    let names = [
        "enter",
        "esc",
        "escape",
        "tab",
        "space",
        "backspace",
        "delete",
        "up",
        "down",
        "right",
        "left",
        "home",
        "end",
        "pageup",
        "pagedown",
        "space",
    ];
    // (canonical key, how it is written)
    let mut keys: Vec<(String, String)> = chars.map(|c| (c.clone(), c)).collect();
    for name in names {
        for style in 0..3 {
            keys.push((name.to_string(), styled(name, style)));
        }
    }
    assert_eq!(keys.len(), 105 + 16 * 3);
    let mut cases = 0;
    for (order, ctrl, shift, alt) in modifier_orders() {
        for style in 0..3 {
            let prefix: String = order.iter().map(|n| styled(n, style) + "+").collect();
            for (key, written) in &keys {
                // Ctrl+Tab is left open: it becomes a shortcut of the window.
                if key == "tab" && ctrl {
                    continue;
                }
                // So are Ctrl+Shift+Up and Down: they jump between prompts.
                if ["up", "down"].contains(&key.as_str()) && ctrl && shift && !alt {
                    continue;
                }
                let word = format!("{prefix}{written}");
                let got = match parse(&["4", &word]) {
                    Ok(Command::PaneKey(k)) => Some(k.text),
                    Ok(other) => panic!("{word:?}: {other:?}"),
                    Err(_) => None,
                };
                assert_eq!(got, model(key, ctrl, shift, alt), "{word:?}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 16 * 3 * (105 + 16 * 3) - 11 * 3 * 3 - 2 * 3 * 2 * 3);
}

#[test]
fn odd_words_are_refused_without_a_panic() {
    for control in ['\0', '\t', '\n', '\r', '\x1b', '\x7f', '\u{85}', '\u{9b}'] {
        for (order, ..) in modifier_orders() {
            let prefix: String = order.iter().map(|n| format!("{n}+")).collect();
            let word = format!("{prefix}{control}");
            assert!(parse(&["4", &word]).is_err(), "{word:?}");
        }
    }
    // Without a modifier name, only a single character is a key.
    let mut words = vec![String::new()];
    let mut cases = 0;
    for _ in 0..5 {
        words = words
            .iter()
            .flat_map(|w| ['a', '+', '-', ' '].map(|c| format!("{w}{c}")))
            .collect();
        for word in &words {
            let ok = parse(&["4", word]).is_ok();
            assert_eq!(ok, word.len() == 1, "{word:?}");
            cases += 1;
        }
    }
    assert_eq!(cases, 4 + 16 + 64 + 256 + 1024);
    for word in [
        "é+a",
        "日+",
        "ctrl+é+a",
        "ctrl +a",
        "ctrl+ a",
        "ctrl+esc+",
        "ＣＴＲＬ+a",
        "ctrl＋a",
        "control+a",
        "cmd+a",
        "super+a",
        "return",
        "del",
        "ins",
        "pgup",
        "page_up",
        "plus",
        "c-c",
        "e\u{301}",
    ] {
        assert!(parse(&["4", word]).is_err(), "{word:?}");
    }
}

#[tokio::test]
async fn the_size_limit_the_workspace_and_the_real_program() {
    let home = tempfile::tempdir().unwrap();
    let ask = |words: Vec<String>| {
        let home = home.path().to_path_buf();
        async move { run_ipc_command(&home, &parse_args(&words)?).await }
    };
    let words = |line: &str| line.split(' ').map(str::to_string).collect::<Vec<_>>();
    // No window ever ran.
    assert_eq!(
        ask(words("pane key 1 a")).await.unwrap_err(),
        ask(words("pane send 1 a")).await.unwrap_err()
    );

    let mut mgr = WorkspaceManager::new();
    let (one, first) = mgr.create_workspace("one", home.path().to_path_buf());
    // Pane 2 is the one the fake reports as ended.
    mgr.create_workspace("ended", home.path().to_path_buf());
    let (_, other) = mgr.create_workspace("two", home.path().to_path_buf());
    let sent = Arc::new(Mutex::new(Vec::new()));
    let _server = IpcServer::start_with_io(
        home.path(),
        Arc::new(Mutex::new(mgr)),
        Arc::new(FakeIo(sent.clone())),
    )
    .await
    .unwrap();
    let take = || std::mem::take(&mut *sent.lock().unwrap());

    // The limit counts bytes; esc is the longest in JSON.
    for (key, many, fits) in [
        ("esc", 16384, true),
        ("esc", 16385, false),
        ("é", 8192, true),
        ("é", 8193, false),
        ("up", 5461, true),
        ("up", 5462, false),
    ] {
        let mut line = words(&format!("pane key {other}"));
        line.extend(std::iter::repeat_n(key.to_string(), many));
        let out = ask(line).await;
        assert_eq!(out.is_ok(), fits, "{key} x {many}: {out:?}");
        assert_eq!(take().len(), usize::from(fits), "{key} x {many}");
    }

    // A pane outside the active workspace needs --workspace, as with `pane send`.
    let err = ask(words(&format!("pane key {first} a")))
        .await
        .unwrap_err();
    let send = ask(words(&format!("pane send {first} a"))).await;
    assert_eq!(send, Err(err));
    let key = ask(words(&format!("pane key --workspace {one} {first} a"))).await;
    let send = ask(words(&format!("pane send --workspace {one} {first} a"))).await;
    assert_eq!(key, send);
    let a = (first, "a".to_string(), false);
    assert_eq!(take(), [a.clone(), a]);

    // A bad word at any place sends nothing.
    for at in 0..4 {
        let mut keys = vec!["a", "enter", "ctrl+c"];
        keys.insert(at, "ctrl+space");
        let line = words(&format!("pane key {other} {}", keys.join(" ")));
        assert!(ask(line).await.is_err(), "{at}");
    }
    assert!(take().is_empty());

    // The built program, with the words as the operating system hands them over.
    let program = |args: &[&str]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_arvine"));
        command.args(args).env("ARVINE_HOME", home.path());
        async move {
            tokio::task::spawn_blocking(move || command.output().unwrap())
                .await
                .unwrap()
        }
    };
    let pane = other.to_string();
    let keys = ["é", "日", " ", "\"", "\\", "+", "-", "--", "ctrl+\\", "esc"];
    let out = program(&[&["pane", "key", &pane][..], &keys].concat()).await;
    assert!(!out.status.success(), "--: two characters are no key");
    let good: Vec<&str> = keys.into_iter().filter(|k| *k != "--").collect();
    let out = program(&[&["pane", "key", &pane][..], &good].concat()).await;
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        format!("sent to pane {other}")
    );
    assert_eq!(take(), [(other, "é日 \"\\+-\x1c\x1b".to_string(), false)]);
    let out = program(&["pane", "key", &pane, "a", "zzz1"]).await;
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("zzz1"));
    assert!(take().is_empty());
}
