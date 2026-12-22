use arvine::terminal_input::{insert_cursor_marker, map_keystroke, AppShortcut, InputAction};

/// Deterministic SplitMix64 PRNG for reproducible tear-style property tests.
#[derive(Debug, Clone)]
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9e37_79b9_7f4a_7c15),
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }

    fn gen_bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }
}

fn seeds_for(default_runs: u64, base_seed: u64) -> Vec<u64> {
    if let Ok(raw) = std::env::var("TEAR_SEED") {
        if let Ok(seed) = raw.trim().parse::<u64>() {
            return vec![seed];
        }
    }
    (0..default_runs)
        .map(|i| base_seed.wrapping_add(i))
        .collect()
}

macro_rules! assert_named {
    ($cond:expr, $name:literal, $seed:expr, $($arg:tt)+) => {
        if !$cond {
            panic!(
                "FAIL assert:{} at seed={}\n  detail: {}\n  replay: TEAR_SEED={} cargo test -p arvine --test input_pbt -- --nocapture",
                $name,
                $seed,
                format_args!($($arg)+),
                $seed,
            );
        }
    };
}

const UTF8_ALPHABET: &[char] = &[
    'a', 'z', 'A', 'Z', '0', '9', ' ', '-', '_', '@', '[', '\\', ']', '^', '~', '!', 'é', 'ü', 'ñ',
    'ß', 'π', 'Ж', '中', '文', '日', '本', '█', '🚀', '🧪', '⚡', '👨', '\u{200d}', '💻',
];

const SPECIAL_KEYS: &[&str] = &[
    "enter",
    "backspace",
    "tab",
    "escape",
    "space",
    "up",
    "down",
    "right",
    "left",
    "home",
    "end",
    "delete",
    "pageup",
    "pagedown",
];

const SHORTCUT_KEYS: &[(&str, AppShortcut)] = &[
    ("n", AppShortcut::NewWorkspace),
    ("d", AppShortcut::SplitRight),
    ("e", AppShortcut::SplitDown),
    ("w", AppShortcut::ClosePane),
    ("g", AppShortcut::ToggleDiff),
    ("b", AppShortcut::ToggleBarn),
    ("p", AppShortcut::TogglePalette),
    ("s", AppShortcut::ToggleSync),
    ("z", AppShortcut::ToggleZen),
    ("t", AppShortcut::ToggleFrost),
    ("c", AppShortcut::CopyBuffer),
    ("y", AppShortcut::PasteClipboard),
];

fn gen_utf8_string(rng: &mut Rng, max_chars: usize) -> String {
    let len = rng.gen_range(max_chars + 1);
    let mut s = String::new();
    for _ in 0..len {
        let ch = UTF8_ALPHABET[rng.gen_range(UTF8_ALPHABET.len())];
        s.push(ch);
    }
    s
}

fn gen_key_name(rng: &mut Rng) -> String {
    match rng.gen_range(6) {
        0 => SPECIAL_KEYS[rng.gen_range(SPECIAL_KEYS.len())].to_string(),
        1 => SPECIAL_KEYS[rng.gen_range(SPECIAL_KEYS.len())].to_uppercase(),
        2 => {
            let (k, _) = SHORTCUT_KEYS[rng.gen_range(SHORTCUT_KEYS.len())];
            if rng.gen_bool() {
                k.to_uppercase()
            } else {
                k.to_string()
            }
        }
        3 => {
            let c = (b'a' + (rng.gen_range(26) as u8)) as char;
            if rng.gen_bool() {
                c.to_ascii_uppercase().to_string()
            } else {
                c.to_string()
            }
        }
        4 => {
            let ch = UTF8_ALPHABET[rng.gen_range(UTF8_ALPHABET.len())];
            ch.to_string()
        }
        _ => gen_utf8_string(rng, 8),
    }
}

fn is_special_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SPECIAL_KEYS.contains(&lower.as_str())
}

