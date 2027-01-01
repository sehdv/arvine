//! Icons embedded in the binary: vector icons (assets/icons, ISC licence beside them, the
//! `list-*` ones excepted: LICENSE-list-icons) and the file type symbol font
//! (assets/file-icons, MIT licence beside it).

use std::{borrow::Cow, collections::HashMap, sync::LazyLock};

use gpui::{div, prelude::*, px, rgb, svg, App, AssetSource, Div, Rgba, SharedString, Svg};

use crate::theme::Theme;

macro_rules! icons {
    ($($name:ident = $file:literal,)*) => {
        $(pub const $name: &str = concat!("icons/", $file, ".svg");)*

        const ALL: &[(&str, &[u8])] = &[
            $((
                $name,
                include_bytes!(concat!("../../assets/icons/", $file, ".svg")),
            ),)*
            ("icons/sheen.png", SHEEN_PNG_BYTES),
            ("icons/sheen-light.png", SHEEN_LIGHT_PNG_BYTES),
        ];
    };
}

/// Pointer highlight sprite, painted by `gui/sheen.rs`.
pub const SHEEN_PNG_BYTES: &[u8] = include_bytes!("../../assets/icons/sheen.png");
/// The same sprite in charcoal, for the light theme where white does not show.
pub const SHEEN_LIGHT_PNG_BYTES: &[u8] = include_bytes!("../../assets/icons/sheen-light.png");

/// Glyph, dark colour and light colour of a file type.
type Mark = (char, u32, u32);

/// The file types: `kind key glyph dark light`, tab separated; kind is `default`, `name` or `ext`.
const TYPE_TABLE: &str = include_str!("../../assets/file-icons/file-icons.tsv");
const TYPE_FONT_BYTES: &[u8] = include_bytes!("../../assets/file-icons/file-icons.ttf");
/// The family name inside `TYPE_FONT_BYTES`.
const TYPE_FAMILY: &str = "seti";

static TYPES: LazyLock<HashMap<(&str, &str), Mark>> =
    LazyLock::new(|| TYPE_TABLE.lines().filter_map(type_row).collect());

