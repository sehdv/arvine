//! A token written straight after a letter or digit is masked too, but only in the shapes that no
//! ordinary word or identifier has. Fake tokens are built from pieces for the secret gate.

use arvine_feed::{parse_hook, redact, redact_output};
use serde_json::json;
use std::time::{Duration, Instant};

type Named = (&'static str, String);
type Pairs = Vec<(String, String)>;

/// `n` letters and digits, with digits from the second character on.
fn body(n: usize) -> String {
    "a1B2c3D4e5".chars().cycle().take(n).collect()
}

/// `n` letters, no digit.
fn letters(n: usize) -> String {
    "abcDEfgHIj".chars().cycle().take(n).collect()
}

fn gh(kind: &str) -> String {
    format!("gh{kind}{}", "_")
}

fn npm() -> String {
    ["np", "m_"].concat()
}

fn pat() -> String {
    ["github", "_pat_"].concat()
}

fn gl() -> String {
    ["glp", "at-"].concat()
}

fn ant(kind: &str) -> String {
    ["sk-", "ant-", kind].concat()
}

fn full_pat(make: fn(usize) -> String) -> String {
    format!("{}{}_{}", pat(), make(22), make(59))
}

fn shapes() -> Vec<Named> {
    let mut all: Vec<Named> = ["p", "o", "u", "s", "r"]
        .iter()
        .map(|k| ("gh", format!("{}{}", gh(k), body(36))))
        .collect();
    all.push(("npm", format!("{}{}", npm(), body(36))));
    all.push(("pat", full_pat(body)));
    all.push(("pat, longer", format!("{}{}", full_pat(body), body(5))));
    all.push(("glpat", format!("{}{}", gl(), body(20))));
    all.push(("glpat, body set", format!("{}ab-_.1{}", gl(), body(40))));
    for kind in ["api03-", "admin01-", "oat01-", "ort01-"] {
        all.push(("sk-ant", format!("{}{}", ant(kind), body(20))));
    }
    all.push(("sk-ant, long", format!("{}x_y-{}", ant("api03-"), body(90))));
    all
}

/// The text is masked (or kept) by both entry points and in a feed summary, and stays so.
fn check(input: &str, want: &str) {
    for f in [redact, redact_output] {
        let once = f(input);
        assert_eq!(once, want, "{input}");
        assert_eq!(f(&once), want, "second pass: {input}");
    }
    let hook = json!({"tool_name": "Bash", "tool_input": {"command": input}});
    let event = parse_hook(&hook.to_string()).expect("event");
    if want.len() <= 200 {
        assert_eq!(event.summary, want, "summary: {input}");
    }
}

#[test]
fn a_glued_token_is_masked_and_the_text_before_it_stays() {
    for (_, token) in shapes() {
        for lead in ["id", "7", "x\u{e9}", "\u{6f22}", r"line\n", "see my-id.v2"] {
            check(&format!("{lead}{token}"), &format!("{lead}[redacted]"));
            check(
                &format!("a {lead}{token} b"),
                &format!("a {lead}[redacted] b"),
            );
        }
    }
}

#[test]
fn the_mask_runs_to_the_end_of_the_run() {
    for (name, token) in shapes() {
        for rest in [".x", "-x", "_x"] {
            check(&format!("id{token}{rest} b"), "id[redacted] b");
        }
        check(&format!("id{token}/x"), "id[redacted]/x");
        assert!(!redact(&format!("id{token}")).contains(&token), "{name}");
    }
    let short = format!("a{}{}.b", gh("p"), body(35));
    let full = format!("{}{}", gh("p"), body(36));
    check(&format!("{short}{full}"), &format!("{short}[redacted]"));
}

#[test]
fn a_stand_alone_token_is_masked_as_before() {
    for (_, token) in shapes() {
        for lead in ["", "a ", "x-", "x_", "x."] {
            check(&format!("{lead}{token}"), &format!("{lead}[redacted]"));
        }
    }
}

#[test]
fn a_glued_shape_that_is_not_exact_stays() {
    let mut near: Vec<Named> = Vec::new();
    for prefix in [gh("p"), gh("o"), gh("u"), gh("s"), gh("r"), npm()] {
        near.push(("short", format!("{prefix}{}", body(35))));
        near.push(("no digit", format!("{prefix}{}", letters(36))));
        near.push(("underscore", format!("{prefix}{}_{}", body(20), body(30))));
        // The known limit: text stuck to the end.
        near.push(("letter after", format!("{prefix}{}", body(37))));
        near.push(("accent after", format!("{prefix}{}\u{e9}", body(36))));
    }
    near.push(("pat short", format!("{}{}_{}", pat(), body(22), body(58))));
    near.push(("pat no digit", full_pat(letters)));
    near.push(("pat 21", format!("{}{}_{}", pat(), body(21), body(60))));
    near.push(("pat 23", format!("{}{}_{}", pat(), body(23), body(59))));
    near.push(("pat plain", format!("{}{}", pat(), body(82))));
    near.push(("glpat short", format!("{}{}", gl(), body(19))));
    let past = format!("{}{}\u{e9}1", gl(), letters(20));
    near.push(("glpat digit past a letter outside ASCII", past));
    near.push(("glpat no digit", format!("{}{}", gl(), letters(30))));
    for kind in [
        "ab01-",
        "abcdef01-",
        "api3-",
        "api003-",
        "API03-",
        "api03",
        "01-",
    ] {
        near.push(("sk-ant kind", format!("{}{}", ant(kind), letters(30))));
    }
    near.push(("sk-ant short", format!("{}{}", ant("api03-"), body(19))));
    for (name, text) in near {
        let input = format!("id{text}");
        assert_eq!(redact(&input), input, "{name}");
        assert_eq!(redact_output(&input), input, "{name}");
    }
}

#[test]
fn ordinary_text_and_other_prefixes_stay() {
    let mut texts: Vec<String> = [
        "task-list-2024",
        "laughs_at_12_things",
        "task-ant-colony-optimization-2024-results",
        "helpdesk-ant-farm-2024-09-report",
        "src/task-runner/risk-assessment-2024-final.md",
        "git show 3f2a9c1e8b7d6a5f4e3c2b1a0f9e8d7c6b5a4f3e",
        "aGVsbG8gd29ybGQgMTIzNDU2Nzg5MCBhYmNkZWZnaGlqaw==",
        "fn count_graphs_in_2024_reports_and_more_of_them()",
        "walkthrough_of_the_new_pnpm_workspace_layout_2024_and_more",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    texts.push(format!("my{}expiry_days_2024_limit", pat()));
    for prefix in ["AKIA", "AIza", "eyJ", "sk_", "sk-"] {
        texts.push(format!("Zm9v{prefix}{}", "ABCD1234".repeat(5)));
    }
    texts.push(format!("Zm9veyJ{0}.{0}.{0}", body(20)));
    for text in texts {
        check(&text, &text);
    }
}

#[test]
fn repeated_prefixes_are_redacted_in_linear_time() {
    let units: Pairs = [gh("p"), npm(), pat(), gl(), ant(""), ant("api03-")]
        .into_iter()
        .map(|p| (p.clone(), format!("a{p}")))
        .collect();
    for (bare, glued) in units {
        for unit in [bare, glued] {
            let input = unit.repeat(100_000 / unit.len());
            let start = Instant::now();
            redact(&input);
            let took = start.elapsed();
            assert!(took < Duration::from_secs(10), "{unit:?} took {took:?}");
        }
    }
}

// Below: the code against a plain model of the agreed rules, over every combination.

fn body_set(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

fn has_digit(s: &[char]) -> bool {
    s.iter().any(char::is_ascii_digit)
}

fn all_alnum(s: &[char]) -> bool {
    s.iter().all(char::is_ascii_alphanumeric)
}

fn after<'a>(w: &'a [char], prefix: &str) -> Option<&'a [char]> {
    let n = prefix.chars().count();
    (w.len() >= n && w.iter().copied().take(n).eq(prefix.chars())).then(|| &w[n..])
}

/// The stretch of body characters that `b` starts with.
fn stretch(b: &[char]) -> &[char] {
    let n = b.iter().take_while(|&&c| body_set(c)).count();
    &b[..n]
}

fn model_glued(w: &[char]) -> bool {
    let exact = [gh("p"), gh("o"), gh("u"), gh("s"), gh("r"), npm()]
        .iter()
        .filter_map(|p| after(w, p))
        .any(|b| {
            b.len() >= 36
                && all_alnum(&b[..36])
                && has_digit(&b[..36])
                && b.get(36).is_none_or(|c| !c.is_alphanumeric())
        });
    let fine = after(w, &pat()).is_some_and(|b| {
        b.len() >= 82
            && all_alnum(&b[..22])
            && b[22] == '_'
            && all_alnum(&b[23..82])
            && has_digit(&b[..82])
    });
    // A digit counts anywhere after the prefix, never past a character outside the body set; with
    // such a character later in the run it has to be among the first 20.
    let lab = after(w, &gl()).is_some_and(|b| {
        let s = stretch(b);
        s.len() >= 20 && (has_digit(&s[..20]) || (s.len() == b.len() && has_digit(s)))
    });
    let claude = after(w, &ant("")).is_some_and(|b| {
        let n = b.iter().take_while(|c| c.is_ascii_lowercase()).count();
        (3..=5).contains(&n)
            && b.len() >= n + 3
            && b[n].is_ascii_digit()
            && b[n + 1].is_ascii_digit()
            && b[n + 2] == '-'
            && stretch(&b[n + 3..]).len() >= 20
    });
    exact || fine || lab || claude
}

/// The stand-alone shapes whose body must be all body characters.
fn model_body(w: &[char]) -> bool {
    let long = |p: &str, min: usize| {
        after(w, p).is_some_and(|b| b.len() >= min && stretch(b).len() == b.len() && has_digit(b))
    };
    long(&pat(), 20) || long(&gl(), 16) || long(&npm(), 30)
}

/// The stand-alone rules of the code before this change, for the prefixes used here.
fn model_alone(w: &[char]) -> bool {
    [gh("p"), gh("o"), gh("u"), gh("s"), gh("r")]
        .iter()
        .any(|p| after(w, p).is_some() && w.len() >= 12)
        || model_body(w)
        || (after(w, "sk-").is_some() && w.len() >= 10)
}

/// A `gh?_` prefix without 12 letters and digits behind it: no token directly after a non-ASCII
/// letter.
fn model_short_gh(w: &[char]) -> bool {
    [gh("p"), gh("o"), gh("u"), gh("s"), gh("r")]
        .iter()
        .filter_map(|p| after(w, p))
        .any(|b| b.len() < 12 || !all_alnum(&b[..12]))
}

/// What one run of name characters, with nothing else around, must become.
fn model(run: &str) -> String {
    let c: Vec<char> = run.chars().collect();
    let in_word = |p: usize| p > 0 && c[p - 1].is_ascii_alphanumeric();
    // The first match hides the rest of the run. After a non-ASCII letter both rule sets count.
    let found = (0..c.len()).find(|&p| {
        let w = &c[p..];
        if p > 0 && c[p - 1].is_alphanumeric() {
            model_glued(w) || (!in_word(p) && model_alone(w) && !model_short_gh(w))
        } else {
            model_alone(w)
        }
    });
    let mut ranges: Vec<(usize, usize)> = found.map(|p| (p, c.len())).into_iter().collect();
    // A body shape that is not inside a word also ends at the first non-ASCII letter.
    let mut at = 0;
    for piece in c.split(|x| !x.is_ascii()) {
        let end = at + piece.len();
        if let Some(p) = (at..end).find(|&p| !in_word(p) && model_body(&c[p..end])) {
            ranges.push((p, end));
        }
        at = end + 1;
    }
    ranges.sort_unstable();
    let (mut out, mut pos) = (String::new(), 0);
    for (s, e) in ranges {
        if e <= pos {
            continue;
        }
        if s >= pos {
            out.extend(&c[pos..s]);
            out.push_str("[redacted]");
        }
        pos = e;
    }
    out.extend(&c[pos..]);
    out
}

fn prefixes() -> Vec<String> {
    let mut all = vec![gh("p"), gh("s"), npm(), pat(), gl()];
    all.extend(["", "api03-", "oat01-", "ab01-", "abcdef01-", "api3-"].map(ant));
    all
}

fn middles() -> Vec<String> {
    let mut all = Vec::new();
    for n in [0, 1, 15, 16, 19, 20, 21, 29, 30, 35, 36, 37, 90] {
        all.push(body(n));
        all.push(letters(n));
    }
    for (a, b) in [(22, 59), (22, 58), (22, 60), (21, 59), (23, 59)] {
        all.push(format!("{}_{}", body(a), body(b)));
        all.push(format!("{}_{}", letters(a), letters(b)));
    }
    all
}

#[test]
fn every_combination_matches_the_model() {
    let mut runs = 0;
    let mut masked = 0;
    for lead in ["", "x", "\u{6f22}", "-", "."] {
        for prefix in prefixes() {
            for middle in middles() {
                for join in ["", ".", "-", "_", "\u{e9}", "\u{6f22}"] {
                    for tail in ["", "1", "a", "abcde", "a1B2c"] {
                        let run = format!("{lead}{prefix}{middle}{join}{tail}");
                        let want = model(&run);
                        assert_eq!(redact_output(&run), want, "{run}");
                        runs += 1;
                        masked += usize::from(want != run);
                    }
                }
            }
        }
    }
    assert_eq!(runs, 5 * 11 * 36 * 6 * 5);
    assert!(masked > 5_000 && masked < runs - 5_000, "{masked}");
}

#[test]
fn random_runs_of_several_pieces_match_the_model() {
    let mut pieces = prefixes();
    pieces.extend(middles());
    pieces.extend(prefixes());
    pieces.extend(["x", "7", "\u{e9}", "\u{6f22}", "-", "_", "."].map(String::from));
    let mut next = lcg(7);
    let mut masked = 0;
    for _ in 0..20_000 {
        let run: String = (0..1 + next(7))
            .map(|_| pieces[next(pieces.len())].as_str())
            .collect();
        let want = model(&run);
        assert_eq!(redact_output(&run), want, "{run}");
        masked += usize::from(want != run);
    }
    assert!(masked > 300, "{masked}");
}

fn lcg(seed: u64) -> impl FnMut(usize) -> usize {
    let mut s = seed;
    move |n| {
        s = s
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (s >> 33) as usize % n
    }
}

/// Random bodies, and a single digit at each place of a body of the real length.
#[test]
fn any_body_of_the_real_length_is_masked() {
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut next = lcg(11);
    let mut random = |n: usize| -> String {
        let mut s: String = (1..n).map(|_| A[next(A.len())] as char).collect();
        s.insert(next(n), '4');
        s
    };
    for _ in 0..200 {
        for token in [
            format!("{}{}", gh("o"), random(36)),
            format!("{}{}", npm(), random(36)),
            format!("{}{}_{}", pat(), random(22), random(59)),
            format!("{}{}", gl(), random(20)),
            format!("{}{}", ant("admin01-"), random(95)),
        ] {
            check(&format!("v{token}"), "v[redacted]");
        }
    }
    for at in 0..36 {
        let mut b = letters(36);
        b.replace_range(at..=at, "5");
        check(&format!("v{}{b}", gh("r")), "v[redacted]");
    }
    for at in 0..20 {
        let mut b = letters(20);
        b.replace_range(at..=at, "5");
        check(&format!("v{}{b}", gl()), "v[redacted]");
        check(&format!("v{}{b}\u{e9}", gl()), "v[redacted]");
    }
}

/// Among other rules: no token is left over, and a second pass changes nothing.
#[test]
fn a_glued_token_is_gone_in_every_context() {
    let contexts = [
        "{t}",
        "key={t}",
        "key{t}=abc",
        "token: {t}",
        "--token {t}",
        "--token{t}",
        "--password={t} run",
        "-u {t}",
        "bearer {t}",
        "authorization {t}",
        "configure set key {t}",
        "https://{t}@host/x",
        "https://user:{t}@host",
        "https://host/{t}?a=1",
        "{\"password\":\"{t}\"}",
        "{\"v\":\"{t}\"}",
        "x[{t}]",
        "'{t}'",
        "{t}\r\n{t}",
        "{t}|{t};{t}",
        "C:\\dir\\{t}\\file",
    ];
    let mut cases = 0;
    for (name, token) in shapes() {
        for lead in ["id", "\u{e9}", "key", "--token"] {
            for context in contexts {
                let input = context.replace("{t}", &format!("{lead}{token}"));
                for f in [redact, redact_output] {
                    let once = f(&input);
                    assert!(!once.contains(&token), "{name}: {input} -> {once}");
                    assert_eq!(f(&once), once, "{name}: {input}");
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, shapes().len() * 4 * 21 * 2);
}
