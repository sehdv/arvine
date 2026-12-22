//! A sensitive parameter whose default is a name or a call never hides the function body.
use arvine_feed::{redact, redact_output};

#[test]
fn a_dependency_default_keeps_the_handler_body() {
    let body = "    rows = await load()\n    return rows\n";
    let head = "async def read_items(session: AsyncSession = Depends(get_session)):\n";
    let out = redact_output(&format!("{head}{body}"));
    assert!(out.ends_with(body), "{out:?}");
}

#[test]
fn no_parameter_default_hides_the_body_of_its_function() {
    let mut lost = Vec::new();
    for head in [
        "async def me(token: str = Depends(oauth2_scheme)) -> User:",
        "def login(password: str = DEFAULT_PASSWORD, retries: int = 3):",
        "def get(self, key: str = settings.default_key) -> int:",
        "def get(key: Key = make(1, (2, 3)), *, limit: int = 10):",
        "def close(n: int, session: Session = Session()):",
        "function get(key: string = DEFAULT_KEY) {",
        "export const open = (session: Session = current()) => {",
        "const load = async (n: number, token: Token = env.token): Promise<void> => {",
    ] {
        for marker in ["", "+", " "] {
            let body = format!("{marker}    first(1)\n{marker}    second(2)\n");
            let text = format!("{marker}{head}\n{body}");
            for out in [redact(&text), redact_output(&text)] {
                if !out.ends_with(&body) {
                    lost.push(out);
                }
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}