icons! {
    AGENT = "bot",
    ARROW_LEFT = "arrow-left",
    ARROW_RIGHT = "arrow-right",
    BARN = "warehouse",
    BRANCH = "git-branch",
    CHECK = "check",
    CHEVRON_RIGHT = "chevron-right",
    CLOSE = "x",
    CODE_PEEK = "scan-eye",
    DIFF = "file-diff",
    DOT = "dot",
    ELLIPSIS = "ellipsis",
    EXTERNAL = "external-link",
    FILE_TEXT = "file-text",
    FOLDER = "folder",
    FOLDER_OPEN = "folder-open",
    FROST = "snowflake",
    GLASS = "gem",
    LIST_ARROW = "list-arrow",
    LIST_CHECK = "list-check",
    LIST_CLOSE = "list-close",
    LIST_OPEN = "list-open",
    LIST_REDO = "list-redo",
    LIST_UNDO = "list-undo",
    OVERVIEW = "panel-right",
    PLUS = "plus",
    PULL_REQUEST = "git-pull-request",
    REDO = "redo",
    SEARCH = "search",
    SETTINGS = "settings",
    SIDEBAR = "panel-left",
    SOLID = "square",
    SPLIT_DOWN = "rows-2",
    SPLIT_RIGHT = "columns-2",
    SYNC = "arrow-left-right",
    TERMINAL = "square-terminal",
    UNDO = "undo",
    ZEN = "focus",
    ZOOM = "maximize-2",
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ALL
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ALL
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

/// A square icon. The colour is explicit: SVGs do not inherit the parent's text colour.
pub fn icon(path: &'static str, size: f32, color: Rgba) -> Svg {
    svg()
        .path(path)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

/// The code peek icon in the theme accent, square.
pub fn code_peek(size: f32, t: Theme) -> Svg {
    icon(CODE_PEEK, size, t.icon())
}

/// The type symbol of a file: by its name, else its longest listed extension, else the default.
fn file_type(path: &str) -> Mark {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    let types: &HashMap<(&str, &str), Mark> = &TYPES;
    let found = std::iter::once(("name", name.as_str()))
        .chain(
            name.match_indices('.')
                .map(|(dot, _)| ("ext", &name[dot + 1..])),
        )
        .chain([("default", "*")])
        .find_map(|key| types.get(&key).copied());
    found.unwrap_or_default()
}

fn type_row(line: &str) -> Option<((&str, &str), Mark)> {
    let mut cells = line.split('\t');
    let key = (cells.next()?, cells.next()?);
    let mut hex = || u32::from_str_radix(cells.next()?, 16).ok();
    Some((key, (char::from_u32(hex()?)?, hex()?, hex()?)))
}

/// Registers the symbol font with gpui; without it the app runs on, minus the symbols.
pub fn add_type_font(cx: &App) {
    let font = Cow::Borrowed(TYPE_FONT_BYTES);
    if let Err(e) = cx.text_system().add_fonts(vec![font]) {
        eprintln!("arvine: file type font not loaded: {e}");
    }
}

/// The 16px mark before a file path: its type symbol, or a folder for a path ending in `/`.
pub fn file_icon(t: Theme, path: &str) -> Div {
    let mark = div()
        .size(px(16.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();
    if path.ends_with('/') {
        return mark.child(icon(FOLDER, 14.0, t.icon()));
    }
    let (glyph, dark, light) = file_type(path);
    mark.font_family(TYPE_FAMILY)
        .text_size(px(19.5))
        .line_height(px(16.))
        .text_color(rgb(if t.light { light } else { dark }))
        .child(glyph.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_resolves_to_an_svg() {
        for (path, _) in ALL.iter().filter(|(path, _)| path.ends_with(".svg")) {
            let bytes = Assets.load(path).expect("load").expect("embedded");
            assert!(bytes.starts_with(b"<svg"), "{path}");
        }
        assert_eq!(Assets.list("icons/").expect("list").len(), ALL.len());
        assert!(Assets.load("icons/nope.svg").expect("load").is_none());
    }

    #[test]
    fn list_icons_are_distinct_16px_filled_shapes() {
        let mut shapes = std::collections::HashSet::new();
        for path in [
            LIST_ARROW, LIST_CHECK, LIST_CLOSE, LIST_OPEN, LIST_UNDO, LIST_REDO,
        ] {
            let bytes = Assets.load(path).expect("load").expect("embedded");
            let text = std::str::from_utf8(&bytes).expect("utf8");
            let root = &text[..text.find('>').expect("root tag")];
            for attr in [
                r#"width="16""#,
                r#"height="16""#,
                r#"viewBox="0 0 16 16""#,
                r#"fill="currentColor""#,
            ] {
                assert!(root.contains(attr), "{path}: {attr}");
            }
            assert!(text.contains("<path"), "{path}");
            assert!(!text.contains("stroke"), "{path}");
            assert!(!text.contains(r#"fill="none""#), "{path}");
            assert!(shapes.insert(bytes), "{path} repeats another icon");
        }
    }

    #[test]
    fn code_peek_is_a_square_in_the_theme_accent() {
        let mut t = Theme::from_frosted(false);
        let mut colours = Vec::new();
        for light in [false, true] {
            t.light = light;
            for size in [14.0, 16.0, 20.0] {
                let mut mark = code_peek(size, t);
                let style = mark.style();
                assert_eq!(style.size.width, Some(px(size).into()), "{size}");
                assert_eq!(style.size.height, Some(px(size).into()), "{size}");
                assert_eq!(style.flex_shrink, Some(0.), "{size}");
                assert_eq!(style.text.color, Some(t.icon().into()), "{size}");
            }
            colours.push(t.icon());
        }
        assert_ne!(
            colours[0], colours[1],
            "the accent does not follow the theme"
        );
    }

    fn word(at: usize) -> u16 {
        u16::from_be_bytes([TYPE_FONT_BYTES[at], TYPE_FONT_BYTES[at + 1]])
    }

    fn long(at: usize) -> usize {
        usize::from(word(at)) << 16 | usize::from(word(at + 2))
    }

    /// Where the font's `tag` table starts.
    fn table(tag: &[u8; 4]) -> usize {
        (0..usize::from(word(4)))
            .map(|i| 12 + 16 * i)
            .find(|&record| TYPE_FONT_BYTES[record..].starts_with(tag))
            .map(|record| long(record + 8))
            .expect("font table")
    }

    /// The glyph the font's format 4 `cmap` subtables give `c`, which must agree; 0 for none.
    fn glyph_of(c: char) -> u16 {
        let cmap = table(b"cmap");
        let c = u16::try_from(c).expect("basic plane");
        let mut glyphs = (0..usize::from(word(cmap + 2)))
            .map(|i| cmap + long(cmap + 8 + 8 * i))
            .filter(|&map| word(map) == 4)
            .map(|map| {
                // Four parallel arrays of `len` bytes each: end, start, delta, range offset.
                let len = usize::from(word(map + 6));
                let found = (0..len).step_by(2).find_map(|i| {
                    let (end, start) = (word(map + 14 + i), word(map + 16 + len + i));
                    let delta = word(map + 16 + 2 * len + i);
                    let at = map + 16 + 3 * len + i;
                    (start..=end)
                        .contains(&c)
                        .then(|| match usize::from(word(at)) {
                            0 => c.wrapping_add(delta),
                            offset => match word(at + offset + 2 * usize::from(c - start)) {
                                0 => 0,
                                glyph => glyph.wrapping_add(delta),
                            },
                        })
                });
                found.unwrap_or(0)
            });
        let glyph = glyphs.next().expect("format 4 subtable");
        assert!(glyphs.all(|other| other == glyph), "U+{c:04X} differs");
        glyph
    }

    /// A glyph's advance in `hmtx`; glyphs past the last record share its width.
    fn advance(glyph: u16) -> u16 {
        let last = word(table(b"hhea") + 34) - 1;
        word(table(b"hmtx") + 4 * usize::from(glyph.min(last)))
    }

    #[test]
    fn the_space_has_a_glyph_with_a_width() {
        // Windows takes the tab stop from the space of a run's first font; at 0 the layout
        // fails and the symbol is blank.
        let space = glyph_of(' ');
        assert_ne!(space, 0, "the font does not map the space");
        assert!(advance(space) > 0);
    }

    #[test]
    fn every_type_row_names_a_glyph_of_the_font() {
        for line in TYPE_TABLE.lines() {
            let cells: Vec<&str> = line.split('\t').collect();
            assert!(
                matches!(cells[..], [_, _, _, dark, light] if dark.len() == 6 && light.len() == 6),
                "{line}"
            );
            let ((kind, key), (glyph, ..)) = type_row(line).expect(line);
            assert!(matches!(kind, "default" | "name" | "ext"), "{line}");
            assert_eq!(key, key.to_ascii_lowercase(), "{line}");
            assert_ne!(glyph_of(glyph), 0, "{line}");
        }
        assert_eq!(
            TYPES.len(),
            TYPE_TABLE.lines().count(),
            "a key is listed twice"
        );
        assert_eq!(glyph_of('\u{e100}'), 0, "the cmap check accepts anything");
        // gpui's macOS and Linux text systems do not load a font that has no `m`.
        assert_ne!(glyph_of('m'), 0);
        let family: Vec<u8> = TYPE_FAMILY
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert!(TYPE_FONT_BYTES.windows(family.len()).any(|at| at == family));
    }

    #[test]
    fn file_type_is_the_name_else_the_longest_extension() {
        // These rows must differ, or the cases below could not tell which one won.
        assert_ne!(TYPES[&("name", "readme.md")], TYPES[&("ext", "md")]);
        assert_ne!(TYPES[&("ext", "spec.ts")], TYPES[&("ext", "ts")]);
        for (path, kind, key) in [
            ("src/main.rs", "ext", "rs"),
            ("docker/Dockerfile", "name", "dockerfile"),
            ("README.md", "name", "readme.md"),
            ("docs/notes.md", "ext", "md"),
            ("a.spec.ts", "ext", "spec.ts"),
            ("web/App.SPEC.TS", "ext", "spec.ts"),
            ("a.d.ts", "ext", "ts"),
            (".gitignore", "ext", "gitignore"),
            ("dir.rs/noext", "default", "*"),
            (r"C:\repo\src\main.rs", "ext", "rs"),
            (r"build.d\Makefile", "name", "makefile"),
            ("x.unheard-of", "default", "*"),
            ("", "default", "*"),
        ] {
            assert_eq!(file_type(path), TYPES[&(kind, key)], "{path}");
        }
    }

    #[test]
    fn file_icon_is_a_16px_box_in_the_type_colour_or_holds_the_folder() {
        let (_, dark, light) = TYPES[&("ext", "rs")];
        assert_ne!(dark, light);
        let mut t = Theme::from_frosted(false);
        for (is_light, colour) in [(false, dark), (true, light)] {
            t.light = is_light;
            for path in ["src/a.rs", "vendor/"] {
                let mut mark = file_icon(t, path);
                let style = mark.style();
                assert_eq!(style.size.width, Some(px(16.).into()), "{path}");
                assert_eq!(style.size.height, Some(px(16.).into()), "{path}");
                assert_eq!(style.flex_shrink, Some(0.), "{path}");
                // A folder keeps its vector icon, so it takes no symbol font or colour.
                let symbol = !path.ends_with('/');
                let color = symbol.then(|| rgb(colour).into());
                let family = symbol.then(|| TYPE_FAMILY.into());
                assert_eq!(style.text.color, color, "{path}");
                assert_eq!(style.text.font_family, family, "{path}");
                assert_eq!(style.text.font_size, symbol.then(|| px(19.5).into()));
                assert_eq!(style.text.line_height, symbol.then(|| px(16.).into()));
            }
        }
    }
}
