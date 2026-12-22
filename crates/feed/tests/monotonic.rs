//! What the earlier value rules hid stays hidden; the block limit is for newer layouts only.
use arvine_feed::redact;

#[test]
fn an_unclosed_value_touching_its_separator_hides_to_the_end() {
    for open in [
        "token=\"",
        "token='",
        "keys=[",
        "\"secret\": {",
        "--token [",
        "Bearer \"",
    ] {
        let out = redact(&format!("{open}\nhidden1\nhidden2"));
        assert!(!out.contains("hidden"), "{open:?} -> {out:?}");
    }
}

#[test]
fn a_literal_default_is_hidden_alone() {
    for value in ["None", "3", "-1", "null", "False"] {
        let body = "):\n    keep\n";
        let out = redact(&format!("def f(token: int = {value}{body}"));
        assert_eq!(out, format!("def f(token: [redacted] = [redacted]{body}"));
    }
}

#[test]
fn a_generic_type_keeps_its_default_hidden() {
    let out = redact("def f(secrets: Map<a, b> = make(\"hidden\")):");
    assert!(!out.contains("hidden"), "{out:?}");
}
