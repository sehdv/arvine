//! Tool-use feed: parse agent hook JSON into bounded, redacted barn entries.

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

const REDACTED: &str = "[redacted]";
const MAX_SUMMARY_BYTES: usize = 200;
const MAX_TOOL_BYTES: usize = 64;
/// Raw text handed to `redact` is cut here first so huge inputs stay cheap.
const MAX_RAW_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Requested,
    Ok,
    Failed,
    Unknown,
}

/// Built only through [`FeedEvent::new`], which redacts and bounds every text field, so a
/// field added later cannot reach the barn unfiltered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FeedEvent {
    pub tool: String,
    pub summary: String,
    pub outcome: Outcome,
    pub at_ms: u64,
    /// The agent's call id, shared by the Pre and Post events of one tool call.
    #[serde(rename = "id", skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
}

impl FeedEvent {
    /// The single finalizer: every text field is cut, redacted, one-lined and bounded here.
    fn new(
        tool: &str,
        raw_summary: &str,
        outcome: Outcome,
        at_ms: u64,
        raw_id: Option<&str>,
    ) -> Self {
        let clean = |raw: &str, max: usize| {
            let head = cut(raw, MAX_RAW_BYTES);
            let mut text = redact(head);
            // Half a word can be half a secret that no shape check knows, so a cut word goes.
            let inside = !head.ends_with(char::is_whitespace)
                && raw[head.len()..].starts_with(|c: char| !c.is_whitespace());
            if inside {
                match text.rfind(char::is_whitespace) {
                    Some(end) => text.truncate(end),
                    // Redaction can make the text short enough to show the cut end.
                    None if text != head || text.contains(REDACTED) => text = REDACTED.to_string(),
                    // Untouched, it is longer than any field, so the cut end is never shown.
                    None => {}
                }
            }
            let text = one_line(&text);
            cut(&text, max).to_string()
        };
        // An id that needed redaction is dropped: a masked id could merge two calls.
        let call_id = raw_id
            .map(|id| cut(id, MAX_ID_BYTES))
            .filter(|id| !id.is_empty() && redact(id) == *id && !id.contains(char::is_whitespace))
            .map(str::to_string);
        Self {
            tool: clean(tool, MAX_TOOL_BYTES),
            summary: clean(raw_summary, MAX_SUMMARY_BYTES),
            outcome,
            at_ms,
            call_id,
        }
    }
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

fn is_quote(c: char) -> bool {
    c == '"' || c == '\''
}

fn sensitive_name(name: &[char]) -> bool {
    let lower: String = name.iter().collect::<String>().to_lowercase();
    if matches!(lower.trim_start_matches('-'), "pass" | "passphrase" | "pwd") {
        return true;
    }
    [
        "key",
        "token",
        "secret",
        "password",
        "passwd",
        "auth",
        "session",
        "cookie",
        "credential",
        "private",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

fn sensitive_flag(name: &[char]) -> bool {
    let lower: String = name.iter().collect::<String>().to_lowercase();
    matches!(
        lower.as_str(),
        "auth" | "authorization" | "pass" | "passphrase" | "pwd"
    ) || ["key", "token", "secret", "password", "passwd", "bearer"]
        .iter()
        .any(|k| lower.contains(k))
}

fn skip_spaces(c: &[char], mut i: usize) -> usize {
    while i < c.len() && c[i].is_whitespace() {
        i += 1;
    }
    i
}

/// Skip whitespace and literal `\n`/`\r`/`\t` escape sequences (JSON-escaped newlines).
fn skip_ws_escapes(c: &[char], mut i: usize) -> usize {
    loop {
        match (c.get(i), c.get(i + 1)) {
            (Some(x), _) if x.is_whitespace() => i += 1,
            (Some('\\'), Some('n' | 'r' | 't')) => i += 2,
            _ => return i,
        }
    }
}

/// Line facts for an opener whose closer is missing: its block is the opener line plus the
/// following lines indented deeper. A diff's `+`/`-` column counts as indentation.
struct Blocks<'a> {
    line_of: Vec<usize>,
    indent: Vec<Option<usize>>,
    /// First later non-blank line indented no deeper than this one.
    next: Vec<usize>,
    /// End of each line's block.
    end: Vec<usize>,
    /// The `path:12:` prefix path of grep output, empty without one.
    path: Vec<&'a [char]>,
}

/// Splits `path:12:text` or `path-12-text` (rg/grep output) into path and text.
// shortcut: paths with spaces or quotes are not recognized, so their blocks end at the opener.
fn grep_prefix(line: &[char]) -> (&[char], &[char]) {
    let stop = line.iter().position(|&x| x.is_whitespace() || is_quote(x));
    for (i, &sep) in line.iter().enumerate().take(stop.unwrap_or(line.len())) {
        if i == 0 || !matches!(sep, ':' | '-') {
            continue;
        }
        let digits = line[i + 1..]
            .iter()
            .take_while(|x| x.is_ascii_digit())
            .count();
        if digits > 0 && line.get(i + 1 + digits) == Some(&sep) {
            return (&line[..i], &line[i + digits + 2..]);
        }
    }
    (&[], line)
}

impl<'a> Blocks<'a> {
    fn new(c: &'a [char]) -> Self {
        let mut line_of = Vec::with_capacity(c.len() + 1);
        let (mut indent, mut ends) = (Vec::new(), Vec::new());
        let mut start = 0;
        let mut path = Vec::new();
        for line in c.split(|&x| x == '\n') {
            let (file, text) = grep_prefix(line);
            path.push(file);
            let marker = usize::from(matches!(text.first(), Some('+' | '-')));
            let first = text[marker..].iter().position(|x| !x.is_whitespace());
            line_of.extend(std::iter::repeat_n(indent.len(), line.len() + 1));
            indent.push(first.map(|p| p + marker));
            ends.push(start + line.len() - usize::from(line.last() == Some(&'\r')));
            start += line.len() + 1;
        }
        let n = indent.len();
        let (mut next, mut end) = (vec![n; n], ends.clone());
        let mut open: Vec<usize> = Vec::new();
        // Last non-blank line before each line.
        let mut prev = Vec::with_capacity(n + 1);
        let mut last = 0;
        for (l, i) in indent.iter().enumerate() {
            prev.push(last);
            if i.is_some() {
                last = l;
            }
        }
        prev.push(last);
        for l in (0..n).rev() {
            if indent[l].is_none() {
                continue;
            }
            while open
                .last()
                .is_some_and(|&j| path[j] == path[l] && indent[j] > indent[l])
            {
                open.pop();
            }
            next[l] = open.last().copied().unwrap_or(n);
            end[l] = ends[prev[next[l]].max(l)];
            open.push(l);
        }
        Self {
            line_of,
            indent,
            next,
            end,
            path,
        }
    }

    fn end_of(&self, v: usize) -> usize {
        self.end[self.line_of[v]]
    }

    /// Whether a closer at `k` still belongs to the block opened at `v`.
    fn holds(&self, v: usize, k: usize) -> bool {
        let (open, close) = (self.line_of[v], self.line_of[k]);
        close == open
            || close < self.next[open]
            || (close == self.next[open]
                && self.path[close] == self.path[open]
                && self.indent[close] == self.indent[open])
    }
}

/// Where a value ends from every position, built once so repeated lookups cannot rescan.
struct Ends<'a> {
    c: &'a [char],
    bare: Vec<usize>,
    /// Closing quote, per quote kind (`"`, `'`); `escaped` wants one written as `\"`.
    quoted: [Vec<usize>; 2],
    escaped: [Vec<usize>; 2],
    bracket: Vec<usize>,
    cookie: Vec<usize>,
    colon: Vec<usize>,
    blocks: Blocks<'a>,
    /// Token shapes that will be hidden.
    tokens: Hidden,
}

/// Ranges that will be hidden, start to end, overlapping ones joined.
type Hidden = BTreeMap<usize, usize>;

/// Adds `s..e`, joined with what it overlaps; ranges that only touch keep a marker each.
fn hide(hidden: &mut Hidden, mut s: usize, mut e: usize) {
    while let Some((&a, &b)) = hidden.range(..e).next_back() {
        if b <= s {
            break;
        }
        hidden.remove(&a);
        (s, e) = (s.min(a), e.max(b));
    }
    hidden.insert(s, e);
}

/// For every index, the first position at or after it where the scan stops, else `len`.
/// `step` says how far to move from a position, 0 meaning stop there.
fn scan(len: usize, step: impl Fn(usize) -> usize) -> Vec<usize> {
    let mut end = vec![len; len + 1];
    for k in (0..len).rev() {
        end[k] = match step(k) {
            0 => k,
            n => end[(k + n).min(len)],
        };
    }
    end
}

impl<'a> Ends<'a> {
    fn new(c: &'a [char], tokens: Hidden) -> Self {
        let n = c.len();
        let bare = scan(n, |k| match c[k] {
            x if x.is_whitespace() || is_quote(x) || matches!(x, '&' | ';') => 0,
            '\\' if matches!(c.get(k + 1), None | Some('"' | '\'')) => 0,
            // An escaped line break ends a value, unless a token starts at its letter: after the
            // first pass a marker stands there, and the value goes on.
            '\\' if matches!(c[k + 1], 'n' | 'r' | 't') && !tokens.contains_key(&(k + 1)) => 0,
            '\\' => 2,
            _ => 1,
        });
        let quoted = ['"', '\''].map(|q| {
            scan(n, |k| match c[k] {
                x if x == q => 0,
                '\\' => 2,
                _ => 1,
            })
        });
        // Exactly one backslash before the quote.
        let escaped = ['"', '\''].map(|q| {
            scan(n, |k| {
                usize::from(
                    !(c[k] == q && k >= 1 && c[k - 1] == '\\' && (k < 2 || c[k - 2] != '\\')),
                )
            })
        });
        let mut bracket = vec![n; n];
        let mut open = Vec::new();
        for (k, &x) in c.iter().enumerate() {
            if x == '{' || x == '[' {
                open.push(k);
            } else if x == '}' || x == ']' {
                if let Some(o) = open.pop() {
                    bracket[o] = k + 1;
                }
            }
        }
        let cookie = scan(n, |k| {
            usize::from(!(is_quote(c[k]) || matches!(c[k], '\n' | '\\')))
        });
        let colon = scan(n, |k| usize::from(c[k] != ':'));
        Self {
            c,
            bare,
            quoted,
            escaped,
            bracket,
            cookie,
            colon,
            blocks: Blocks::new(c),
            tokens,
        }
    }

