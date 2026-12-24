//! Vector icons embedded in the binary (assets/icons, ISC licence beside them).

use std::borrow::Cow;

use gpui::{img, prelude::*, px, svg, AssetSource, Img, Rgba, SharedString, Svg};

use crate::theme::Theme;

macro_rules! icons {
    ($($name:ident = $file:literal,)*) => {
        $(pub const $name: &str = concat!("icons/", $file, ".svg");)*

        const ALL: &[(&str, &[u8])] = &[
            $((
                $name,
                include_bytes!(concat!("../../assets/icons/", $file, ".svg")),
            ),)*
            (CODE_PEEK_PNG, include_bytes!("../../assets/icons/code-peek.png")),
            ("icons/sheen.png", SHEEN_PNG_BYTES),
            ("icons/sheen-light.png", SHEEN_LIGHT_PNG_BYTES),
        ];
    };
}

/// Pre-coloured raster of `CODE_PEEK`.
const CODE_PEEK_PNG: &str = "icons/code-peek.png";

/// Pointer highlight sprite, painted by `gui/sheen.rs`.
pub const SHEEN_PNG_BYTES: &[u8] = include_bytes!("../../assets/icons/sheen.png");
/// The same sprite in orange, for the light theme where white does not show.
pub const SHEEN_LIGHT_PNG_BYTES: &[u8] = include_bytes!("../../assets/icons/sheen-light.png");

icons! {
    ARROW_LEFT = "arrow-left",
    ARROW_RIGHT = "arrow-right",
    BARN = "warehouse",
    BRANCH = "git-branch",
    CHECK = "check",
    CHEVRON_RIGHT = "chevron-right",
    CLOSE = "x",
    CODE_PEEK = "scan-eye",
    DATABASE = "database",
    DIFF = "file-diff",
    DOT = "dot",
    ELLIPSIS = "ellipsis",
    EXTERNAL = "external-link",
    FILE = "file",
    FILE_CODE = "file-code",
    FILE_CONFIG = "file-cog",
    FILE_IMAGE = "file-image",
    FILE_LOCK = "file-lock",
    FILE_SCRIPT = "file-terminal",
    FILE_TEXT = "file-text",
    FOLDER = "folder",
    FOLDER_GIT = "folder-git",
    FOLDER_OPEN = "folder-open",
    FROST = "snowflake",
    GLASS = "gem",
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

/// The pre-coloured code peek icon, square.
pub fn code_peek(size: f32) -> Img {
    img(CODE_PEEK_PNG).size(px(size)).flex_shrink_0()
}

/// Icon for a repo path, chosen by name; a trailing slash marks a folder.
fn file_kind(path: &str) -> &'static str {
    if path.ends_with('/') {
        return FOLDER;
    }
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    if name == "package-lock.json" || name == "pnpm-lock.yaml" {
        return FILE_LOCK;
    }
    match ext {
        "rs" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "py" | "go" | "c" | "h" | "cpp"
        | "hpp" | "java" | "kt" | "rb" | "php" | "cs" | "swift" | "html" | "css" | "scss" => {
            FILE_CODE
        }
        "sql" => DATABASE,
        "md" | "mdx" | "txt" | "rst" | "log" => FILE_TEXT,
        "json" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "xml" | "env" => FILE_CONFIG,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "bmp" | "ico" | "tiff" => FILE_IMAGE,
        "lock" => FILE_LOCK,
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" => FILE_SCRIPT,
        _ => FILE,
    }
}

/// The type icon shown before a file path.
pub fn file_icon(t: Theme, path: &str) -> Svg {
    icon(file_kind(path), 12.0, t.icon())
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
    fn code_peek_png_is_embedded_at_64px() {
        let bytes = Assets.load(CODE_PEEK_PNG).expect("load").expect("embedded");
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(bytes[16..24], [0, 0, 0, 64, 0, 0, 0, 64]);
    }

    #[test]
    fn file_icons_of_every_kind_share_the_icon_tint() {
        for light in [false, true] {
            let mut t = Theme::from_frosted(false);
            t.light = light;
            for path in [
                "a.rs", "a.md", "a.toml", "a.png", "a.lock", "a.sh", "a", "dir/",
            ] {
                let mut mark = file_icon(t, path);
                let color = mark.style().text.color;
                assert_eq!(color, Some(t.icon().into()), "{path}");
            }
        }
    }

    #[test]
    fn file_kind_follows_the_name() {
        for (path, kind) in [
            ("src/main.rs", FILE_CODE),
            ("web/App.TSX", FILE_CODE),
            ("db/001_Init.SQL", DATABASE),
            ("README.md", FILE_TEXT),
            ("Cargo.toml", FILE_CONFIG),
            ("a/b.json", FILE_CONFIG),
            (".env", FILE_CONFIG),
            ("logo.png", FILE_IMAGE),
            ("Cargo.lock", FILE_LOCK),
            ("package-lock.json", FILE_LOCK),
            ("scripts/gate.ps1", FILE_SCRIPT),
            ("LICENSE", FILE),
            ("dir.rs/noext", FILE),
            ("vendor/", FOLDER),
        ] {
            assert_eq!(file_kind(path), kind, "{path}");
        }
    }
}