#[test]
fn map_keystroke_invariants_pbt() {
    for seed in seeds_for(2_000, 0xE500_0001) {
        let mut rng = Rng::new(seed);
        let key = gen_key_name(&mut rng);
        let key_char_owned = match rng.gen_range(4) {
            0 => None,
            1 => Some(String::new()),
            2 => Some(UTF8_ALPHABET[rng.gen_range(UTF8_ALPHABET.len())].to_string()),
            _ => Some(gen_utf8_string(&mut rng, 6)),
        };
        let key_char = key_char_owned.as_deref();
        let control = rng.gen_bool();
        let shift = rng.gen_bool();
        let alt = rng.gen_bool();

        let action = map_keystroke(&key, key_char, control, shift, alt);

        // 1. WritePty must never emit an empty byte buffer.
        if let InputAction::WritePty(ref bytes) = action {
            assert_named!(
                !bytes.is_empty(),
                "write-pty-never-empty",
                seed,
                "map_keystroke({key:?}, {key_char:?}, ctrl={control}, shift={shift}, alt={alt}) emitted empty WritePty"
            );
        }

        // 2. Ctrl+Shift+<shortcut> (without Alt) must ALWAYS return the exact AppShortcut and never leak PTY bytes.
        let lower = key.to_ascii_lowercase();
        if control && shift && !alt {
            if let Some(&(_, expected_shortcut)) =
                SHORTCUT_KEYS.iter().find(|&&(k, _)| k == lower.as_str())
            {
                assert_named!(
                    action == InputAction::Shortcut(expected_shortcut),
                    "ctrl-shift-shortcuts-never-leak-pty",
                    seed,
                    "Ctrl+Shift+{key:?} (key_char={key_char:?}) returned {action:?} instead of Shortcut({expected_shortcut:?})"
                );
            }
        }

        // 3. Standard Ctrl+<a..z> (without Shift or Alt) maps to C0 control byte 0x01..=0x1a.
        if control && !shift && !alt && lower.len() == 1 && lower.as_bytes()[0].is_ascii_lowercase()
        {
            let expected_byte = lower.as_bytes()[0] - b'a' + 1;
            assert_named!(
                action == InputAction::WritePty(vec![expected_byte]),
                "ctrl-letter-maps-to-c0",
                seed,
                "Ctrl+{key:?} returned {action:?} instead of [0x{expected_byte:02x}]"
            );
        }

        // 4. AltGr (control && alt) with non-empty key_char preserves valid UTF-8 bytes verbatim.
        if control && alt {
            if let Some(ch) = key_char.filter(|s| !s.is_empty()) {
                assert_named!(
                    action == InputAction::WritePty(ch.as_bytes().to_vec()),
                    "altgr-preserves-utf8",
                    seed,
                    "AltGr with key_char={ch:?} returned {action:?}"
                );
            }
        }

        // 5. Non-control, non-special printable key_char preserves UTF-8 (with ESC prefix when Alt is held).
        if !control && !is_special_key(&key) {
            if let Some(ch) = key_char.filter(|s| !s.is_empty()) {
                let mut expected = Vec::new();
                if alt {
                    expected.push(0x1b);
                }
                expected.extend_from_slice(ch.as_bytes());
                assert_named!(
                    action == InputAction::WritePty(expected.clone()),
                    "printable-preserves-utf8",
                    seed,
                    "printable key={key:?} key_char={ch:?} alt={alt} returned {action:?} != {expected:?}"
                );
                if let InputAction::WritePty(bytes) = &action {
                    let payload = if alt { &bytes[1..] } else { &bytes[..] };
                    assert_named!(
                        std::str::from_utf8(payload).is_ok(),
                        "printable-output-valid-utf8",
                        seed,
                        "printable output bytes {bytes:?} are not valid UTF-8"
                    );
                }
            }
        }

        // 6. Exhaustive check: every single AppShortcut key under Ctrl+Shift (both cases) never leaks bytes.
        for &(sk, expected) in SHORTCUT_KEYS {
            for variant in [sk.to_string(), sk.to_uppercase()] {
                let res = map_keystroke(&variant, key_char, true, true, false);
                assert_named!(
                    res == InputAction::Shortcut(expected),
                    "all-shortcuts-blocked-from-pty",
                    seed,
                    "Ctrl+Shift+{variant} with key_char={key_char:?} leaked {res:?}"
                );
            }
        }

        // 7. Keys moved to the leader chord are no longer Ctrl+Shift shortcuts.
        for k in ["h", "l", "i", "m", "H", "L", "I", "M"] {
            let res = map_keystroke(k, key_char, true, true, false);
            assert_named!(
                res == InputAction::Ignore,
                "leader-keys-ignored-under-ctrl-shift",
                seed,
                "Ctrl+Shift+{k} returned {res:?}, expected Ignore"
            );
        }
    }
}

#[test]
fn insert_cursor_marker_utf8_pbt() {
    for seed in seeds_for(2_000, 0xF600_0001) {
        let mut rng = Rng::new(seed);
        let line = gen_utf8_string(&mut rng, 40);
        let char_len = line.chars().count();
        let cursor_col = match rng.gen_range(7) {
            0 => 0,
            1 => char_len,
            2 => char_len.saturating_add(1),
            3 => char_len.saturating_sub(1),
            4 => usize::MAX,
            5 => rng.gen_range(char_len + 5),
            _ => rng.gen_range(128),
        };

        let rendered = insert_cursor_marker(&line, cursor_col);
        let clamped_col = cursor_col.min(char_len);

        // 1. Character count increases by exactly 1.
        assert_named!(
            rendered.chars().count() == char_len + 1,
            "cursor-char-count-plus-one",
            seed,
            "line={line:?} col={cursor_col}: rendered chars {} != {}",
            rendered.chars().count(),
            char_len + 1
        );

        // 2. Byte length increases by exactly '█'.len_utf8() (3 bytes).
        assert_named!(
            rendered.len() == line.len() + '█'.len_utf8(),
            "cursor-byte-len-plus-marker",
            seed,
            "line={line:?} col={cursor_col}: rendered bytes {} != {}",
            rendered.len(),
            line.len() + '█'.len_utf8()
        );

        // 3. The character at clamped_col is '█'.
        let inserted_char = rendered.chars().nth(clamped_col);
        assert_named!(
            inserted_char == Some('█'),
            "cursor-marker-at-exact-column",
            seed,
            "line={line:?} col={cursor_col} clamped={clamped_col}: char at col is {inserted_char:?}"
        );

        // 4. Removing the single inserted '█' at clamped_col recovers the original UTF-8 string identically.
        let recovered: String = rendered
            .chars()
            .enumerate()
            .filter(|&(idx, _)| idx != clamped_col)
            .map(|(_, ch)| ch)
            .collect();
        assert_named!(
            recovered == line,
            "cursor-removal-recovers-original",
            seed,
            "line={line:?} col={cursor_col}: recovered {recovered:?} != original"
        );
    }
}
