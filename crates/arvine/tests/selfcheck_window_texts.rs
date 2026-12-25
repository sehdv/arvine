//! The window speaks of panes: no text a user can read in `src/gui` says "workspace".
//! `menu.rs` is left out, and `STAND_IN` is the one named exception.

use std::path::{Path, PathBuf};

/// The stand-in name for a start folder without one; the command search hides it.
const STAND_IN: (&str, &str) = ("mod.rs", "workspace");

fn gui_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui")
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read the gui folder") {
        let path = entry.expect("folder entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The source up to its inline test module, which no user reads.
fn production(src: &str) -> &str {
    let mut from = 0;
    while let Some(at) = src[from..].find("#[cfg(test)]\nmod ") {
        let start = from + at;
        let header = src[start..].lines().nth(1).unwrap_or_default();
        if header.ends_with('{') {
            return &src[..start];
        }
        from = start + 1;
    }
    src
}

/// The text of every string literal, skipping comments and character literals.
fn literals(src: &str) -> Vec<String> {
    let c: Vec<char> = src.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    let (mut out, mut i) = (Vec::new(), 0);
    while i < c.len() {
        let hashes = c[i + 1..].iter().take_while(|&&h| h == '#').count();
        let raw = at(i) == 'r'
            && at(i + 1 + hashes) == '"'
            && (i == 0 || !ident(at(i - 1)) || at(i - 1) == 'b');
        if at(i) == '/' && at(i + 1) == '/' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if at(i) == '/' && at(i + 1) == '*' {
            i += 2;
            while i < c.len() && !(c[i] == '*' && at(i + 1) == '/') {
                i += 1;
            }
            i += 2;
        } else if at(i) == '\'' && at(i + 1) == '\\' {
            i += 3;
            while i < c.len() && c[i] != '\'' {
                i += 1;
            }
            i += 1;
        } else if at(i) == '\'' && at(i + 2) == '\'' {
            i += 3;
        } else if raw {
            let start = i + hashes + 2;
            let mut end = start;
            while end < c.len() && !(c[end] == '"' && (1..=hashes).all(|n| at(end + n) == '#')) {
                end += 1;
            }
            out.push(c[start..end].iter().collect());
            i = end + 1 + hashes;
        } else if at(i) == '"' {
            let mut text = String::new();
            i += 1;
            while i < c.len() && c[i] != '"' {
                if c[i] == '\\' {
                    text.push('\\');
                    i += 1;
                }
                text.push(at(i));
                i += 1;
            }
            out.push(text);
            i += 1;
        } else {
            i += 1;
        }
    }
    out
}

fn says_workspace(text: &str) -> bool {
    text.to_lowercase().contains("workspace")
}

#[test]
fn the_scan_reads_literals_and_nothing_else() {
    let cases: [(&str, &[&str]); 7] = [
        (r#"a("No active workspace.")"#, &["No active workspace."]),
        (r##"r#"a "New workspace" b"#"##, &[r#"a "New workspace" b"#]),
        ("\"two\nlines\" x \"b\"", &["two\nlines", "b"]),
        ("// \"no\"\n/* \"no\" */ \"yes\"", &["yes"]),
        (r#"['"', '\'', '\\'] "yes""#, &["yes"]),
        (
            r#"fn f<'a>(x: &'a str) { "say \"hi\"" }"#,
            &[r#"say \"hi\""#],
        ),
        ("#[cfg(test)]\nmod tests;\n\"kept\"", &["kept"]),
    ];
    for (src, want) in cases {
        assert_eq!(literals(production(src)), want, "{src}");
    }
    assert!(literals(production("#[cfg(test)]\nmod tests {\n\"no\"\n}")).is_empty());
}

#[test]
fn no_text_a_user_reads_says_workspace() {
    let mut files = Vec::new();
    sources(&gui_dir(), &mut files);
    let mut wrong = Vec::new();
    for path in files {
        let name = path.strip_prefix(gui_dir()).expect("inside gui");
        if name == Path::new("menu.rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read a source file");
        let src = src.replace("\r\n", "\n");
        for text in literals(production(&src)) {
            let stand_in = name == Path::new(STAND_IN.0) && text == STAND_IN.1;
            if says_workspace(&text) && !stand_in {
                wrong.push(format!("{}: {text:?}", name.display()));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_empty_window_and_lists_name_panes() {
    let cases = [
        ("mod.rs", "No open panes."),
        ("mod.rs", "New pane"),
        (
            "panels.rs",
            "Agent tool hooks and pane activity appear here automatically.",
        ),
        ("panels.rs", "New pane"),
    ];
    for (file, want) in cases {
        let src = std::fs::read_to_string(gui_dir().join(file)).expect("read a source file");
        let found = literals(&src).iter().any(|text| text == want);
        assert!(found, "{file} lacks {want:?}");
    }
}
