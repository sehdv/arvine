#![allow(warnings, clippy::all)]
//! The file type symbols as the app draws them: the bundled font added to the platform's own
//! text system, the style set by `file_icon`, shaped by gpui. No window is opened and no app is
//! run, as that needs a GPU. `icons` is a private module, so it is loaded here by path.

#[path = "../src/gui/icons.rs"]
mod icons;
#[path = "../src/theme.rs"]
mod theme;

#[cfg(windows)]
mod drawn {
    use std::{
        borrow::Cow,
        collections::BTreeSet,
        rc::Rc,
        sync::{Arc, Mutex, MutexGuard, PoisonError},
    };

    use gpui::{
        font, px, rgb, AbsoluteLength, Hsla, Platform, SharedString, Styled, TextRun, TextSystem,
        WindowTextSystem,
    };

    use super::{icons, theme::Theme};

    const TABLE: &str = include_str!("../assets/file-icons/file-icons.tsv");
    const FONT: &[u8] = include_bytes!("../assets/file-icons/file-icons.ttf");

    /// The glyph the bundled font gives `c`, read from its format 4 `cmap`; 0 if it has none.
    fn glyph_in_font(c: char) -> u32 {
        let word = |at: usize| usize::from(u16::from_be_bytes([FONT[at], FONT[at + 1]]));
        let long = |at: usize| word(at) << 16 | word(at + 2);
        let cmap = (0..word(4))
            .map(|i| 12 + 16 * i)
            .find(|&record| FONT[record..].starts_with(b"cmap"))
            .map(|record| long(record + 8))
            .expect("cmap table");
        let map = (0..word(cmap + 2))
            .map(|i| cmap + long(cmap + 8 + 8 * i))
            .find(|&at| word(at) == 4)
            .expect("format 4 subtable");
        let c = c as usize;
        let len = word(map + 6);
        for i in (0..len).step_by(2) {
            let (end, start) = (word(map + 14 + i), word(map + 16 + len + i));
            if (start..=end).contains(&c) {
                let delta = word(map + 16 + 2 * len + i);
                let at = map + 16 + 3 * len + i;
                let glyph = match word(at) {
                    0 => c,
                    offset => match word(at + offset + 2 * (c - start)) {
                        0 => return 0,
                        glyph => glyph,
                    },
                };
                return ((glyph + delta) & 0xffff) as u32;
            }
        }
        0
    }

    /// One row of the type table, asked for under one theme.
    #[derive(Clone)]
    struct Case {
        path: String,
        symbol: char,
        colour: u32,
        light: bool,
    }

    /// Every row of the table, under the dark and the light theme.
    fn cases() -> Vec<Case> {
        let mut cases = Vec::new();
        for line in TABLE.lines() {
            let cell: Vec<&str> = line.split('\t').collect();
            let hex = |i: usize| u32::from_str_radix(cell[i], 16).expect(line);
            let path = match cell[0] {
                "name" => format!("dir/{}", cell[1]),
                "ext" => format!("dir/x.{}", cell[1]),
                "default" => "dir/unknown-type".to_string(),
                kind => panic!("unknown kind {kind} in {line}"),
            };
            for light in [false, true] {
                cases.push(Case {
                    path: path.clone(),
                    symbol: char::from_u32(hex(2)).expect(line),
                    colour: hex(if light { 4 } else { 3 }),
                    light,
                });
            }
        }
        cases
    }

    /// The platform's real text system with the bundled font added, as `add_type_font` adds it.
    /// The guard and the platform have to live as long as the text system is used.
    struct Screen {
        system: WindowTextSystem,
        _platform: Rc<dyn Platform>,
        _one: MutexGuard<'static, ()>,
    }

    fn screen() -> Screen {
        static ONE: Mutex<()> = Mutex::new(());
        let one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let platform = gpui_platform::current_platform(false);
        let system = Arc::new(TextSystem::new(platform.text_system()));
        system
            .add_fonts(vec![Cow::Borrowed(FONT)])
            .expect("the bundled font is added");
        Screen {
            system: WindowTextSystem::new(system),
            _platform: platform,
            _one: one,
        }
    }

    /// The glyph ids and width gpui shapes `text` to in `family`.
    fn shape(
        system: &WindowTextSystem,
        text: &str,
        family: SharedString,
        size: gpui::Pixels,
    ) -> (Vec<u32>, f32) {
        let run = TextRun {
            len: text.len(),
            font: font(family),
            color: Hsla::default(),
            ..Default::default()
        };
        let lines = system
            .shape_text(text.to_string().into(), size, &[run], Some(px(16.)), None)
            .expect("shaping");
        let glyphs = lines
            .iter()
            .flat_map(|line| line.unwrapped_layout.runs.iter())
            .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.id.0))
            .collect();
        let width = lines
            .iter()
            .map(|line| line.unwrapped_layout.width.as_f32())
            .sum();
        (glyphs, width)
    }

    /// Why the symbol of each case would not appear, for the cases where it would not.
    fn not_drawn(cases: Vec<Case>) -> Vec<String> {
        let screen = screen();
        let mut failed = Vec::new();
        for case in cases {
            let mut theme = Theme::from_frosted(false);
            theme.light = case.light;
            let mut mark = icons::file_icon(theme, &case.path);
            let style = mark.style().text.clone();
            let Case { path, symbol, .. } = &case;
            let Some(family) = style.font_family else {
                failed.push(format!("{path}: file_icon names no font family"));
                continue;
            };
            let Some(AbsoluteLength::Pixels(size)) = style.font_size else {
                failed.push(format!("{path}: file_icon sets no pixel font size"));
                continue;
            };
            if style.color != Some(rgb(case.colour).into()) {
                failed.push(format!(
                    "{path}: colour is not {:06x} (light {})",
                    case.colour, case.light
                ));
                continue;
            }
            let want = glyph_in_font(*symbol);
            assert_ne!(want, 0, "{path}: the bundled font has no {symbol:?}");
            let (glyphs, width) = shape(&screen.system, &symbol.to_string(), family, size);
            if glyphs != [want] || width <= 0.0 {
                failed.push(format!(
                    "{path}: U+{:04X} shaped to {glyphs:?}, {width}px wide, not glyph {want}",
                    *symbol as u32
                ));
            }
        }
        failed
    }

    #[test]
    fn a_rust_file_symbol_is_drawn_by_the_windows_text_system() {
        let rust: Vec<Case> = cases()
            .into_iter()
            .filter(|case| case.path == "dir/x.rs")
            .collect();
        assert_eq!(rust.len(), 2, "the table has one row for rs, asked twice");
        let failed = not_drawn(rust);
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn every_file_type_symbol_is_drawn_by_the_windows_text_system() {
        let cases = cases();
        assert_eq!(cases.len(), 2 * TABLE.lines().count());
        assert!(cases.len() > 1000, "the table was not read");
        let symbols: BTreeSet<char> = cases.iter().map(|case| case.symbol).collect();
        assert!(symbols.len() > 100, "the table has lost its symbols");
        let total = cases.len();
        let failed = not_drawn(cases);
        assert!(
            failed.is_empty(),
            "{} of {total} file type symbols are not drawn, the first ones: {:#?}",
            failed.len(),
            &failed[..failed.len().min(4)]
        );
    }

    #[test]
    fn keeps_text_in_an_ordinary_font_drawn_by_the_same_path() {
        let screen = screen();
        let (glyphs, width) = shape(&screen.system, "main.rs", "Consolas".into(), px(13.));
        assert_eq!(glyphs.len(), 7);
        assert!(width > 0.0);
    }
}
