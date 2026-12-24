use std::io::BufRead;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OscEvent {
    Notification {
        title: Option<String>,
        body: String,
    },
    Title(String),
    /// OSC 7 working-directory report, decoded to a plain path.
    Cwd(String),
}

enum State {
    Normal,
    Esc,
    Osc,
    OscEsc,
}

/// Streaming OSC 9 / 99 / 777 / 0 / 2 terminal escape parser.
/// Safe across arbitrary PTY read chunk boundaries.
pub struct OscParser {
    state: State,
    buf: Vec<u8>,
}

const MAX_OSC_LEN: usize = 8192;
const ESC: u8 = 0x1b;

impl Default for OscParser {
    fn default() -> Self {
        Self::new()
    }
}

impl OscParser {
    pub fn new() -> Self {
        Self {
            state: State::Normal,
            buf: Vec::new(),
        }
    }

    pub fn feed(&mut self, mut bytes: &[u8]) -> Vec<OscEvent> {
        let mut events = Vec::new();
        while let Some((&b, tail)) = bytes.split_first() {
            let chunk = bytes;
            bytes = tail;
            match self.state {
                State::Normal => {
                    // Only ESC leaves this state (the 8-bit OSC byte 0x9D is
                    // not a start: in UTF-8 it is part of a character), so
                    // std's memchr jumps straight past the next one.
                    let mut after = chunk;
                    let skipped = after.skip_until(ESC);
                    if skipped.is_ok_and(|n| chunk[..n].ends_with(&[ESC])) {
                        self.state = State::Esc;
                    }
                    bytes = after;
                }
                State::Esc => {
                    if b == b']' {
                        self.buf.clear();
                        self.state = State::Osc;
                    } else if b == ESC {
                        self.state = State::Esc;
                    } else {
                        self.state = State::Normal;
                    }
                }
                State::Osc => {
                    if b == 0x07 {
                        if let Some(ev) = parse_osc_payload(&self.buf) {
                            events.push(ev);
                        }
                        self.buf.clear();
                        self.state = State::Normal;
                    } else if b == ESC {
                        self.state = State::OscEsc;
                    } else if self.buf.len() < MAX_OSC_LEN {
                        self.buf.push(b);
                    } else {
                        self.buf.clear();
                        self.state = State::Normal;
                    }
                }
                State::OscEsc => {
                    if b == b'\\' {
                        if let Some(ev) = parse_osc_payload(&self.buf) {
                            events.push(ev);
                        }
                        self.buf.clear();
                        self.state = State::Normal;
                    } else if b == b']' {
                        self.buf.clear();
                        self.state = State::Osc;
                    } else if b == ESC {
                        self.buf.clear();
                        self.state = State::Esc;
                    } else {
                        self.buf.clear();
                        self.state = State::Normal;
                    }
                }
            }
        }
        events
    }
}

fn parse_osc_payload(raw: &[u8]) -> Option<OscEvent> {
    let text = std::str::from_utf8(raw).ok()?;
    let (code, rest) = text.split_once(';')?;
    match code {
        "0" | "2" => {
            let title = rest.trim();
            if title.is_empty() {
                None
            } else {
                Some(OscEvent::Title(title.to_string()))
            }
        }
        "9" => {
            let body = rest.trim();
            if body.is_empty() {
                None
            } else {
                Some(OscEvent::Notification {
                    title: None,
                    body: body.to_string(),
                })
            }
        }
        "99" => {
            let (_, body) = rest.split_once(';')?;
            let body = body.trim();
            if body.is_empty() {
                None
            } else {
                Some(OscEvent::Notification {
                    title: None,
                    body: body.to_string(),
                })
            }
        }
        "777" => {
            let mut parts = rest.splitn(3, ';');
            let kind = parts.next()?;
            if kind != "notify" {
                return None;
            }
            let title = parts.next()?.trim();
            let body = parts.next()?.trim();
            if body.is_empty() {
                return None;
            }
            Some(OscEvent::Notification {
                title: (!title.is_empty()).then(|| title.to_string()),
                body: body.to_string(),
            })
        }
        "7" => parse_file_uri(rest).map(OscEvent::Cwd),
        _ => None,
    }
}

/// Turns `file://host/path` into a decoded absolute path (host ignored).
/// A Windows drive path `/C:/x` becomes `C:/x`.
pub fn parse_file_uri(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    let mut out = Vec::with_capacity(path.len());
    let b = path.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(out).ok()?;
    if text.contains(['\0', '\n', '\r']) {
        return None;
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 3 && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(text[1..].to_string());
    }
    Some(text)
}

#[cfg(test)]
mod cwd_tests {
    use super::*;

    fn feed(bytes: &[u8]) -> Vec<OscEvent> {
        OscParser::new().feed(bytes)
    }
    fn cwd(p: &str) -> Vec<OscEvent> {
        vec![OscEvent::Cwd(p.into())]
    }

    #[test]
    fn unix_path_decoded_host_ignored() {
        assert_eq!(
            feed(b"\x1b]7;file://host/home/me/my%20repo\x07"),
            cwd("/home/me/my repo")
        );
        assert_eq!(feed(b"\x1b]7;file:///tmp\x1b\\"), cwd("/tmp"));
    }

    #[test]
    fn windows_drive_path() {
        assert_eq!(
            feed(b"\x1b]7;file:///C:/Users/me/proj\x07"),
            cwd("C:/Users/me/proj")
        );
    }

    #[test]
    fn percent_decodes_utf8() {
        assert_eq!(feed(b"\x1b]7;file:///a/%C3%A9\x07"), cwd("/a/\u{e9}"));
    }

    #[test]
    fn rejects_bad_input() {
        for bad in [
            &b"\x1b]7;http://h/x\x07"[..],
            b"\x1b]7;file://host\x07",
            b"\x1b]7;file:relative\x07",
            b"\x1b]7;relative/path\x07",
            b"\x1b]7;file:///a%00b\x07",
            b"\x1b]7;file:///a%0Ab\x07",
            b"\x1b]7;file:///a%0Db\x07",
            b"\x1b]7;file:///a%zz\x07",
            b"\x1b]7;file:///a%2\x07",
            b"\x1b]7;file:///a%FF\x07",
            b"\x1b]7;file:///a\nb\x07",
            b"\x1b]7;\x07",
        ] {
            assert!(feed(bad).is_empty(), "{:?}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn oversized_yields_nothing_and_parser_recovers() {
        let mut p = OscParser::new();
        let mut big = b"\x1b]7;file:///".to_vec();
        big.extend(std::iter::repeat_n(b'a', MAX_OSC_LEN + 10));
        big.push(0x07);
        assert!(p.feed(&big).is_empty());
        assert_eq!(p.feed(b"\x1b]7;file:///ok\x07"), cwd("/ok"));
    }

    #[test]
    fn split_across_chunks() {
        let mut p = OscParser::new();
        assert!(p.feed(b"\x1b]7;file://h/ho").is_empty());
        assert!(p.feed(b"me/a%2").is_empty());
        assert_eq!(p.feed(b"0b\x1b"), vec![]);
        assert_eq!(p.feed(b"\\"), cwd("/home/a b"));
    }
}