    /// End (exclusive) of a value starting at `v`: quoted, bracketed or a bare word. An
    /// unclosed one runs to the end of the text.
    fn value_range(&self, v: usize) -> (usize, usize) {
        self.value_range_in(v, false, false)
    }

    /// `escaped` means the text is itself inside a JSON string, so its own quotes appear as `\"`.
    /// `limited` keeps a quoted or bracketed value inside its indented block; only layouts with
    /// space before the separator and typed declarations may ask for it.
    fn value_range_in(&self, v: usize, escaped: bool, limited: bool) -> (usize, usize) {
        let c = self.c;
        let Some(&first) = c.get(v) else {
            return (v, v);
        };
        if is_quote(first) {
            let q = usize::from(first == '\'');
            // The backslash before the closing quote cannot be the opening quote itself.
            let k = if escaped {
                self.escaped[q][(v + 2).min(c.len())]
            } else {
                self.quoted[q][v + 1]
            };
            let end = if k >= c.len() && limited {
                self.blocks.end_of(v).max(v + 1)
            } else if k >= c.len() {
                c.len()
            } else {
                k - usize::from(escaped)
            };
            return (v + 1, end);
        }
        if first == '{' || first == '[' {
            let e = self.bracket[v];
            let closed = e > v && e <= c.len() && matches!(c[e - 1], '}' | ']');
            if !limited || closed && self.blocks.holds(v, e - 1) {
                return (v, e);
            }
            return (v, self.blocks.end_of(v));
        }
        (v, self.bare[v])
    }
}

fn word_eq(c: &[char], s: usize, e: usize, w: &str) -> bool {
    e - s == w.len()
        && c[s..e]
            .iter()
            .zip(w.chars())
            .all(|(x, y)| x.eq_ignore_ascii_case(&y))
}

/// `NAME=value`, `NAME: value`, `"NAME":"value"` where NAME looks like a secret.
fn assignment_ranges(ends: &Ends, out: &mut Vec<(usize, usize)>, typed: &mut Vec<usize>) {
    let c = ends.c;
    for i in 0..c.len() {
        if c[i] != '=' && c[i] != ':' {
            continue;
        }
        // Back over quotes, whitespace and escaped whitespace: `"name" = value`.
        let mut end = i;
        let mut spaced = false;
        while end > 0 {
            let x = c[end - 1];
            if is_quote(x) || x == '\\' || x.is_whitespace() {
                spaced |= x.is_whitespace();
                end -= 1;
            } else if matches!(x, 'n' | 'r' | 't') && end >= 2 && c[end - 2] == '\\' {
                spaced = true;
                end -= 2;
            } else {
                break;
            }
        }
        let mut start = end;
        while start > 0 && is_name(c[start - 1]) {
            start -= 1;
        }
        if start == end || !sensitive_name(&c[start..end]) {
            continue;
        }
        let mut v = skip_ws_escapes(c, i + 1);
        let lname: String = c[start..end].iter().collect::<String>().to_lowercase();
        if (lname == "cookie" || lname == "set-cookie")
            && !is_quote(c.get(v).copied().unwrap_or(' '))
        {
            let e = ends.cookie[v];
            if e > v {
                out.push((v, e));
            }
            continue;
        }
        // The rest of `==`, `:=` or `=>` is not the value.
        while matches!(c.get(v), Some('=' | '>')) {
            let e = ends.bare[v];
            if !c[v..e].iter().all(|x| matches!(x, '=' | '>')) {
                break;
            }
            out.push((v, e));
            v = skip_ws_escapes(c, e);
        }
        if c[i] == ':' {
            typed.push(v);
        }
        let mut escaped = false;
        while c.get(v) == Some(&'\\') {
            v += 1;
            escaped = true;
        }
        let (mut s, mut e) = ends.value_range_in(v, escaped, spaced);
        if !is_quote(c.get(v).copied().unwrap_or(' ')) && e > s {
            for scheme in ["bearer", "basic", "token"] {
                if word_eq(c, s, e, scheme) {
                    v = skip_ws_escapes(c, e);
                    (s, e) = ends.value_range_in(v, escaped, spaced);
                    break;
                }
            }
        }
        if e > s {
            out.push((s, e));
        }
    }
}

/// Whether `head` ends in a capitalised path (`pkg.Creds`, `Vec::<u8>`), so a `{` after it opens a
/// composite literal and not a body.
fn ends_in_type(head: &[char]) -> bool {
    let mut e = head.len();
    while e > 0 && head[e - 1].is_whitespace() {
        e -= 1;
    }
    let mut angle = 0_usize;
    while e > 0 && (angle > 0 || head[e - 1] == '>') {
        angle += usize::from(head[e - 1] == '>');
        angle = angle.saturating_sub(usize::from(head[e - 1] == '<'));
        e -= 1;
    }
    let path = head[..e].iter().rev();
    let last = path
        .take_while(|&&x| is_name(x) || x == ':')
        .collect::<Vec<_>>();
    let last = last
        .split(|&&x| x == '.' || x == ':')
        .find(|s| !s.is_empty());
    last.and_then(|s| s.last())
        .is_some_and(|x| x.is_uppercase())
}

/// Whether the first non-blank line after the newline at `i` is indented deeper than the line of
/// `v` and starts with an operator.
fn continued(c: &[char], v: usize, i: usize) -> bool {
    let next = skip_spaces(c, i);
    let indent = |at: usize| {
        let start = c[..at]
            .iter()
            .rposition(|&x| x == '\n')
            .map_or(0, |p| p + 1);
        c[start..at]
            .iter()
            .take_while(|x| x.is_whitespace())
            .count()
    };
    c.get(next).is_some_and(|&x| "|?+.&,-*/%^:".contains(x)) && indent(next) > indent(v)
}

/// Where an unquoted default starting at `v` ends: a `,` `)` `;` or spaced `{` outside its own
/// brackets, or the line's end. `None` if it goes on: a bracket or quote still open, a trailing
/// operator, or a continuation line.
fn expr_end(c: &[char], v: usize) -> Option<usize> {
    // Angles are counted apart so the `>` of `->` or `a > b` closes no paren.
    let (mut depth, mut angle) = (0_usize, 0_usize);
    let mut quote = None;
    let mut i = v;
    while i < c.len() && c[i] != '\n' {
        // Bounded so repeated `key:` stays linear; a longer one goes with its block.
        if i - v >= 1000 {
            return None;
        }
        let x = c[i];
        if let Some(q) = quote {
            if x == '\\' && i + 1 < c.len() {
                i += 1;
            } else if x == q {
                quote = None;
            }
        } else {
            match x {
                ',' | ')' | ';' if depth == 0 && angle == 0 => break,
                // A glued brace (`Creds{`) or one after a type is the expression's own.
                '{' if depth == 0
                    && angle == 0
                    && c[i - 1].is_whitespace()
                    && !ends_in_type(&c[v..i]) =>
                {
                    break;
                }
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                '<' => angle += 1,
                '>' => angle = angle.saturating_sub(1),
                _ if is_quote(x) => quote = Some(x),
                _ => {}
            }
        }
        i += 1;
    }
    let mut e = i;
    while e > v && c[e - 1].is_whitespace() {
        e -= 1;
    }
    let at_line_end = i >= c.len() || c[i] == '\n';
    let goes_on = at_line_end && (e > v && "\\+-*/%|&?.=".contains(c[e - 1]) || continued(c, v, i));
    (depth == 0 && angle == 0 && quote.is_none() && !goes_on).then_some(e)
}

/// The value of `name: Type = value`, where `t` starts the type. The `=` is not the name's if an
/// unbalanced `,` `)` or `;` comes first. A value that is not quoted or bracketed is an
/// expression; only one left open (`Some(`) goes with its whole block.
fn typed_value(ends: &Ends, mut t: usize, hidden: &Hidden) -> Option<(usize, usize)> {
    let c = ends.c;
    // Bounded so repeated `key:` stays linear.
    let mut limit = t + 200;
    let mut depth = 0_usize;
    while t < limit.min(c.len()) {
        // What will be hidden counts as its marker, so a second pass reads the same.
        if let Some((&s, &e)) = hidden.range(..=t).next_back().filter(|(_, &e)| e > t) {
            let cost = if s < t {
                (e - t).min(REDACTED.len())
            } else {
                REDACTED.len()
            };
            limit = (limit + (e - t)).saturating_sub(cost);
            t = e;
            continue;
        }
        if matches!(c[t], ',' | ')') && depth == 0 {
            return None;
        }
        depth += usize::from(matches!(c[t], '(' | '[' | '<'));
        depth = depth.saturating_sub(usize::from(matches!(c[t], ')' | ']' | '>')));
        match (c[t], c.get(t + 1)) {
            // The arrow's `>` closes nothing.
            ('=', Some('>')) => t += 2,
            ('=', Some('=')) => return None,
            ('=', _) => break,
            // `[u8; 32]`
            (';', _) if depth > 0 => t += 1,
            (x, _) if x.is_alphanumeric() || " \t_.:<>[](),&'|?*".contains(x) => t += 1,
            _ => return None,
        }
    }
    if t >= limit.min(c.len()) {
        return None;
    }
    let v = skip_ws_escapes(c, t + 1);
    let (s, e) = match c.get(v) {
        // Go's `[]byte("x")`: the empty brackets are a type, not the value.
        Some('[') if c.get(v + 1) == Some(&']') => (v, ends.blocks.end_of(v)),
        Some(&x) if is_quote(x) || x == '{' || x == '[' => ends.value_range_in(v, false, true),
        Some(_) => (v, expr_end(c, v).unwrap_or_else(|| ends.blocks.end_of(v))),
        None => return None,
    };
    (e > s).then_some((s, e))
}

/// Go's `var password string = "x"`: the name and type have no `:` between them.
fn go_ranges(ends: &Ends, typed: &mut Vec<usize>) {
    let c = ends.c;
    for w in words(c).windows(3) {
        let [(ks, ke), (s, e), (t, _)] = [w[0], w[1], w[2]];
        if (word_eq(c, ks, ke, "var") || word_eq(c, ks, ke, "const"))
            && c[s..e].iter().all(|&x| is_name(x))
            && sensitive_name(&c[s..e])
            && !matches!(c[t], '=' | ':')
        {
            typed.push(t);
        }
    }
}

/// A secret-like flag followed by its value (`--token abc`).
fn flag_ranges(ends: &Ends, out: &mut Vec<(usize, usize)>) {
    let c = ends.c;
    let mut i = 0;
    while i < c.len() {
        let at_word = i == 0 || c[i - 1].is_whitespace();
        if at_word && c[i] == '-' && c.get(i + 1) == Some(&'-') {
            let mut e = i + 2;
            while e < c.len() && is_name(c[e]) {
                e += 1;
            }
            if e > i + 2
                && sensitive_flag(&c[i + 2..e])
                && c.get(e).is_none_or(|x| x.is_whitespace())
            {
                let v = skip_spaces(c, e);
                let (s, ve) = ends.value_range(v);
                if ve > s {
                    out.push((s, ve));
                }
            }
            i = e;
        } else {
            i += 1;
        }
    }
}

/// `scheme://user:pass@host`: the whole userinfo pair goes.
fn userinfo_ranges(c: &[char], out: &mut Vec<(usize, usize)>) {
    let mut i = 0;
    while i + 2 < c.len() {
        if c[i] == ':' && c[i + 1] == '/' && c[i + 2] == '/' {
            let s = i + 3;
            let end = c[s..]
                .iter()
                .position(|&x| {
                    x.is_whitespace() || is_quote(x) || matches!(x, '/' | '?' | '#' | '\\')
                })
                .map_or(c.len(), |p| s + p);
            if let Some(at) = c[s..end].iter().rposition(|&x| x == '@') {
                let info: String = c[s..s + at].iter().collect();
                if at > 0
                    && (info.contains(':') || Tail::new(&info).shaped(&info) || tokenish(&info))
                {
                    out.push((s, s + at));
                }
            }
            i = end.max(i + 1);
        } else {
            i += 1;
        }
    }
}

fn words(c: &[char]) -> Vec<(usize, usize)> {
    let mut w = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if c[i].is_whitespace() {
            i += 1;
            continue;
        }
        let s = i;
        while i < c.len() && !c[i].is_whitespace() {
            i += 1;
        }
        w.push((s, i));
    }
    w
}

