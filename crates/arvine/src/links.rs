//! Pure detection of http and https links in terminal text. Indices are char positions.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// First char of the link.
    pub start: usize,
    /// One past the last char.
    pub end: usize,
    pub url: String,
}

const SCHEMES: [&str; 2] = ["https://", "http://"];

fn is_stop(ch: char) -> bool {
    ch.is_whitespace() || "<>\"'`".contains(ch)
}

fn starts_with_scheme(chars: &[char], at: usize) -> Option<usize> {
    SCHEMES.iter().find_map(|s| {
        let n = s.chars().count();
        let head: String = chars.get(at..at + n)?.iter().collect();
        head.eq_ignore_ascii_case(s).then_some(n)
    })
}

/// Drop sentence punctuation and closing brackets that have no opener inside the link.
fn trim_tail(chars: &[char], start: usize, mut end: usize) -> usize {
    while end > start {
        let last = chars[end - 1];
        let body = &chars[start..end];
        let count = |c: char| body.iter().filter(|x| **x == c).count();
        let unbalanced = |open: char| count(last) > count(open);
        let drop = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' => unbalanced('('),
            ']' => unbalanced('['),
            '}' => unbalanced('{'),
            _ => false,
        };
        if !drop {
            break;
        }
        end -= 1;
    }
    end
}

pub fn find_urls(line: &str) -> Vec<Link> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let Some(scheme_len) = starts_with_scheme(&chars, i) else {
            i += 1;
            continue;
        };
        let mut end = i + scheme_len;
        while end < chars.len() && !is_stop(chars[end]) {
            end += 1;
        }
        let end_trimmed = trim_tail(&chars, i, end);
        if end_trimmed > i + scheme_len {
            out.push(Link {
                start: i,
                end: end_trimmed,
                url: chars[i..end_trimmed].iter().collect(),
            });
        }
        i = end.max(i + 1);
    }
    out
}

/// The link covering char `idx`, if any.
pub fn link_at(line: &str, idx: usize) -> Option<Link> {
    find_urls(line)
        .into_iter()
        .find(|l| (l.start..l.end).contains(&idx))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(line: &str) -> Vec<String> {
        find_urls(line).into_iter().map(|l| l.url).collect()
    }

    #[test]
    fn finds_http_and_https_only() {
        assert_eq!(
            urls("see http://a.io and https://b.io/x?y=1#z now"),
            ["http://a.io", "https://b.io/x?y=1#z"]
        );
        assert!(urls("ftp://a.io file:///etc/passwd javascript:alert(1) mailto:a@b.c").is_empty());
    }

    #[test]
    fn trailing_punctuation_is_not_part_of_the_link() {
        assert_eq!(urls("go to https://a.io/x."), ["https://a.io/x"]);
        assert_eq!(urls("(https://a.io/x), ok"), ["https://a.io/x"]);
        assert_eq!(urls("really? https://a.io/p?!"), ["https://a.io/p"]);
        assert_eq!(urls("https://a.io/x;"), ["https://a.io/x"]);
    }

    #[test]
    fn balanced_parentheses_stay() {
        assert_eq!(
            urls("https://en.wikipedia.org/wiki/Rust_(language)"),
            ["https://en.wikipedia.org/wiki/Rust_(language)"]
        );
        assert_eq!(
            urls("(see https://en.wikipedia.org/wiki/Rust_(language))"),
            ["https://en.wikipedia.org/wiki/Rust_(language)"]
        );
    }

    #[test]
    fn quotes_and_angle_brackets_end_a_link() {
        assert_eq!(
            urls("<https://a.io/x> \"https://b.io\""),
            ["https://a.io/x", "https://b.io"]
        );
    }

    #[test]
    fn bare_scheme_is_not_a_link_and_scheme_is_case_insensitive() {
        assert!(urls("http:// https://.").is_empty());
        assert_eq!(urls("HTTPS://A.IO"), ["HTTPS://A.IO"]);
    }

    #[test]
    fn link_at_uses_char_positions_after_wide_text() {
        let line = "日本 https://a.io";
        let l = link_at(line, 4).expect("link");
        assert_eq!((l.start, l.end), (3, 15));
        assert_eq!(link_at(line, 1), None);
        assert_eq!(link_at(line, 99), None);
    }
}
