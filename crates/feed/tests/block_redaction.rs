//! A missing closer hides only its own block; typed declarations hide their value.
use arvine_feed::redact;

#[test]
fn a_missing_closer_hides_only_the_indented_block() {
    for open in ["tokens = [", "keys = {", "token = \"", "token = '"] {
        for marker in ["", "+", " "] {
            let text =
                format!("{marker}{open}\n{marker}  hidden1,\n\n{marker}  hidden2,\nb.txt:1:keep\n");
            let out = redact(&text);
            assert!(!out.contains("hidden"), "{text:?} -> {out:?}");
            assert!(out.ends_with("\nb.txt:1:keep\n"), "{text:?} -> {out:?}");
        }
    }
}

#[test]
fn a_closer_past_unrelated_lines_does_not_count() {
    let out = redact("tokens = [\r\n  hidden,\r\nkeep\r\n]\r\n");
    assert_eq!(out, "tokens = [redacted]\r\nkeep\r\n]\r\n");
}

#[test]
fn a_closed_block_is_hidden_whole() {
    for text in [
        "tokens = [\n  hidden,\n\n  hidden,\n]\nkeep",
        "  secret: {\n    a: hidden\n  }\nkeep",
        "+tokens = [\n+  hidden,\n+]\nkeep",
    ] {
        let out = redact(text);
        assert!(
            !out.contains("hidden") && out.ends_with("\nkeep"),
            "{out:?}"
        );
    }
}

#[test]
fn typed_declarations_hide_their_value() {
    for text in [
        r#"const password: string = "hidden";"#,
        r#"const API_KEY: &str = "hidden";"#,
        r#"const API_KEY: &'static str = "hidden";"#,
        r#"let token: Option<String> = Some("hidden");"#,
        r#"let secret: String = String::from("hidden");"#,
        "let token: Option<String> = Some(\n    \"hidden\",\n);",
        r#"keys: [&str; 1] = ["hidden"]"#,
        r#"def f(password: str = "hidden"):"#,
    ] {
        let out = redact(text);
        assert!(!out.contains("hidden"), "{text:?} -> {out:?}");
    }
    let keep = r#"let token: u8 = 1;
let name = "keep";"#;
    assert!(redact(keep).ends_with(r#"let name = "keep";"#));
}

#[test]
fn grep_prefixes_do_not_count_as_indentation() {
    for (a, b) in [(":", ":"), ("-", "-")] {
        for path in ["src/a.py", "C:\\x\\my-mod.py"] {
            let p = |n: u8| format!("{path}{a}{n}{b}");
            let text = format!(
                "{}tokens = [\n{}    \"hidden1\",\n{}    \"ab-12-hidden\",\n{}]\n{}keep",
                p(1),
                p(2),
                p(3),
                p(4),
                p(5)
            );
            let out = redact(&text);
            assert!(!out.contains("hidden"), "{text:?} -> {out:?}");
            assert!(out.ends_with(&format!("\n{}keep", p(5))), "{out:?}");
        }
    }
}

#[test]
fn another_path_ends_the_block() {
    for next in ["b.py:2:    keep", "b.py:2:]\nkeep", "    keep"] {
        let text = format!("a.py:1:tokens = [\na.py:2:    hidden,\n{next}");
        let out = redact(&text);
        assert!(
            !out.contains("hidden") && out.ends_with(&format!("\n{next}")),
            "{text:?} -> {out:?}"
        );
    }
}

#[test]
fn go_declarations_hide_their_value() {
    for text in [
        r#"var password string = "hidden""#,
        r#"const apiKey string = "hidden""#,
        r#"var token *string = ptr("hidden")"#,
        r#"var secret []byte = []byte("hidden")"#,
    ] {
        let out = redact(text);
        assert!(!out.contains("hidden"), "{text:?} -> {out:?}");
    }
    for keep in [r#"var name string = "keep""#, "var password string\nx := 1"] {
        assert_eq!(redact(keep), keep);
    }
}