/// Short flags that carry credentials only for specific programs, plus `-u user:pass`.
fn short_flag_ranges(ends: &Ends, out: &mut Vec<(usize, usize)>) {
    let c = ends.c;
    let mut seen: HashSet<String> = HashSet::new();
    for (s, e) in words(c) {
        let raw: String = c[s..e].iter().collect();
        if matches!(raw.as_str(), "&&" | "||" | "|" | ";") {
            seen.clear();
            continue;
        }
        let word = raw.trim_start_matches(|x| is_quote(x) || x == '(' || x == '\\');
        let has = |names: &[&str]| names.iter().any(|&n| seen.contains(n));
        let next = |from: usize| skip_spaces(c, from);
        if word == "-u" || word == "--user" {
            let (vs, ve) = ends.value_range(next(e));
            if ends.colon[vs] < ve {
                out.push((vs, ve));
            }
        } else if word == "-p"
            && ((has(&["login"]) && has(&["docker", "podman"])) || has(&["sshpass"]))
        {
            let (vs, ve) = ends.value_range(next(e));
            if ve > vs {
                out.push((vs, ve));
            }
        } else if word.len() > 2
            && word.starts_with("-p")
            && !word.starts_with("--")
            && has(&["mysql", "mysqldump", "mariadb", "mariadb-dump", "sshpass"])
        {
            let off = raw.len() - word.len() + 2;
            let start = s + raw[..off].chars().count();
            let (vs, ve) = ends.value_range(start);
            if ve > vs {
                out.push((vs, ve));
            }
        }
        if has(&["configure"]) && has(&["set"]) && sensitive_name(&word.chars().collect::<Vec<_>>())
        {
            let (vs, ve) = ends.value_range(next(e));
            if ve > vs {
                out.push((vs, ve));
            }
        }
        seen.insert(
            word.trim_end_matches(|x| is_quote(x) || x == ';')
                .to_string(),
        );
    }
}

