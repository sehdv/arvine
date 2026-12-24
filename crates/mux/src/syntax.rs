//! Line-by-line code colouring: one scanner over a table of languages. Data in, data out.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Comment,
    Text,
    Number,
    Keyword,
    Type,
    Function,
}

#[derive(Clone, Copy)]
pub struct Lang(&'static Row);

/// What is still open at the end of a line.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct State(Open);

#[derive(Default, Clone, Copy, PartialEq, Debug)]
enum Open {
    #[default]
    Code,
    /// Block comment, with its nesting depth.
    Block(u32),
    /// A string: its index in the language's table.
    Str(usize),
    /// Rust raw string, with its number of hashes.
    Raw(u32),
}

struct Quote {
    open: &'static str,
    close: &'static str,
    /// Escape byte, 0 for none. Equal to the closing quote means "doubled quote".
    esc: u8,
    multi: bool,
}

const fn one(open: &'static str, esc: u8) -> Quote {
    Quote {
        open,
        close: open,
        esc,
        multi: false,
    }
}

const fn many(open: &'static str, close: &'static str, esc: u8) -> Quote {
    Quote {
        open,
        close,
        esc,
        multi: true,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum QuoteAt {
    Anywhere,
    /// Not inside a word, so an apostrophe in plain text opens nothing.
    WordStart,
    /// Only as an attribute value.
    AfterEquals,
}

struct Row {
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    /// Longest opener first.
    quotes: &'static [Quote],
    keywords: &'static str,
    quote_at: QuoteAt,
    /// Escape byte outside strings, 0 for none.
    esc: u8,
    /// A line comment starts only at the start of a word.
    comment_at_word: bool,
    /// Nested block comments, raw strings, lifetimes.
    rust: bool,
    capital_types: bool,
    any_case: bool,
    dash_words: bool,
}

const DQ: Quote = one("\"", b'\\');
const SQ: Quote = one("'", b'\\');
const TRIPLE: Quote = many("\"\"\"", "\"\"\"", b'\\');

const PLAIN: Row = Row {
    line: &[],
    block: None,
    quotes: &[DQ, SQ],
    keywords: "",
    quote_at: QuoteAt::Anywhere,
    esc: 0,
    comment_at_word: false,
    rust: false,
    capital_types: false,
    any_case: false,
    dash_words: false,
};

const C_LIKE: Row = Row {
    line: &["//"],
    block: Some(("/*", "*/")),
    capital_types: true,
    ..PLAIN
};

const HASH: Row = Row {
    line: &["#"],
    comment_at_word: true,
    ..PLAIN
};

static RUST: Row = Row {
    quotes: &[many("\"", "\"", b'\\')],
    keywords: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while",
    rust: true,
    ..C_LIKE
};

static JS: Row = Row {
    quotes: &[DQ, SQ, many("`", "`", b'\\')],
    keywords: "abstract any as async await boolean break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in instanceof interface keyof let namespace never new null number of private protected public readonly return set static string super switch this throw true try type typeof undefined unknown var void while with yield",
    ..C_LIKE
};

static PYTHON: Row = Row {
    line: &["#"],
    quotes: &[TRIPLE, many("'''", "'''", b'\\'), DQ, SQ],
    keywords: "False None True and as assert async await break case class continue def del elif else except finally for from global if import in is lambda match nonlocal not or pass raise return try while with yield",
    capital_types: true,
    ..PLAIN
};

static GO: Row = Row {
    quotes: &[DQ, SQ, many("`", "`", 0)],
    keywords: "break case chan const continue default defer else fallthrough false for func go goto if import interface map nil package range return select struct switch true type var",
    ..C_LIKE
};

static C: Row = Row {
    keywords: "auto bool break case char const continue default define do double else enum extern false float for goto if include inline int long register restrict return short signed sizeof static struct switch true typedef union unsigned void volatile while",
    ..C_LIKE
};

// shortcut: raw strings with a custom delimiter are not recognised.
static CPP: Row = Row {
    quotes: &[many("R\"(", ")\"", 0), DQ, SQ],
    keywords: "alignas alignof auto bool break case catch char class concept const consteval constexpr continue co_await co_return co_yield decltype default define delete do double else enum explicit export extern false float for friend goto if include inline int long mutable namespace new noexcept nullptr operator override private protected public requires return short signed sizeof static struct switch template this throw true try typedef typename union unsigned using virtual void volatile while",
    ..C_LIKE
};

static CSHARP: Row = Row {
    quotes: &[TRIPLE, many("@\"", "\"", b'"'), DQ, SQ],
    keywords: "abstract as async await base bool break byte case catch char checked class const continue decimal default delegate do double else enum event explicit extern false finally fixed float for foreach get goto if implicit in init int interface internal is lock long namespace new null object operator out override params private protected public readonly record ref return sbyte sealed set short sizeof static string struct switch this throw true try typeof uint ulong unchecked unsafe ushort using var virtual void volatile while yield",
    ..C_LIKE
};

static JAVA: Row = Row {
    quotes: &[TRIPLE, DQ, SQ],
    keywords: "abstract assert boolean break byte case catch char class const continue default do double else enum extends false final finally float for goto if implements import instanceof int interface long native new null package permits private protected public record return sealed short static super switch synchronized this throw throws transient true try var void volatile while yield",
    ..C_LIKE
};

static KOTLIN: Row = Row {
    quotes: &[many("\"\"\"", "\"\"\"", 0), DQ, SQ],
    keywords: "abstract as break by catch class companion const continue data do else enum false final finally for fun if import in interface internal is lateinit null object open operator override package private protected public return sealed super suspend this throw true try typealias val var when while",
    ..C_LIKE
};

static SWIFT: Row = Row {
    quotes: &[TRIPLE, DQ],
    keywords: "actor any as associatedtype async await break case catch class continue default defer deinit do else enum extension fallthrough false fileprivate final for func guard if import in init inout internal is let mutating nil open operator override private protocol public repeat rethrows return self Self some static struct subscript super switch throw throws true try typealias var weak where while",
    ..C_LIKE
};

static RUBY: Row = Row {
    line: &["#"],
    block: Some(("=begin", "=end")),
    quotes: &[many("\"", "\"", b'\\'), many("'", "'", b'\\')],
    keywords: "alias and begin break case class def defined do else elsif end ensure false for if in module next nil not or redo require require_relative rescue retry return self super then true undef unless until when while yield",
    capital_types: true,
    ..PLAIN
};

static PHP: Row = Row {
    line: &["//", "#"],
    quotes: &[many("\"", "\"", b'\\'), many("'", "'", b'\\')],
    keywords: "abstract and array as break callable case catch class clone const continue declare default do echo else elseif empty enum extends false final finally fn for foreach function global if implements include instanceof interface isset list match namespace new null or print private protected public readonly require require_once return static switch throw trait true try unset use var while yield",
    ..C_LIKE
};

static SQL: Row = Row {
    line: &["--"],
    block: Some(("/*", "*/")),
    quotes: &[many("'", "'", b'\''), one("\"", b'"')],
    keywords: "add all alter and as asc begin between by case check column commit constraint create cross default delete desc distinct drop else end exists foreign from full group having if in index inner insert into is join key left like limit not null offset on or order outer primary references returning right rollback select set table then transaction trigger union unique update values view when where with",
    any_case: true,
    ..PLAIN
};

static SHELL: Row = Row {
    quotes: &[many("\"", "\"", b'\\'), many("'", "'", 0)],
    keywords: "break case continue do done elif else esac exit export fi for function if in local readonly return select set shift source then trap unset until while",
    esc: b'\\',
    ..HASH
};

static POWERSHELL: Row = Row {
    block: Some(("<#", "#>")),
    quotes: &[
        many("@\"", "\"@", 0),
        many("@'", "'@", 0),
        many("\"", "\"", b'`'),
        many("'", "'", b'\''),
    ],
    keywords: "begin break catch class continue data do else elseif end enum exit false filter finally for foreach from function if in param process return switch throw trap true try until using while",
    esc: b'`',
    any_case: true,
    dash_words: true,
    ..HASH
};

static CSS: Row = Row {
    block: Some(("/*", "*/")),
    keywords: "and from important import include keyframes media mixin not only or supports to",
    dash_words: true,
    ..PLAIN
};

static SCSS: Row = Row {
    line: &["//"],
    block: Some(("/*", "*/")),
    keywords: "and each else extend for from function if import important include keyframes media mixin not only or return supports to use while",
    comment_at_word: true,
    dash_words: true,
    ..PLAIN
};

static MARKUP: Row = Row {
    block: Some(("<!--", "-->")),
    quotes: &[many("\"", "\"", 0), many("'", "'", 0)],
    quote_at: QuoteAt::AfterEquals,
    dash_words: true,
    ..PLAIN
};

static JSON: Row = Row {
    quotes: &[DQ],
    keywords: "false null true",
    ..PLAIN
};

static TOML: Row = Row {
    line: &["#"],
    quotes: &[TRIPLE, many("'''", "'''", 0), DQ, one("'", 0)],
    keywords: "false true",
    ..PLAIN
};

static YAML: Row = Row {
    quotes: &[DQ, one("'", b'\'')],
    keywords: "false null true",
    quote_at: QuoteAt::WordStart,
    dash_words: true,
    ..HASH
};

static DOCKERFILE: Row = Row {
    keywords: "add arg as cmd copy entrypoint env expose from healthcheck label maintainer onbuild run shell stopsignal user volume workdir",
    any_case: true,
    dash_words: true,
    ..HASH
};

static MAKEFILE: Row = Row {
    keywords:
        "define else endef endif export ifdef ifeq ifndef ifneq include override unexport vpath",
    esc: b'\\',
    ..HASH
};

/// The language of a file, by its name and extension, in any case.
pub fn lang_for(path: &str) -> Option<Lang> {
    let name = path.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    if name == "dockerfile" || name.starts_with("dockerfile.") || name.ends_with(".dockerfile") {
        return Some(Lang(&DOCKERFILE));
    }
    if name == "makefile" || name == "gnumakefile" {
        return Some(Lang(&MAKEFILE));
    }
    let row = match name.rsplit_once('.')?.1 {
        "rs" => &RUST,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => &JS,
        "py" | "pyi" => &PYTHON,
        "go" => &GO,
        "c" | "h" => &C,
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => &CPP,
        "cs" => &CSHARP,
        "java" => &JAVA,
        "kt" | "kts" => &KOTLIN,
        "swift" => &SWIFT,
        "rb" => &RUBY,
        "php" => &PHP,
        "sql" => &SQL,
        "sh" | "bash" | "zsh" => &SHELL,
        "ps1" | "psm1" | "psd1" => &POWERSHELL,
        "css" => &CSS,
        "scss" => &SCSS,
        "html" | "htm" | "xml" | "svg" => &MARKUP,
        "json" => &JSON,
        "toml" => &TOML,
        "yml" | "yaml" => &YAML,
        "mk" => &MAKEFILE,
        _ => return None,
    };
    Some(Lang(row))
}

fn at(bytes: &[u8], i: usize, what: &str) -> bool {
    bytes
        .get(i..)
        .is_some_and(|rest| rest.starts_with(what.as_bytes()))
}

/// End of the word starting at `i`.
fn word_end(line: &str, i: usize, dash: bool) -> usize {
    let rest = line.get(i..).unwrap_or_default();
    let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || (dash && c == '-')));
    i + end.unwrap_or(rest.len())
}

fn number_end(bytes: &[u8], start: usize) -> usize {
    let decimal = !(at(bytes, start, "0x") || at(bytes, start, "0X"));
    let mut i = start + 1;
    while let Some(&c) = bytes.get(i) {
        let next_digit = bytes.get(i + 1).is_some_and(u8::is_ascii_digit);
        let part = c.is_ascii_alphanumeric()
            || c == b'_'
            || (matches!(c, b'.' | b'\'') && next_digit)
            || (matches!(c, b'+' | b'-')
                && next_digit
                && decimal
                && matches!(bytes.get(i - 1), Some(b'e' | b'E')));
        if !part {
            break;
        }
        i += 1;
    }
    i
}

/// End of a Rust char literal, or `None` when the quote at `i` starts a lifetime.
fn char_end(line: &str, i: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    if at(bytes, i + 1, "\\") {
        // The longest escape is \u{10FFFF}; the bound keeps hostile lines linear.
        return (i + 3..i + 13)
            .find(|&j| bytes.get(j) == Some(&b'\''))
            .map(|j| j + 1);
    }
    let end = i + 1 + line.get(i + 1..)?.chars().next()?.len_utf8();
    at(bytes, end, "'").then_some(end + 1)
}

/// Coloured byte ranges of one line, and what stays open for the next one.
pub fn highlight(lang: Lang, line: &str, state: State) -> (Vec<(Range<usize>, Token)>, State) {
    let row = lang.0;
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut keywords: Vec<&str> = row.keywords.split_ascii_whitespace().collect();
    keywords.sort_unstable();
    // The bytes that can start a comment, string or escape; the rest skip those checks.
    let mut opens = [false; 256];
    let firsts = (row.quotes.iter().map(|q| q.open))
        .chain(row.line.iter().copied())
        .chain(row.block.map(|(opener, _)| opener))
        .filter_map(|mark| mark.bytes().next())
        .chain([row.esc, if row.rust { b'\'' } else { 0 }]);
    for byte in firsts {
        if let Some(slot) = opens.get_mut(usize::from(byte)) {
            *slot = true;
        }
    }

    let mut out = Vec::new();
    let mut open = state.0;
    let (mut start, mut i) = (0, 0);
    // Last byte of code that was not a space.
    let mut last = 0;
    while i < len {
        let c = bytes.get(i).copied().unwrap_or_default();
        // Inside a comment or string: look for its end.
        match open {
            Open::Code => {}
            Open::Block(depth) => {
                let Some((opener, close)) = row.block else {
                    open = Open::Code;
                    continue;
                };
                // Ruby's markers count only at the start of a line.
                let here = |mark: &str| (i == 0 || !mark.starts_with('=')) && at(bytes, i, mark);
                if here(close) {
                    i += close.len();
                    if depth <= 1 {
                        open = Open::Code;
                        out.push((start..i, Token::Comment));
                    } else {
                        open = Open::Block(depth - 1);
                    }
                } else if row.rust && here(opener) {
                    open = Open::Block(depth.saturating_add(1));
                    i += opener.len();
                } else {
                    i += 1;
                }
                continue;
            }
            Open::Str(k) => {
                let Some(q) = row.quotes.get(k) else {
                    open = Open::Code;
                    continue;
                };
                let doubled = q.close.as_bytes() == [q.esc];
                if q.esc != 0 && c == q.esc && (!doubled || bytes.get(i + 1) == Some(&c)) {
                    i += 2;
                } else if at(bytes, i, q.close) {
                    i += q.close.len();
                    open = Open::Code;
                    out.push((start..i, Token::Text));
                } else {
                    i += 1;
                }
                continue;
            }
            Open::Raw(hashes) => {
                i += 1;
                if c == b'"' {
                    let found = bytes.get(i..).unwrap_or_default();
                    let found = found
                        .iter()
                        .take(hashes as usize)
                        .take_while(|&&b| b == b'#');
                    if found.count() == hashes as usize {
                        i += hashes as usize;
                        open = Open::Code;
                        out.push((start..i, Token::Text));
                    }
                }
                continue;
            }
        }

        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let before = i.checked_sub(1).and_then(|p| bytes.get(p)).copied();
        start = i;
        if opens.get(usize::from(c)) == Some(&true) {
            if let Some((opener, _)) = row.block {
                if at(bytes, i, opener) && (i == 0 || !opener.starts_with('=')) {
                    open = Open::Block(1);
                    i += opener.len();
                    continue;
                }
            }
            let word_break = before.is_none_or(|b| b.is_ascii_whitespace() || b";|&(".contains(&b));
            if (!row.comment_at_word || word_break) && row.line.iter().any(|m| at(bytes, i, m)) {
                out.push((i..len, Token::Comment));
                break;
            }
            if row.esc != 0 && c == row.esc {
                i += 1;
                i += line
                    .get(i..)
                    .and_then(|r| r.chars().next())
                    .map_or(0, char::len_utf8);
                last = c;
                continue;
            }
            if row.rust && c == b'\'' {
                if let Some(end) = char_end(line, i) {
                    out.push((i..end, Token::Text));
                    i = end;
                } else {
                    i = word_end(line, i + 1, false);
                }
                last = c;
                continue;
            }
            let quote_here = match row.quote_at {
                QuoteAt::Anywhere => true,
                QuoteAt::WordStart => !before.is_some_and(|b| b.is_ascii_alphanumeric()),
                QuoteAt::AfterEquals => last == b'=',
            };
            if quote_here {
                if let Some((k, q)) = row
                    .quotes
                    .iter()
                    .enumerate()
                    .find(|(_, q)| at(bytes, i, q.open))
                {
                    open = Open::Str(k);
                    i += q.open.len();
                    last = c;
                    continue;
                }
            }
        }

        let Some(ch) = line.get(i..).and_then(|r| r.chars().next()) else {
            break;
        };
        if ch.is_ascii_digit() {
            i = number_end(bytes, i);
            out.push((start..i, Token::Number));
        } else if ch.is_alphabetic() || ch == '_' {
            i = word_end(line, i, row.dash_words);
            let word = line.get(start..i).unwrap_or_default();
            if row.rust && matches!(word, "r" | "br" | "cr") {
                let rest = bytes.get(i..).unwrap_or_default();
                let hashes = rest.iter().take_while(|&&b| b == b'#').count();
                if at(bytes, i + hashes, "\"") {
                    open = Open::Raw(u32::try_from(hashes).unwrap_or(u32::MAX));
                    i += hashes + 1;
                    continue;
                }
            }
            // No keyword is shorter or longer; the bound spares hostile lines the lookup.
            let keyword = (2..=16).contains(&word.len())
                && if row.any_case {
                    let lower = word.to_ascii_lowercase();
                    keywords.binary_search(&lower.as_str()).is_ok()
                } else {
                    keywords.binary_search(&word).is_ok()
                };
            let token = if keyword {
                Some(Token::Keyword)
            } else if at(bytes, i, "(") {
                Some(Token::Function)
            } else if row.capital_types && ch.is_uppercase() {
                Some(Token::Type)
            } else {
                None
            };
            out.extend(token.map(|t| (start..i, t)));
        } else {
            i += ch.len_utf8();
        }
        last = c;
    }

    let unfinished = match open {
        Open::Code => None,
        Open::Block(_) => Some(Token::Comment),
        Open::Str(_) | Open::Raw(_) => Some(Token::Text),
    };
    if let Some(token) = unfinished.filter(|_| start < len) {
        out.push((start..len, token));
    }
    if let Open::Str(k) = open {
        if !row.quotes.get(k).is_some_and(|q| q.multi) {
            open = Open::Code;
        }
    }
    (out, State(open))
}

#[cfg(test)]
mod tests {
    use super::Token::{
        Comment as C, Function as F, Keyword as K, Number as N, Text as S, Type as T,
    };
    use super::*;

    type Found<'a> = Vec<(&'a str, Token)>;

    /// Feeds the lines of one file; returns each line's tokens and the last state.
    fn run<'a>(path: &str, lines: &[&'a str]) -> (Vec<Found<'a>>, State) {
        let lang = lang_for(path).expect("known language");
        let mut state = State::default();
        let found = lines
            .iter()
            .map(|line| {
                let (ranges, next) = highlight(lang, line, state);
                state = next;
                ranges.into_iter().map(|(r, t)| (&line[r], t)).collect()
            })
            .collect();
        (found, state)
    }

    type Case<'a> = (&'a str, &'a str, &'a [(&'a str, Token)]);

    fn check(cases: &[Case]) {
        for &(path, line, want) in cases {
            assert_eq!(run(path, &[line]).0[0], want, "{path}: {line}");
        }
    }

    #[test]
    fn each_language_family() {
        check(&[
            (
                "a.rs",
                "let x: Vec<u8> = f(0x1F); // hi",
                &[("let", K), ("Vec", T), ("f", F), ("0x1F", N), ("// hi", C)],
            ),
            (
                "a.tsx",
                "const a = new Map(); /* c */",
                &[("const", K), ("new", K), ("Map", F), ("/* c */", C)],
            ),
            (
                "a.py",
                "def f(x): return 'a' # c",
                &[("def", K), ("f", F), ("return", K), ("'a'", S), ("# c", C)],
            ),
            (
                "a.go",
                "func F() { x := 1.5e-3 }",
                &[("func", K), ("F", F), ("1.5e-3", N)],
            ),
            ("a.c", "#include \"a.h\"", &[("include", K), ("\"a.h\"", S)]),
            (
                "a.cpp",
                "auto n = 1'000; R\"(a\"b)\"",
                &[("auto", K), ("1'000", N), ("R\"(a\"b)\"", S)],
            ),
            (
                "a.cs",
                "var p = @\"c:\\\"; // x",
                &[("var", K), ("@\"c:\\\"", S), ("// x", C)],
            ),
            (
                "a.java",
                "public String s = \"x\";",
                &[("public", K), ("String", T), ("\"x\"", S)],
            ),
            ("a.kt", "val c = 'x'", &[("val", K), ("'x'", S)]),
            (
                "a.swift",
                "guard let a = B else {}",
                &[("guard", K), ("let", K), ("B", T), ("else", K)],
            ),
            (
                "a.rb",
                "def a; @b = \"c\" end # d",
                &[("def", K), ("\"c\"", S), ("end", K), ("# d", C)],
            ),
            (
                "a.php",
                "echo strlen('a'); # c",
                &[("echo", K), ("strlen", F), ("'a'", S), ("# c", C)],
            ),
            (
                "a.sql",
                "select 'it''s' FROM t -- c",
                &[("select", K), ("'it''s'", S), ("FROM", K), ("-- c", C)],
            ),
            ("a.sh", "echo $# a#b \\\"x # c", &[("# c", C)]),
            (
                "a.ps1",
                "If ($a) { Get-Item 'C:\\' } # c",
                &[("If", K), ("'C:\\'", S), ("# c", C)],
            ),
            (
                "a.css",
                "a { width: 10px !important; } /* c */",
                &[("10px", N), ("important", K), ("/* c */", C)],
            ),
            (
                "a.scss",
                "a { b: url(http://x) } // c",
                &[("url", F), ("// c", C)],
            ),
            (
                "a.html",
                "<a href=\"x\">don't</a><!-- c -->",
                &[("\"x\"", S), ("<!-- c -->", C)],
            ),
            (
                "a.json",
                "{\"a\": [1, true, null]}",
                &[("\"a\"", S), ("1", N), ("true", K), ("null", K)],
            ),
            ("a.toml", "a = 'c:\\' # d", &[("'c:\\'", S), ("# d", C)]),
            ("a.yml", "a: don't # b", &[("# b", C)]),
            (
                "Dockerfile",
                "FROM rust:1 AS build",
                &[("FROM", K), ("1", N), ("AS", K)],
            ),
            (
                "Makefile",
                "ifeq ($(A),1) # c",
                &[("ifeq", K), ("1", N), ("# c", C)],
            ),
        ]);
    }

    #[test]
    fn multi_line_forms_carry_state() {
        for (path, first, middle, last, token) in [
            ("a.rs", "/* a", "b", "c */", C),
            ("a.rs", "\"a", "b \\\"", "c\"", S),
            ("a.rs", "r##\"a", "\"# \\", "c\"##", S),
            ("a.py", "\"\"\"a", "b \" \"\"", "c\"\"\"", S),
            ("a.py", "'''a", "b", "c'''", S),
            ("a.js", "`a", "b ${x}", "c`", S),
            ("a.go", "`a", "b\\", "c`", S),
            ("a.html", "<!-- a", "b", "c -->", C),
            ("a.ps1", "<# a", "b", "c #>", C),
            ("a.ps1", "@\"", "b \"q\"", "\"@", S),
            ("a.rb", "=begin", "b", "=end", C),
            ("a.sh", "'a", "b \\", "c'", S),
        ] {
            let (found, state) = run(path, &[first, middle, last, "1"]);
            for (got, line) in found.iter().zip([first, middle, last]) {
                assert_eq!(got, &[(line, token)], "{path}: {line}");
            }
            assert_eq!(found[3], [("1", N)], "{path}: {first}");
            assert!(state == State::default());
        }
    }

    #[test]
    fn nesting_lifetimes_escapes_and_line_ends() {
        check(&[
            (
                "a.rs",
                "/* a /* b */ c */ 1",
                &[("/* a /* b */ c */", C), ("1", N)],
            ),
            ("a.c", "/* a /* b */ 1", &[("/* a /* b */", C), ("1", N)]),
            (
                "a.rs",
                "&'a str, &'static T, 'x', '\\'', b'y'",
                &[("T", T), ("'x'", S), ("'\\''", S), ("'y'", S)],
            ),
            ("a.rs", "'\u{e9}' r#type", &[("'\u{e9}'", S), ("type", K)]),
            ("a.js", "\"a\\\"b\" 1", &[("\"a\\\"b\"", S), ("1", N)]),
            ("a.js", "\"a\\\\\" 1", &[("\"a\\\\\"", S), ("1", N)]),
        ]);
        let (found, _) = run("a.js", &["x = \"open \\", "1"]);
        assert_eq!(found, [vec![("\"open \\", S)], vec![("1", N)]]);
    }

    #[test]
    fn non_ascii_stays_on_boundaries() {
        check(&[
            (
                "a.py",
                "\u{e9}t\u{e9} = \"\u{65e5}\\\u{672c}\" \u{2192} \u{c9}t\u{e9}",
                &[("\"\u{65e5}\\\u{672c}\"", S), ("\u{c9}t\u{e9}", T)],
            ),
            ("a.sh", "\\\u{e9} 'x'", &[("'x'", S)]),
        ]);
    }

    #[test]
    fn languages_by_name() {
        for name in "rs ts tsx js jsx mjs py go c h cpp cs java kt swift rb php sql sh ps1 css scss html xml json toml yaml yml"
            .split(' ')
        {
            assert!(lang_for(&format!("dir/a.{name}")).is_some(), "{name}");
            assert!(lang_for(&format!("A.{}", name.to_uppercase())).is_some(), "{name}");
        }
        for name in ["Dockerfile", "d\\DOCKERFILE", "Makefile", "x/makefile"] {
            assert!(lang_for(name).is_some(), "{name}");
        }
        for name in ["a.md", "a.txt", "rs", "a.rs/b", "", "a."] {
            assert!(lang_for(name).is_none(), "{name}");
        }
    }

    #[test]
    fn random_lines_give_sorted_ranges() {
        let pieces = [
            "\"", "'", "`", "\\", "/*", "*/", "//", "#", "<!--", "-->", "<#", "#>", "r", "@", "=",
            "=begin", "=end", "(", " ", "a", "Z", "1", ".", "e", "-", "\u{e9}", "\u{65e5}", "R\"(",
            ")\"",
        ];
        let mut seed = 0x2545_f491_u64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for ext in
            "rs js py go c cpp cs java kt swift rb php sql sh ps1 css scss html json toml yml mk"
                .split(' ')
        {
            let lang = lang_for(&format!("a.{ext}")).expect("known language");
            let mut state = State::default();
            for _ in 0..300 {
                let line: String = (0..next(30)).map(|_| pieces[next(pieces.len())]).collect();
                let (ranges, after) = highlight(lang, &line, state);
                state = after;
                let mut end = 0;
                for (r, _) in ranges {
                    assert!(r.start >= end && r.start < r.end, "{ext}: {line}");
                    assert!(line.get(r.clone()).is_some(), "{ext}: {line}");
                    end = r.end;
                }
            }
        }
    }

    #[test]
    fn huge_lines_finish_fast() {
        for unit in [
            "\"",
            "\\",
            "'\\",
            "r#",
            "\"#",
            "a ",
            "select ",
            "a(\"b\",1);",
        ] {
            for path in ["a.rs", "a.sql", "a.html"] {
                let line = unit.repeat(1_000_000 / unit.len());
                let lang = lang_for(path).expect("known language");
                for state in [State::default(), State(Open::Raw(100_000))] {
                    // Fastest of up to three runs, so a busy machine does not fail the test.
                    let mut took = std::time::Duration::MAX;
                    for _ in 0..3 {
                        let started = std::time::Instant::now();
                        highlight(lang, &line, state);
                        took = took.min(started.elapsed());
                        if took.as_secs_f64() < 1.0 {
                            break;
                        }
                    }
                    assert!(took.as_secs_f64() < 1.0, "{path} {unit}: {took:?}");
                }
            }
        }
    }
}
