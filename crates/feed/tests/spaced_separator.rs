use arvine_feed::{redact, redact_output};

#[test]
fn whitespace_before_the_separator_never_reveals_a_secret() {
    for name in [
        "password",
        "aws_secret_access_key",
        "\"auth_token\"",
        "'api-key'",
    ] {
        for gap in [" ", "  ", "\t", "\\t", " \\n "] {
            for sep in ["=", ":", "==", ":=", "=>"] {
                for value in ["orchidlantern", "\"orchidlantern\"", "'orchidlantern'"] {
                    for after in ["", " "] {
                        let line = format!("{name}{gap}{sep}{after}{value}\n");
                        for out in [redact(&line), redact_output(&line)] {
                            assert!(!out.contains("orchid"), "{line:?} -> {out:?}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn only_redact_blanks_text_that_names_a_credentials_file() {
    for name in ["auth.json", "OAuth.JSON", ".credentials.json"] {
        let text = format!("main.rs\nlocales/{name}\n");
        assert_eq!(redact(&text), "[redacted]");
        assert_eq!(redact_output(&text), text);
        let secret = format!("see {name}\npassword = orchidlantern\n");
        assert_eq!(
            redact_output(&secret),
            format!("see {name}\npassword = [redacted]\n")
        );
    }
}