/// A long key-looking word: URL-safe characters, with both letters and digits.
fn tokenish(w: &str) -> bool {
    w.chars().count() >= 32
        && w.chars()
            .all(|x| x.is_ascii_alphanumeric() || matches!(x, '_' | '-' | '+' | '/' | '=' | '.'))
        && w.chars().any(|x| x.is_ascii_digit())
        && w.chars().any(|x| x.is_ascii_alphabetic())
}

/// A long token-looking word right after an auth-ish word (`authorization <hex>`).
fn long_after_auth_ranges(c: &[char], out: &mut Vec<(usize, usize)>) {
    let mut prev_auth = false;
    for (s, e) in words(c) {
        let raw: String = c[s..e].iter().collect();
        let word = raw.trim_matches(|x: char| is_quote(x) || matches!(x, ',' | ';' | ')' | '('));
        if prev_auth && tokenish(word) {
            out.push((s, e));
        }
        let lower = word.trim_end_matches(':').to_lowercase();
        prev_auth = [
            "auth", "bearer", "token", "apikey", "api-key", "secret", "password", "passwd",
            "basic", "key",
        ]
        .iter()
        .any(|k| lower.contains(k));
    }
}

/// Collects the known credential shapes, and where each bare `bearer` word ends.
fn token_ranges(c: &[char], tokens: &mut Vec<(usize, usize)>, bearers: &mut Vec<usize>) {
    let mut i = 0;
    while i < c.len() {
        if !is_name(c[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < c.len() && is_name(c[i]) {
            i += 1;
        }
        let run: String = c[start..i].iter().collect();
        if run.eq_ignore_ascii_case("bearer") {
            bearers.push(i);
        }
        run_ranges(&run, start, i, tokens);
    }
}

/// Byte positions where a token can start. Only ASCII letters and digits are part of a token:
/// one before the start makes this the inside of a word (`task-` holds `sk-`).
fn token_starts(w: &str) -> impl Iterator<Item = usize> + '_ {
    w.char_indices().map(|(p, _)| p).filter(|&p| {
        !w[..p]
            .chars()
            .next_back()
            .is_some_and(|x| x.is_ascii_alphanumeric())
    })
}

/// Byte position of the first match that hides the rest of the run.
fn first_match(run: &str) -> Option<usize> {
    let tail = Tail::new(run);
    let mut before = None;
    for (p, x) in run.char_indices() {
        let w = &run[p..];
        let found = match before.replace(x) {
            Some(b) if b.is_ascii_alphanumeric() => tail.glued(w),
            Some(b) if b.is_alphanumeric() => tail.glued(w) || (tail.shaped(w) && !short_gh(w)),
            _ => tail.shaped(w),
        };
        if found {
            return Some(p);
        }
    }
    None
}

/// The credential shapes in one run of name characters, which covers `start..end` of the text.
fn run_ranges(run: &str, start: usize, end: usize, out: &mut Vec<(usize, usize)>) {
    let first = out.len();
    if let Some(p) = first_match(run) {
        out.push((start + run[..p].chars().count(), end));
    }
    // A body has ASCII only, so such a token also ends at the first other letter or digit.
    let mut at = start;
    for part in run.split_inclusive(|x: char| !x.is_ascii()) {
        // ASCII, so its byte positions are character positions.
        let piece = part.trim_end_matches(|x: char| !x.is_ascii());
        let tail = Tail::new(piece);
        if let Some(p) = token_starts(piece).find(|&p| tail.body_shaped(&piece[p..])) {
            out.push((at + p, at + piece.len()));
        }
        at += part.chars().count();
    }
    // A second pass reads what stays before the first marker as a run of its own, where a later
    // letter no longer stops a shape. Read it that way now; its match joins the same marker.
    let Some(cut) = out[first..].iter().map(|r| r.0).min() else {
        return;
    };
    let head: String = run.chars().take(cut - start).collect();
    if let Some(p) = first_match(&head) {
        let from = start + head[..p].chars().count();
        for range in out[first..].iter_mut().filter(|r| r.0 == cut) {
            range.0 = from;
        }
    }
}

const GH_PREFIXES: [&str; 5] = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"];

/// Directly after a letter outside ASCII, a `gh?_` prefix counts only with a body that looks like
/// one, 12 letters and digits in a row, so that names such as "ghr_count_2024" stay.
fn short_gh(w: &str) -> bool {
    GH_PREFIXES.iter().any(|p| {
        w.strip_prefix(p).is_some_and(|b| {
            !b.as_bytes()
                .get(..12)
                .is_some_and(|t| t.iter().all(u8::is_ascii_alphanumeric))
        })
    })
}

/// Facts about a run, shared by all its suffixes so each shape check stays cheap.
struct Tail {
    len: usize,
    /// Longest suffix (bytes) made only of secret-body characters.
    clean: usize,
    /// Shortest suffix (bytes) holding a digit.
    digit: usize,
    dots: Vec<usize>,
}

/// Whether `w` has at least `n` characters, without counting all of them.
fn at_least(w: &str, n: usize) -> bool {
    w.chars().nth(n - 1).is_some()
}

impl Tail {
    fn new(run: &str) -> Self {
        let len = run.len();
        Self {
            len,
            clean: run
                .char_indices()
                .rfind(|&(_, x)| !(x.is_ascii_alphanumeric() || matches!(x, '_' | '-' | '.' | '=')))
                .map_or(len, |(i, x)| len - i - x.len_utf8()),
            digit: run
                .rfind(|x: char| x.is_ascii_digit())
                .map_or(usize::MAX, |i| len - i),
            dots: run.match_indices('.').map(|(i, _)| i).collect(),
        }
    }

    /// `prefix` followed by a URL-safe body of at least `min_body` characters with a digit.
    fn body_secret(&self, w: &str, prefix: &str, min_body: usize) -> bool {
        w.strip_prefix(prefix).is_some_and(|b| {
            at_least(b, min_body) && b.len() <= self.clean && b.len() >= self.digit
        })
    }

    /// Three non-empty dot-separated parts at the start of the suffix `w`.
    fn jwt_parts(&self, w: &str) -> bool {
        let from = self.len - w.len();
        let i = self.dots.partition_point(|&d| d < from);
        match self.dots.get(i..i + 2) {
            Some(&[a, b]) => {
                a > from && b > a + 1 && b + 1 < self.len && self.dots.get(i + 2) != Some(&(b + 1))
            }
            _ => false,
        }
    }

    /// The stricter check for a suffix `w` right after a letter or digit, where the short prefixes
    /// are part of ordinary words ("task-list-2024"): only shapes no word or identifier has.
    fn glued(&self, w: &str) -> bool {
        let alnum = |b: &[u8]| b.iter().all(u8::is_ascii_alphanumeric);
        let digit = |b: &[u8]| b.iter().any(u8::is_ascii_digit);
        let body = |b: &[u8]| {
            b.get(..20).is_some_and(|t| {
                t.iter()
                    .all(|&x| x.is_ascii_alphanumeric() || matches!(x, b'_' | b'-' | b'.'))
            })
        };
        // shortcut: a gh?_ or npm_ token right after an ASCII letter or digit stays unmasked when
        // letters or digits, ASCII or not, are stuck to its end; loosen the exact length only if
        // such text turns up.
        let exact = |p: &str, n: usize| {
            w.strip_prefix(p).is_some_and(|b| {
                b.as_bytes().get(..n).is_some_and(|t| {
                    alnum(t) && digit(t) && !b[n..].starts_with(char::is_alphanumeric)
                })
            })
        };
        ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "npm_"]
            .iter()
            .any(|p| exact(p, 36))
            // A refresh token has 76.
            || exact("ghr_", 76)
            || w.strip_prefix("github_pat_")
                .and_then(|b| b.as_bytes().get(..82))
                .is_some_and(|t| {
                    alnum(&t[..22]) && t[22] == b'_' && alnum(&t[23..]) && digit(t)
                })
            // shortcut: right after an ASCII letter or digit and with a letter outside ASCII later
            // in the run, the digit must be among the first 20; track where each stretch ends if a
            // longer token needs more.
            || self.body_secret(w, "glpat-", 20)
            || w.strip_prefix("glpat-")
                .and_then(|b| b.as_bytes().get(..20))
                .is_some_and(|t| body(t) && digit(t))
            // The kind ("api03-"): a known name and 2 digits.
            // shortcut: a key of a new kind stays unmasked when glued; add the kind when
            // Anthropic issues one.
            || w.strip_prefix("sk-ant-").is_some_and(|b| {
                ["api", "admin", "oat", "ort", "sid"]
                    .iter()
                    .filter_map(|k| b.strip_prefix(k))
                    .any(|b| {
                        matches!(b.as_bytes(), [x, y, b'-', rest @ ..]
                            if x.is_ascii_digit() && y.is_ascii_digit() && body(rest))
                    })
            })
    }

    /// Whether `w`, a suffix of the run, has a shape whose body must be all secret characters.
    fn body_shaped(&self, w: &str) -> bool {
        [
            ("github_pat_", 20),
            ("glpat-", 16),
            ("npm_", 30),
            ("pypi-", 30),
            ("sk_", 24),
            ("SG.", 30),
            ("xapp-", 10),
            ("hf_", 30),
            ("dop_v1_", 30),
            ("ya29.", 30),
        ]
        .iter()
        .any(|(p, m)| self.body_secret(w, p, *m))
            || [
                "sk_live_", "sk_test_", "pk_live_", "pk_test_", "rk_live_", "rk_test_",
            ]
            .iter()
            .any(|p| self.body_secret(w, p, 10))
    }

    /// Whether `w`, a suffix of the run, has a known credential shape.
    fn shaped(&self, w: &str) -> bool {
        self.body_shaped(w)
            || (w.starts_with("sk-") && at_least(w, 10))
            || (GH_PREFIXES.iter().any(|p| w.starts_with(p)) && at_least(w, 12))
            || (w.starts_with("AIza") && at_least(w, 20))
            || (["AKIA", "ASIA"].iter().any(|p| w.starts_with(p))
                && at_least(w, 20)
                && w.chars()
                    .take(20)
                    .all(|x| x.is_ascii_uppercase() || x.is_ascii_digit()))
            || (w.starts_with("xox")
                && w.chars().nth(3).is_some_and(|x| "baprs".contains(x))
                && w.chars().nth(4) == Some('-')
                && at_least(w, 10))
            || (w.starts_with("eyJ") && at_least(w, 20) && self.jwt_parts(w))
    }
}

