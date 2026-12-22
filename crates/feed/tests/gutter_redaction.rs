//! Line-number gutters and file prefixes are not indentation, and a typed parameter list does
//! not swallow the function body after it.
use arvine_feed::redact;

const LIST: [&str; 4] = [
    "\"tokens\": [",
    "    \"hunter2a\",",
    "    \"hunter2b\",",
    "]",
];

fn with_gutter(gutter: impl Fn(usize) -> String) -> String {
    let mut text = String::new();
    for (i, line) in LIST.iter().enumerate() {
        text.push_str(&gutter(i));
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// `grep -n -A3 tokens config.json`
#[test]
fn grep_context_of_one_file_keeps_the_list_hidden() {
    let out = redact("7:\"tokens\": [\n8-    \"hunter2a\",\n9-    \"hunter2b\",\n10-]\n");
    assert!(!out.contains("hunter2"), "{out:?}");
}

#[test]
fn no_line_gutter_uncovers_a_bracketed_secret() {
    let sep = |i: usize| if i == 0 { ':' } else { '-' };
    let layouts = [
        (
            "grep -n -A",
            with_gutter(|i| format!("{}{}", i + 7, sep(i))),
        ),
        (
            "grep -rn -A",
            with_gutter(|i| format!("src/a.py{}{}{}", sep(i), i + 7, sep(i))),
        ),
        ("grep -r -A", with_gutter(|i| format!("src/a.py{}", sep(i)))),
        ("grep -n", with_gutter(|i| format!("{}:", i + 7))),
        ("cat -n", with_gutter(|i| format!("{:>6}\t", i + 7))),
        ("nl", with_gutter(|i| format!("{:>6}  ", i + 7))),
        ("compose logs", with_gutter(|_| "app-1  | ".to_string())),
    ];
    let mut leaked = Vec::new();
    for (name, text) in layouts {
        let out = redact(&text);
        if out.contains("hunter2") {
            leaked.push((name, out));
        }
    }
    assert!(leaked.is_empty(), "{leaked:#?}");
}

#[test]
fn a_python_signature_keeps_the_function_body() {
    let text = "def login(password: str, retries: int = 3):\n    user = find()\n    return user\n";
    let out = redact(text);
    assert!(
        out.contains("    user = find()\n    return user\n"),
        "{out:?}"
    );
}

#[test]
fn a_sensitive_parameter_never_hides_the_body_of_its_function() {
    let mut lost = Vec::new();
    for head in [
        "def login(password: str, retries: int = 3):",
        "def fetch(self, token: str, timeout: float = 1.5) -> None:",
        "def get(key: str, default: Optional[str] = None):",
        "async def f(session: Session, limit: int = 10) -> list[int]:",
        "function login(token: string, retries = 3) {",
        "export const get = (key: string, ttl = 60) => {",
    ] {
        for marker in ["", "+", " "] {
            let body = format!("{marker}    first(1)\n{marker}    second(2)\n");
            let out = redact(&format!("{marker}{head}\n{body}"));
            if !out.ends_with(&body) {
                lost.push(out);
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}
