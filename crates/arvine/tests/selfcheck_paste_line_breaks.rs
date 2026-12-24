//! Without bracketed paste every line break is sent as one Enter (\r).

use arvine::paste::paste_bytes;

/// Second model, one character at a time: a \n after a \r is already sent.
fn model(text: &str) -> Vec<u8> {
    let mut out = String::new();
    let mut after_cr = false;
    for c in text.chars() {
        match c {
            '\n' if after_cr => {}
            '\n' => out.push('\r'),
            other => out.push(other),
        }
        after_cr = c == '\r';
    }
    out.into_bytes()
}

/// Every text of up to five pieces, so all neighbour pairs of breaks occur.
fn texts() -> Vec<String> {
    let pieces = [
        "a",
        " ",
        "\t",
        "\r",
        "\n",
        "\r\n",
        "é🦀",
        "\u{2028}",
        "\x1b[201~",
    ];
    let mut all = vec![String::new()];
    let mut from = 0;
    for _ in 0..5 {
        let to = all.len();
        for i in from..to {
            for piece in pieces {
                all.push(format!("{}{piece}", all[i]));
            }
        }
        from = to;
    }
    all
}

#[test]
fn unbracketed_table() {
    for (text, sent) in [
        ("", ""),
        ("a", "a"),
        ("a\nb", "a\rb"),
        ("a\r\nb", "a\rb"),
        ("a\rb", "a\rb"),
        ("a\n\nb", "a\r\rb"),
        ("a\r\n\r\nb", "a\r\rb"),
        ("a\n\rb", "a\r\rb"),
        ("a\r\r\nb", "a\r\rb"),
        ("a\nb\r\nc\rd", "a\rb\rc\rd"),
        ("a\n", "a\r"),
        ("a\r\n", "a\r"),
        ("\n", "\r"),
        ("é\n日本 🦀\r\n\t x ", "é\r日本 🦀\r\t x "),
    ] {
        assert_eq!(paste_bytes(text, false), sent.as_bytes(), "{text:?}");
    }
}

#[test]
fn unbracketed_matches_the_model() {
    for text in texts() {
        assert_eq!(paste_bytes(&text, false), model(&text), "{text:?}");
    }
}

#[test]
fn unbracketed_long_paste_keeps_every_line() {
    let text = "echo hi\r\n".repeat(150);
    assert_eq!(
        paste_bytes(&text, false),
        "echo hi\r".repeat(150).as_bytes()
    );
}

#[test]
fn bracketed_is_unchanged() {
    for text in texts() {
        let mut clean = text.clone();
        while clean.contains("\x1b[200~") || clean.contains("\x1b[201~") {
            clean = clean.replace("\x1b[200~", "").replace("\x1b[201~", "");
        }
        let expected = format!("\x1b[200~{clean}\x1b[201~");
        assert_eq!(paste_bytes(&text, true), expected.into_bytes(), "{text:?}");
    }
}

/// Longer runs of breaks than the model texts, against rules that always hold.
#[test]
fn unbracketed_rules_hold_for_long_runs_of_breaks() {
    let mut texts = texts();
    assert_eq!(texts.len(), 66_430);
    let mut from = texts.len();
    texts.push(String::new());
    for _ in 0..10 {
        let to = texts.len();
        for i in from..to {
            for piece in ['a', '\r', '\n'] {
                texts.push(format!("{}{piece}", texts[i]));
            }
        }
        from = to;
    }
    assert_eq!(texts.len(), 66_430 + 88_573);
    texts.push("\r\n".repeat(200_000));
    texts.push("x\n".repeat(500_000));
    texts.push("\u{b}\u{c}\u{85}\u{2028}\u{2029}\0\x1b[20\n1~".into());

    let breaks = |s: &str| s.replace("\r\n", "\n").matches(['\r', '\n']).count();
    let rest = |s: &str| s.replace(['\r', '\n'], "");
    for text in &texts {
        let sent = String::from_utf8(paste_bytes(text, false)).expect("utf-8");
        let case = text.get(..40).unwrap_or(text);
        assert!(!sent.contains('\n'), "{case:?}");
        assert_eq!(breaks(text), sent.matches('\r').count(), "{case:?}");
        assert!(rest(text) == rest(&sent), "{case:?}");
        assert!(paste_bytes(&sent, false) == sent.as_bytes(), "{case:?}");
    }
}