/// Whole `-----BEGIN ...-----` through `-----END ...-----` blocks (or to the end if unterminated).
fn pem_ranges(c: &[char], out: &mut Vec<(usize, usize)>) {
    let find = |from: usize, pat: &str| -> Option<usize> {
        let p: Vec<char> = pat.chars().collect();
        (from..c.len().saturating_sub(p.len() - 1)).find(|&i| c[i..i + p.len()] == p[..])
    };
    let mut i = 0;
    while let Some(b) = find(i, "-----BEGIN ") {
        let end = find(b + 11, "-----END ")
            .and_then(|e| find(e + 9, "-----").map(|t| t + 5))
            .unwrap_or(c.len());
        out.push((b, end));
        i = end.max(b + 1);
    }
}

/// Replace credential values in `input` with `[redacted]`. Text that mentions a credentials file
/// is replaced whole.
pub fn redact(input: &str) -> String {
    let lower = input.to_lowercase();
    if lower.contains("auth.json") || lower.contains(".credentials.json") {
        return REDACTED.to_string();
    }
    redact_output(input)
}

/// [`redact`] for command output: a credentials file name alone does not blank the text.
pub fn redact_output(input: &str) -> String {
    let c: Vec<char> = input.chars().collect();
    let (mut found, mut bearers) = (Vec::new(), Vec::new());
    token_ranges(&c, &mut found, &mut bearers);
    let mut tokens = Hidden::new();
    for (s, e) in found {
        hide(&mut tokens, s, e);
    }
    let mut ranges: Vec<_> = tokens.iter().map(|(&s, &e)| (s, e)).collect();
    let ends = Ends::new(&c, tokens);
    for i in bearers {
        let (s, e) = ends.value_range(skip_spaces(&c, i));
        if e > s {
            ranges.push((s, e));
        }
    }
    let mut typed = Vec::new();
    pem_ranges(&c, &mut ranges);
    assignment_ranges(&ends, &mut ranges, &mut typed);
    go_ranges(&ends, &mut typed);
    flag_ranges(&ends, &mut ranges);
    userinfo_ranges(&c, &mut ranges);
    short_flag_ranges(&ends, &mut ranges);
    long_after_auth_ranges(&c, &mut ranges);
    // A typed value is looked for past the tokens, and once more past everything that will be
    // hidden, which is what a second pass sees.
    typed.sort_unstable();
    for &t in &typed {
        ranges.extend(typed_value(&ends, t, &ends.tokens));
    }
    let mut hidden = Hidden::new();
    for &(s, e) in &ranges {
        hide(&mut hidden, s, e);
    }
    // In text order, so that a later start sees what an earlier one found.
    for &t in &typed {
        if let Some((s, e)) = typed_value(&ends, t, &hidden) {
            hide(&mut hidden, s, e);
            ranges.push((s, e));
        }
    }
    ranges.sort_unstable();
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;
    for (s, e) in ranges {
        if e <= pos {
            continue;
        }
        // A range that overlaps the one before goes under the same marker.
        if s >= pos {
            out.extend(&c[pos..s]);
            out.push_str(REDACTED);
        }
        pos = e;
    }
    out.extend(&c[pos..]);
    out
}

fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn first<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| v.get(*k)).filter(|x| !x.is_null())
}

const NOISE_ARGS: [&str; 2] = ["toolSummary", "WaitMsBeforeAsync"];

/// Arg keys that carry file or message bodies: only their size is ever shown.
const FREE_TEXT_KEYS: [&str; 16] = [
    "content",
    "contents",
    "new_string",
    "old_string",
    "newstring",
    "oldstring",
    "text",
    "body",
    "data",
    "file_text",
    "patch",
    "diff",
    "stdin",
    "input_text",
    "prompt",
    "message",
];

/// String values longer than this are shown as a size, never as a prefix.
const MAX_ARG_VALUE_BYTES: usize = 200;

fn size_only(t: &str) -> String {
    format!("<{} bytes>", t.len())
}

/// Decoded `key=value` text for args with no known summary key. Secret-named keys are masked
/// here by structure; the text is redacted again by `FeedEvent::new`.
fn render_args(prefix: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o.iter().filter(|(k, _)| !NOISE_ARGS.contains(&k.as_str())) {
                let name = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                if sensitive_name(&k.chars().collect::<Vec<_>>()) {
                    out.push(format!("{name}={REDACTED}"));
                } else if FREE_TEXT_KEYS.contains(&k.to_lowercase().as_str()) {
                    if let Value::String(t) = x {
                        out.push(format!("{name}={}", size_only(t)));
                    }
                } else {
                    render_args(&name, x, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| render_args(prefix, x, out)),
        Value::String(t) if t.len() > MAX_ARG_VALUE_BYTES && prefix.is_empty() => {
            out.push(size_only(t));
        }
        Value::String(t) if t.len() > MAX_ARG_VALUE_BYTES => {
            out.push(format!("{prefix}={}", size_only(t)));
        }
        Value::String(t) if prefix.is_empty() => out.push(t.clone()),
        Value::String(t) => out.push(format!("{prefix}={t}")),
        Value::Null => {}
        other if prefix.is_empty() => out.push(other.to_string()),
        other => out.push(format!("{prefix}={other}")),
    }
}

/// Raw (unredacted) summary text; `FeedEvent::new` is the only place it is cleaned.
fn summarize(input: &Value) -> String {
    let known = [
        "command",
        "cmd",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "description",
        "CommandLine",
        "TargetFile",
        "AbsolutePath",
        "SearchPath",
        "Query",
        "Url",
        "File",
        "DirectoryPath",
        "Pattern",
    ];
    let raw = known
        .iter()
        .find_map(|k| {
            input
                .get(*k)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .map_or_else(
            || {
                let mut parts = Vec::new();
                render_args("", input, &mut parts);
                parts.join(" ")
            },
            str::to_string,
        );
    raw
}

fn failed(resp: &Value) -> bool {
    let Some(o) = resp.as_object() else {
        return false;
    };
    let flag = |k: &str| o.get(k).and_then(Value::as_bool);
    flag("is_error") == Some(true)
        || flag("isError") == Some(true)
        || flag("success") == Some(false)
        || o.get("error")
            .is_some_and(|e| !e.is_null() && e != &Value::Bool(false))
        || ["exit_code", "exitCode", "code"]
            .iter()
            .any(|k| o.get(*k).and_then(Value::as_i64).is_some_and(|n| n != 0))
}

const MAX_ID_BYTES: usize = 128;

fn call_id(v: &Value) -> Option<String> {
    let id = match first(
        v,
        &[
            "tool_use_id",
            "toolUseId",
            "call_id",
            "callId",
            "tool_call_id",
            "toolCallId",
            "id",
        ],
    )? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let id = cut(&id, MAX_ID_BYTES);
    (!id.is_empty()).then(|| id.to_string())
}

/// Parse an agent hook payload (Claude, Codex or Agy shaped) into a feed event.
pub fn parse_hook(json: &str) -> Option<FeedEvent> {
    let v: Value = serde_json::from_str(json).ok()?;
    if !v.is_object() {
        return None;
    }
    // Some agents nest the call as `toolCall: {name, id, args}`; top-level keys are the fallback.
    let tc = v.get("toolCall").filter(|t| t.is_object());
    let pick = |keys: &[&str]| tc.and_then(|t| first(t, keys)).or_else(|| first(&v, keys));
    let tool = pick(&["tool_name", "toolName", "name"])?.as_str()?;
    if tool.trim().is_empty() {
        return None;
    }
    let summary = pick(&["tool_input", "toolInput", "input", "arguments", "args"])
        .map(summarize)
        .unwrap_or_default();
    let event = first(
        &v,
        &["hook_event_name", "hookEventName", "event", "eventName"],
    )
    .and_then(Value::as_str)
    .unwrap_or("");
    let nested = tc.is_some();
    let error_text = v
        .get("error")
        .and_then(Value::as_str)
        .is_some_and(|e| !e.trim().is_empty());
    // A string response is never copied, only counted as success.
    let outcome = match first(&v, &["tool_response", "tool_result", "result"]) {
        _ if nested && error_text => Outcome::Failed,
        Some(r) if failed(r) => Outcome::Failed,
        Some(_) => Outcome::Ok,
        None if event.contains("Pre") => Outcome::Requested,
        None if nested && event.contains("Post") => Outcome::Ok,
        None => Outcome::Unknown,
    };
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let id = tc.and_then(call_id).or_else(|| call_id(&v));
    Some(FeedEvent::new(
        tool,
        &summary,
        outcome,
        at_ms,
        id.as_deref(),
    ))
}

/// Compact JSON for the barn value; fields are pre-bounded so it stays under 4 KiB.
pub fn to_value(event: &FeedEvent) -> String {
    serde_json::to_string(event).unwrap_or_default()
}

pub fn entry_key(pane: &str, seq: u64) -> String {
    format!("feed/{pane}/{seq:010}")
}
