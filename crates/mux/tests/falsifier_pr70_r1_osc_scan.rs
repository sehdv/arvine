#![allow(warnings, clippy::all)]
//! The OSC scanner must yield the same events, in the same chunk, however the
//! stream is cut. The expected values never come from the parser itself.

use arvine_mux::osc::{OscEvent, OscParser};

const TOKENS: [&[u8]; 6] = [b"\x1b", b"]", b"\\", b"\x07", b"9;x", b"\x9d"];

fn note(body: &str) -> OscEvent {
    OscEvent::Notification {
        title: None,
        body: body.to_string(),
    }
}

/// Every event of `input` with the index of the byte that completes it.
/// `open` is the payload of the open sequence, `esc` whether the last byte
/// was an ESC that still counts.
fn expected(input: &[u8]) -> Vec<(usize, OscEvent)> {
    let mut events = Vec::new();
    let mut open: Option<Vec<u8>> = None;
    let mut esc = false;
    for (at, &byte) in input.iter().enumerate() {
        let ends = (byte == 0x07 && !esc) || (byte == b'\\' && esc);
        if esc && byte == b']' {
            open = Some(Vec::new());
            esc = false;
        } else if ends {
            if let Some(payload) = open.take() {
                let text = String::from_utf8(payload).unwrap_or_default();
                if let Some(body) = text.strip_prefix("9;") {
                    events.push((at, note(body)));
                }
            }
            esc = false;
        } else if byte == 0x1b {
            if esc {
                open = None;
            }
            esc = true;
        } else if esc {
            open = None;
            esc = false;
        } else if let Some(payload) = open.as_mut() {
            payload.push(byte);
        }
    }
    events
}

fn check(input: &[u8], ends: &[usize], all: &[(usize, OscEvent)]) {
    let mut parser = OscParser::new();
    let mut start = 0;
    for &end in ends {
        let want: Vec<OscEvent> = all
            .iter()
            .filter(|(at, _)| (start..end).contains(at))
            .map(|(_, event)| event.clone())
            .collect();
        assert_eq!(
            parser.feed(&input[start..end]),
            want,
            "bytes {start}..{end} of {input:?}, chunk ends {ends:?}"
        );
        start = end;
    }
    assert_eq!(start, input.len(), "the whole input was fed");
}

#[test]
fn keeps_every_short_stream_the_same_at_every_cut() {
    assert_eq!(
        expected(b"\x1b\x1b]9;x\x1b\\\x9d9;x\x07\x1b]9;x9;x\x07"),
        vec![(7, note("x")), (21, note("x9;x"))]
    );
    let mut streams = 0;
    let mut events = 0;
    for length in 0..=6u32 {
        for number in 0..TOKENS.len().pow(length) {
            let mut rest = number;
            let mut input = Vec::new();
            for _ in 0..length {
                input.extend_from_slice(TOKENS[rest % TOKENS.len()]);
                rest /= TOKENS.len();
            }
            let all = expected(&input);
            for cut in 0..=input.len() {
                check(&input, &[cut, input.len()], &all);
            }
            // One byte at a time, with an empty chunk after each byte.
            let bytes: Vec<usize> = (0..=input.len()).flat_map(|end| [end, end]).collect();
            check(&input, &bytes, &all);
            streams += 1;
            events += all.len();
        }
    }
    assert_eq!(streams, 55_987);
    assert!(events > 100, "only {events} events compared");
}

#[test]
fn keeps_a_sequence_across_full_pty_reads() {
    const READ: usize = 65_536;
    let fillers: [&[u8]; 6] = [
        b"a",
        b"\x9d",
        "\u{e9}\u{1f600}".as_bytes(),
        b"\x1b",
        b"\x1b[m",
        b"\x07\\]\r\n\0\xff",
    ];
    let mut cases = 0;
    for filler in fillers {
        for sequence in [&b"\x1b]9;done\x07"[..], b"\x1b]9;done\x1b\\"] {
            for at in READ - 14..=READ + 2 {
                let mut input: Vec<u8> = filler.iter().copied().cycle().take(at).collect();
                input.extend_from_slice(sequence);
                let last = input.len() - 1;
                input.extend(filler.iter().copied().cycle().take(2 * READ));
                let mut parser = OscParser::new();
                for (index, chunk) in input.chunks(READ).enumerate() {
                    let want = if index == last / READ {
                        vec![note("done")]
                    } else {
                        Vec::new()
                    };
                    assert_eq!(
                        parser.feed(chunk),
                        want,
                        "read {index}, filler {filler:?}, sequence {sequence:?} at {at}"
                    );
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 6 * 2 * 17);
}
