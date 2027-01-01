//! The OSC scanner skips plain output in one jump. These tests hold it to the
//! byte-by-byte state machine it replaced, on every way of cutting the input.

use arvine_mux::osc::{OscEvent, OscParser};

const MAX: usize = 8192;

#[derive(Clone, Copy)]
enum State {
    Normal,
    Esc,
    Osc,
    OscEsc,
}

/// The old parser, kept as the model.
struct Model {
    state: State,
    buf: Vec<u8>,
}

impl Model {
    fn new() -> Self {
        Self {
            state: State::Normal,
            buf: Vec::new(),
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<OscEvent> {
        let mut events = Vec::new();
        for &b in bytes {
            self.state = match (self.state, b) {
                (State::Normal, 0x1b) => State::Esc,
                (State::Normal, _) => State::Normal,
                (State::Esc | State::OscEsc, b']') => {
                    self.buf.clear();
                    State::Osc
                }
                (State::Esc, 0x1b) => State::Esc,
                (State::Esc, _) => State::Normal,
                (State::Osc, 0x07) | (State::OscEsc, b'\\') => {
                    events.extend(payload_event(&self.buf));
                    self.buf.clear();
                    State::Normal
                }
                (State::Osc, 0x1b) => State::OscEsc,
                (State::Osc, _) if self.buf.len() < MAX => {
                    self.buf.push(b);
                    State::Osc
                }
                (State::OscEsc, 0x1b) => {
                    self.buf.clear();
                    State::Esc
                }
                (State::Osc | State::OscEsc, _) => {
                    self.buf.clear();
                    State::Normal
                }
            };
        }
        events
    }
}

/// What one complete payload means; payload parsing is not what changed.
fn payload_event(payload: &[u8]) -> Vec<OscEvent> {
    OscParser::new().feed(&[b"\x1b]", payload, b"\x07"].concat())
}

/// Feeds `input` cut at `cuts` (ascending) to both parsers and compares what
/// each chunk yields, then a tail that exposes any difference in state.
/// Returns how many events the chunks yielded.
fn same_as_model(input: &[u8], cuts: &[usize]) -> usize {
    let mut real = OscParser::new();
    let mut model = Model::new();
    let mut start = 0;
    let mut seen = 0;
    for &end in cuts.iter().chain([&input.len()]) {
        let chunk = &input[start..end];
        let events = real.feed(chunk);
        assert_eq!(
            events,
            model.feed(chunk),
            "chunk {start}..{end} of {:?}",
            String::from_utf8_lossy(input)
        );
        seen += events.len();
        start = end;
    }
    for tail in [&b"\\"[..], b"]9;a\x07", b"z\x07\x1b]9;end\x07"] {
        assert_eq!(
            real.feed(tail),
            model.feed(tail),
            "after {cuts:?} of {:?}",
            String::from_utf8_lossy(input)
        );
    }
    seen
}

fn next(seed: &mut u64, below: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed % below as u64) as usize
}

#[test]
fn random_inputs_match_the_model_at_every_cut() {
    let parts: &[&[u8]] = &[
        b"\x1b",
        b"\x1b]",
        b"\x1b\\",
        b"\x07",
        b"]",
        b"\\",
        b";",
        b"9;hi",
        b"0;title",
        b"2; ",
        b"99;i=1;done",
        b"777;notify;t;b",
        b"7;file:///tmp",
        b"plain output ",
        b"\x1b]9;hi\x07",
        b"\x1b]0;title\x1b\\",
        b"\x1b]7;file:///tmp\x07",
        b"\r\n",
        b"\x1b[31m",
        b"\x9d",
        b"\x9c",
        "\u{75d} \u{e9} \u{1f600}".as_bytes(),
        b"\xff",
        b"\0",
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    let mut seen = 0;
    for _ in 0..3000 {
        let input: Vec<u8> = (0..next(&mut seed, 14))
            .flat_map(|_| parts[next(&mut seed, parts.len())].iter().copied())
            .collect();
        for cut in 0..=input.len() {
            seen += same_as_model(&input, &[cut]);
        }
        let every: Vec<usize> = (1..input.len()).collect();
        same_as_model(&input, &every);
        let some: Vec<usize> = every
            .iter()
            .copied()
            .filter(|_| next(&mut seed, 4) == 0)
            .collect();
        same_as_model(&input, &some);
    }
    // The model reads payloads through the parser under test, so a parser that
    // yields nothing would agree with it.
    assert!(seen > 1000, "only {seen} events compared");
}

#[test]
fn oversized_payloads_match_the_model() {
    let ends: [&[u8]; 6] = [
        b"\x07",
        b"\x1b\\",
        b"\x1b]9;nested\x07",
        b"\x1bx",
        b"",
        b"tail\x1b]9;after\x07",
    ];
    for len in [MAX - 1, MAX, MAX + 1, MAX + 9] {
        for end in ends {
            let mut input = b"ok \x1b]9;".to_vec();
            input.resize(input.len() + len - 2, b'a');
            input.extend_from_slice(end);
            let every: Vec<usize> = (1..input.len()).collect();
            same_as_model(&input, &every);
            let marks = [0, 5 + MAX, input.len()];
            for cut in 0..=input.len() {
                if cut % 997 == 0 || marks.iter().any(|m| m.abs_diff(cut) <= 16) {
                    same_as_model(&input, &[cut]);
                }
            }
        }
    }
}

#[test]
fn only_the_seven_bit_start_opens_a_sequence() {
    let mut parser = OscParser::new();
    assert!(parser.feed(b"\x9d9;no\x07\x9d9;no\x9c").is_empty());
    assert_eq!(
        parser.feed(b"long plain run \x1b]9;yes\x07"),
        vec![OscEvent::Notification {
            title: None,
            body: "yes".into(),
        }]
    );
}
