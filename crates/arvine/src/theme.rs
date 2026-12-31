use std::path::Path;

use arvine_mux::review::ReviewMode;
use gpui::{px, rgba, Pixels, Rgba, WindowAppearance, WindowBackgroundAppearance};
use serde::{Deserialize, Serialize};

/// Astryx-inspired semantic spacing tokens (no arbitrary magic pixels in components).
pub struct Space;

impl Space {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;

    pub fn xs() -> Pixels {
        px(Self::XS)
    }
    pub fn sm() -> Pixels {
        px(Self::SM)
    }
    pub fn md() -> Pixels {
        px(Self::MD)
    }
    pub fn lg() -> Pixels {
        px(Self::LG)
    }
}

/// Astryx-inspired semantic corner radius tokens.
pub struct Radius;

impl Radius {
    pub const SM: f32 = 4.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 12.0;
    pub const PILL: f32 = 999.0;

    pub fn sm() -> Pixels {
        px(Self::SM)
    }
    pub fn md() -> Pixels {
        px(Self::MD)
    }
    pub fn lg() -> Pixels {
        px(Self::LG)
    }
    pub fn pill() -> Pixels {
        px(Self::PILL)
    }
}

pub const DEFAULT_OPACITY_PCT: u8 = 36;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GlassStyle {
    #[default]
    FrostedLiquid,
    Liquid,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Appearance {
    #[default]
    Dark,
    Light,
    Auto,
}

impl Appearance {
    /// What to force on the OS window; `None` follows the system.
    pub fn window_override(self) -> Option<WindowAppearance> {
        match self {
            Self::Dark => Some(WindowAppearance::Dark),
            Self::Light => Some(WindowAppearance::Light),
            Self::Auto => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub frosted: bool,
    pub opacity_pct: u8,
    pub glass_style: GlassStyle,
    pub review_mode: ReviewMode,
    pub appearance: Appearance,
    /// Edit review: go to the next file after a decision.
    pub auto_advance: bool,
    /// Edit review: archive a session when it is cleared.
    pub keep_history: bool,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            frosted: false,
            opacity_pct: DEFAULT_OPACITY_PCT,
            glass_style: GlassStyle::FrostedLiquid,
            review_mode: ReviewMode::No,
            appearance: Appearance::Dark,
            auto_advance: true,
            keep_history: true,
        }
    }
}

/// Pure neutral black & gray palette (zero blue tint: every structural surface has R == G == B).
/// In frosted mode, surfaces drop to genuine translucency scaled by `opacity_pct` with specular
/// white hairline borders so liquid glass blur & refraction show cleanly behind the window.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub frosted: bool,
    pub opacity_pct: u8,
    pub glass_style: GlassStyle,
    // Not visual: carried so that saving through `to_prefs` never resets them.
    pub review_mode: ReviewMode,
    pub auto_advance: bool,
    pub keep_history: bool,
    pub appearance: Appearance,
    /// `appearance` resolved against the system; see [`Theme::resolve`].
    pub light: bool,
}

/// 92% of 255, rounded up.
const FLOATING_MIN_ALPHA: u8 = 235;

// Structural pure-neutral hex colors (strictly R == G == B).
const BG_BASE_HEX: u32 = 0x070707;
const BG_MENUBAR_HEX: u32 = 0x0c0c0c;
const BG_SIDEBAR_HEX: u32 = 0x0e0e0e;
const BG_PANEL_HEX: u32 = 0x101010;
const BG_PANE_HEX: u32 = 0x090909;
const BG_HEADER_HEX: u32 = 0x131313;
const BG_CARD_HEX: u32 = 0x171717;
const BG_CARD_ACTIVE_HEX: u32 = 0x242424;
const BORDER_HEX: u32 = 0x2a2a2a;
const BORDER_FOCUS_HEX: u32 = 0x5c5c5c;
const TEXT_PRIMARY_HEX: u32 = 0xf2f2f2;
const TEXT_SECONDARY_HEX: u32 = 0xb8b8b8;
const TEXT_MUTED_HEX: u32 = 0x808080;

// How strongly the text of a pane without the focus is drawn.
const DARK_IDLE_OPACITY: f32 = 0.65;
/// Keeps 2.5:1 for text on the pane's own color that is at the 3:1 of [`Theme::readable`], but
/// text on cells a program colored can fall below it.
const LIGHT_IDLE_OPACITY: f32 = 0.87;

// Semantic accents (used strictly for notifications & git diff lines).
const NOTIFY_HEX: u32 = 0xe5e5e5;

/// The dark theme's accent, an off-white; the name is from when it was orange.
pub const WARM_ORANGE_HEX: u32 = 0xfaf9f5;
/// Warm yellow (deliberately outside the neutral surface set).
pub const WARM_YELLOW_HEX: u32 = 0xfacc15;
const DIFF_ADD_HEX: u32 = 0x73c991;
const DIFF_DEL_HEX: u32 = 0xe06c75;
const DIFF_HUNK_HEX: u32 = 0xa3a3a3;

// Light mode: warm off-white base, white cards, near-black text.
const LIGHT_BG_BASE_HEX: u32 = 0xf2f2f0;
const LIGHT_BG_CHROME_HEX: u32 = 0xf7f7f5;
const LIGHT_BG_SURFACE_HEX: u32 = 0xffffff;
const LIGHT_BG_CARD_ACTIVE_HEX: u32 = 0xe9e9e6;
const LIGHT_BORDER_HEX: u32 = 0xdededb;
const LIGHT_BORDER_FOCUS_HEX: u32 = 0x9a9a96;
const LIGHT_TEXT_PRIMARY_HEX: u32 = 0x1a1a1a;
const LIGHT_TEXT_SECONDARY_HEX: u32 = 0x454545;
const LIGHT_TEXT_MUTED_HEX: u32 = 0x6b6b68;
const LIGHT_NOTIFY_HEX: u32 = 0x262626;
const LIGHT_ACCENT_HEX: u32 = 0x373734;
const LIGHT_YELLOW_HEX: u32 = 0x8a6a00;
const LIGHT_DIFF_ADD_HEX: u32 = 0x1a7f37;
const LIGHT_DIFF_DEL_HEX: u32 = 0xc0343f;
const LIGHT_DIFF_HUNK_HEX: u32 = 0x66665f;
const LIGHT_SELECTION_HEX: u32 = 0xc9d8ee;

const LIGHT_ANSI16: [u32; 16] = [
    0x1a1a1a, 0xc0343f, 0x1a7f37, 0x8a6100, 0x1f63c4, 0x9a36b5, 0x0e7480, 0x5c5c5c, // normal
    0x6a6a66, 0xcc2430, 0x22803a, 0x946200, 0x2a6fd0, 0xa644c2, 0x0f7a87, 0x505050, // bright
];

impl Theme {
    pub fn from_frosted(frosted: bool) -> Self {
        Self::from_prefs(UiPrefs {
            frosted,
            ..UiPrefs::default()
        })
    }

    pub fn from_prefs(prefs: UiPrefs) -> Self {
        Self {
            frosted: prefs.frosted,
            opacity_pct: prefs.opacity_pct.min(100),
            glass_style: prefs.glass_style,
            review_mode: prefs.review_mode,
            auto_advance: prefs.auto_advance,
            keep_history: prefs.keep_history,
            appearance: prefs.appearance,
            light: prefs.appearance == Appearance::Light,
        }
    }

    /// Picks light or dark; only `Auto` looks at `system`.
    pub fn resolve(&mut self, system: WindowAppearance) {
        self.light = match self.appearance {
            Appearance::Dark => false,
            Appearance::Light => true,
            Appearance::Auto => matches!(
                system,
                WindowAppearance::Light | WindowAppearance::VibrantLight
            ),
        };
    }

    fn pick(&self, dark: u32, light: u32) -> u32 {
        if self.light {
            light
        } else {
            dark
        }
    }

    pub fn to_prefs(&self) -> UiPrefs {
        UiPrefs {
            frosted: self.frosted,
            opacity_pct: self.opacity_pct.min(100),
            glass_style: self.glass_style,
            review_mode: self.review_mode,
            appearance: self.appearance,
            auto_advance: self.auto_advance,
            keep_history: self.keep_history,
        }
    }

    pub fn window_background(&self) -> WindowBackgroundAppearance {
        if self.frosted {
            match self.glass_style {
                GlassStyle::FrostedLiquid => WindowBackgroundAppearance::FrostedLiquidGlass,
                GlassStyle::Liquid => WindowBackgroundAppearance::LiquidGlass,
            }
        } else {
            WindowBackgroundAppearance::Opaque
        }
    }

    fn scaled_alpha(&self, boost_pct: u8) -> u8 {
        if !self.frosted {
            return 0xff;
        }
        let pct = self.opacity_pct.saturating_add(boost_pct).min(100);
        (((u16::from(pct) * 255) / 100) as u8).max(self.min_alpha())
    }

    /// Light surfaces stay nearly opaque: dark text must read over whatever is behind.
    fn min_alpha(&self) -> u8 {
        if self.light {
            FLOATING_MIN_ALPHA
        } else {
            0
        }
    }

    pub fn bg_base_alpha(&self) -> u8 {
        if !self.frosted {
            return 0xff;
        }
        let alpha = (u32::from(self.opacity_pct.min(100)) * 255 * 45) / 10_000;
        (alpha as u8).max(self.min_alpha())
    }

    pub fn bg_sidebar_alpha(&self) -> u8 {
        self.scaled_alpha(10)
    }

    pub fn bg_pane_alpha(&self) -> u8 {
        self.scaled_alpha(0)
    }

    pub fn bg_base(&self) -> Rgba {
        with_alpha(
            self.pick(BG_BASE_HEX, LIGHT_BG_BASE_HEX),
            self.bg_base_alpha(),
        )
    }

    pub fn bg_menubar(&self) -> Rgba {
        with_alpha(
            self.pick(BG_MENUBAR_HEX, LIGHT_BG_CHROME_HEX),
            self.scaled_alpha(6),
        )
    }

    pub fn bg_sidebar(&self) -> Rgba {
        with_alpha(
            self.pick(BG_SIDEBAR_HEX, LIGHT_BG_CHROME_HEX),
            self.bg_sidebar_alpha(),
        )
    }

    pub fn bg_panel(&self) -> Rgba {
        with_alpha(
            self.pick(BG_PANEL_HEX, LIGHT_BG_SURFACE_HEX),
            self.scaled_alpha(12),
        )
    }

    /// Dropdown menus & tooltips stay opaque so underlying text remains crisp.
    pub fn bg_dropdown(&self) -> Rgba {
        with_alpha(self.pick(BG_PANEL_HEX, LIGHT_BG_SURFACE_HEX), 0xff)
    }

    /// Floating glass panels (Overview, View Settings, Command Palette) keep only a hint of
    /// translucency in glass modes so their text never competes with what is underneath.
    pub fn bg_floating(&self) -> Rgba {
        with_alpha(
            self.pick(BG_PANEL_HEX, LIGHT_BG_SURFACE_HEX),
            self.scaled_alpha(24).max(FLOATING_MIN_ALPHA),
        )
    }

    pub fn bg_pane(&self) -> Rgba {
        with_alpha(
            self.pick(BG_PANE_HEX, LIGHT_BG_SURFACE_HEX),
            self.bg_pane_alpha(),
        )
    }

    pub fn bg_header(&self) -> Rgba {
        with_alpha(
            self.pick(BG_HEADER_HEX, LIGHT_BG_CHROME_HEX),
            self.scaled_alpha(4),
        )
    }

    pub fn bg_card(&self) -> Rgba {
        with_alpha(
            self.pick(BG_CARD_HEX, LIGHT_BG_SURFACE_HEX),
            self.scaled_alpha(6),
        )
    }

    pub fn bg_card_active(&self) -> Rgba {
        with_alpha(
            self.pick(BG_CARD_ACTIVE_HEX, LIGHT_BG_CARD_ACTIVE_HEX),
            self.scaled_alpha(18),
        )
    }

    pub fn border(&self) -> Rgba {
        if self.frosted {
            with_alpha(self.pick(0xffffff, 0x000000), 0x1c)
        } else {
            with_alpha(self.pick(BORDER_HEX, LIGHT_BORDER_HEX), 0xff)
        }
    }

    pub fn border_focus(&self) -> Rgba {
        if self.frosted {
            with_alpha(self.pick(0xffffff, 0x000000), 0x52)
        } else {
            with_alpha(self.pick(BORDER_FOCUS_HEX, LIGHT_BORDER_FOCUS_HEX), 0xff)
        }
    }

    pub fn text_primary(&self) -> Rgba {
        with_alpha(self.pick(TEXT_PRIMARY_HEX, LIGHT_TEXT_PRIMARY_HEX), 0xff)
    }

    pub fn text_secondary(&self) -> Rgba {
        with_alpha(
            self.pick(TEXT_SECONDARY_HEX, LIGHT_TEXT_SECONDARY_HEX),
            0xff,
        )
    }

    pub fn text_muted(&self) -> Rgba {
        with_alpha(self.pick(TEXT_MUTED_HEX, LIGHT_TEXT_MUTED_HEX), 0xff)
    }

    pub fn notify(&self) -> Rgba {
        with_alpha(self.pick(NOTIFY_HEX, LIGHT_NOTIFY_HEX), 0xff)
    }

    pub fn diff_add(&self) -> Rgba {
        with_alpha(self.pick(DIFF_ADD_HEX, LIGHT_DIFF_ADD_HEX), 0xff)
    }

    pub fn diff_del(&self) -> Rgba {
        with_alpha(self.pick(DIFF_DEL_HEX, LIGHT_DIFF_DEL_HEX), 0xff)
    }

    pub fn diff_hunk(&self) -> Rgba {
        with_alpha(self.pick(DIFF_HUNK_HEX, LIGHT_DIFF_HUNK_HEX), 0xff)
    }

    // File lists stay off the app accent: neutral rows and controls, quiet status colours.
    pub fn list_text(&self) -> Rgba {
        with_alpha(self.pick(0xbfbfbf, 0x202020), 0xff)
    }

    pub fn list_icon(&self) -> Rgba {
        with_alpha(self.pick(0x8c8c8c, 0x606060), 0xff)
    }

    pub fn list_hover(&self) -> Rgba {
        with_alpha(self.pick(0xffffff, 0x000000), 0x14)
    }

    pub fn list_selected(&self) -> Rgba {
        with_alpha(self.pick(0xffffff, 0x000000), self.pick(0x22, 0x25) as u8)
    }

    pub fn list_guide(&self) -> Rgba {
        with_alpha(self.pick(0x585858, 0xa9a9a9), 0x66)
    }

    pub fn file_added(&self) -> Rgba {
        with_alpha(self.pick(0x73c991, 0x587c0c), 0xff)
    }

    pub fn file_modified(&self) -> Rgba {
        with_alpha(self.pick(0xe5ba7d, 0x895503), 0xff)
    }

    pub fn file_deleted(&self) -> Rgba {
        with_alpha(self.pick(0xf48771, 0xad0707), 0xff)
    }

    pub fn file_renamed(&self) -> Rgba {
        with_alpha(self.pick(0x73c991, 0x007100), 0xff)
    }

    /// Accent (unread, sync) at the given alpha.
    pub fn warm_orange(&self, alpha: u8) -> Rgba {
        with_alpha(self.pick(WARM_ORANGE_HEX, LIGHT_ACCENT_HEX), alpha)
    }

    /// Warm yellow (activity pulse) at the given alpha.
    pub fn warm_yellow(&self, alpha: u8) -> Rgba {
        with_alpha(self.pick(WARM_YELLOW_HEX, LIGHT_YELLOW_HEX), alpha)
    }

    /// Accent for icons and filled controls: off-white on dark, charcoal on light.
    pub fn icon(&self) -> Rgba {
        self.warm_orange(0xff)
    }

    /// Text and marks on an accent fill.
    pub fn on_accent(&self) -> Rgba {
        with_alpha(self.pick(LIGHT_TEXT_PRIMARY_HEX, WARM_ORANGE_HEX), 0xff)
    }

    pub fn ring_needs_input(&self) -> Rgba {
        with_alpha(self.pick(0xfbbf24, 0xb45309), 0xff)
    }

    pub fn ring_failed(&self) -> Rgba {
        with_alpha(self.pick(0xf87171, 0xbe123c), 0xff)
    }

    pub fn ring_review(&self) -> Rgba {
        with_alpha(self.pick(0xc084fc, 0x7e22ce), 0xff)
    }

    pub fn ring_finished(&self) -> Rgba {
        with_alpha(self.pick(0x4ade80, 0x15803d), 0xff)
    }

    pub fn ring_working(&self) -> Rgba {
        with_alpha(self.pick(0x60a5fa, 0x1d4ed8), 0xff)
    }

    pub fn diff_add_bg(&self) -> Rgba {
        with_alpha(self.pick(DIFF_ADD_HEX, LIGHT_DIFF_ADD_HEX), 0x1a)
    }

    pub fn diff_del_bg(&self) -> Rgba {
        with_alpha(self.pick(DIFF_DEL_HEX, LIGHT_DIFF_DEL_HEX), 0x1a)
    }

    /// Dimming layer behind a modal whose dark-mode strength is `alpha`.
    pub fn scrim(&self, alpha: u8) -> Rgba {
        with_alpha(0x000000, if self.light { alpha / 3 } else { alpha })
    }

    /// Fill of the top facet of the View icon.
    pub fn glass_fill(&self) -> Rgba {
        with_alpha(self.pick(0xffffff, 0x000000), self.pick(0x38, 0x1c) as u8)
    }

    /// Terminal text color to draw on `bg`: programs pick colors for dark terminals, so light
    /// mode swaps an unreadable one for near-black or near-white. Dark mode never changes it.
    pub fn readable(&self, fg: Rgba, bg: Rgba) -> Rgba {
        if !self.light || contrast(fg, bg) >= 3.0 {
            return fg;
        }
        let dark = self.text_primary();
        let pale = with_alpha(LIGHT_BG_SURFACE_HEX, 0xff);
        if contrast(dark, bg) >= contrast(pale, bg) {
            dark
        } else {
            pale
        }
    }

    /// Opacity of the terminal text in a pane that [`pane_dimmed`] picks.
    pub fn idle_opacity(&self) -> f32 {
        if self.light {
            LIGHT_IDLE_OPACITY
        } else {
            DARK_IDLE_OPACITY
        }
    }

    /// (background, text) of selected terminal cells.
    pub fn selection(&self) -> (Rgba, Rgba) {
        if self.light {
            (with_alpha(LIGHT_SELECTION_HEX, 0xff), self.text_primary())
        } else {
            (self.border_focus(), self.bg_base())
        }
    }

    pub fn cursor(&self) -> Rgba {
        // Translucent so the glyph under the cursor stays readable.
        Rgba {
            a: if self.light { 0.35 } else { 0.5 },
            ..self.text_primary()
        }
    }

    /// One of the 16 named terminal colors.
    pub fn ansi(&self, index: u8) -> Rgba {
        let i = usize::from(index & 15);
        let (r, g, b) = arvine_pty::ANSI16[i];
        let dark = u32::from_be_bytes([0, r, g, b]);
        with_alpha(self.pick(dark, LIGHT_ANSI16[i]), 0xff)
    }

    /// Exposed for automated tests verifying zero blue/color tint on structural surfaces.
    pub fn neutral_surface_rgb_hexes(&self) -> [(&'static str, u32); 13] {
        [
            ("bg_base", BG_BASE_HEX),
            ("bg_menubar", BG_MENUBAR_HEX),
            ("bg_sidebar", BG_SIDEBAR_HEX),
            ("bg_panel", BG_PANEL_HEX),
            ("bg_pane", BG_PANE_HEX),
            ("bg_header", BG_HEADER_HEX),
            ("bg_card", BG_CARD_HEX),
            ("bg_card_active", BG_CARD_ACTIVE_HEX),
            ("border", BORDER_HEX),
            ("border_focus", BORDER_FOCUS_HEX),
            ("text_primary", TEXT_PRIMARY_HEX),
            ("text_secondary", TEXT_SECONDARY_HEX),
            ("text_muted", TEXT_MUTED_HEX),
        ]
    }
}

/// Whether a pane's terminal is drawn weaker, so the pane that takes the keys stands out.
/// Not while typing goes to all panes (`sync`) or while the pane asks for the user.
/// A single or zoomed pane always has the focus.
pub fn pane_dimmed(focused: bool, sync: bool, has_notif: bool) -> bool {
    !focused && !sync && !has_notif
}

/// Dark-mode accent; the UI uses [`Theme::warm_orange`].
pub fn warm_orange(alpha: u8) -> Rgba {
    with_alpha(WARM_ORANGE_HEX, alpha)
}

/// Dark-mode warm yellow; the UI uses [`Theme::warm_yellow`].
pub fn warm_yellow(alpha: u8) -> Rgba {
    with_alpha(WARM_YELLOW_HEX, alpha)
}

/// WCAG contrast ratio of two colors, ignoring alpha.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let luminance = |c: Rgba| {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn with_alpha(rgb_hex: u32, alpha: u8) -> Rgba {
    rgba((rgb_hex << 8) | u32::from(alpha))
}

pub fn load_ui_prefs(home: &Path) -> UiPrefs {
    let path = home.join("ui.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return UiPrefs::default();
    };
    let Ok(file) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw) else {
        return UiPrefs::default();
    };
    // Apply one field at a time so an invalid value costs only that field.
    file.into_iter()
        .fold(UiPrefs::default(), |prefs, (key, value)| {
            let mut next = serde_json::json!(prefs);
            next[key] = value;
            serde_json::from_value(next).unwrap_or(prefs)
        })
}

pub fn save_ui_prefs(home: &Path, prefs: &UiPrefs) -> Result<(), String> {
    std::fs::create_dir_all(home)
        .map_err(|e| format!("create ui prefs dir {}: {e}", home.display()))?;
    let json =
        serde_json::to_string_pretty(prefs).map_err(|e| format!("serialize ui prefs: {e}"))?;
    std::fs::write(home.join("ui.json"), json).map_err(|e| format!("write ui.json: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_prefs_file_with_removed_keys_still_loads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = r#"{"frosted":true,"require_deny_reason":false,"auto_execute_approved":false,"preferred_editor":"Zed","review_mode":"Heavy"}"#;
        std::fs::write(dir.path().join("ui.json"), old).expect("write");
        let want = UiPrefs {
            frosted: true,
            review_mode: ReviewMode::Heavy,
            ..UiPrefs::default()
        };
        assert_eq!(load_ui_prefs(dir.path()), want);
    }

    #[test]
    fn partial_or_invalid_fields_keep_the_other_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let load = |json: &str| {
            std::fs::write(dir.path().join("ui.json"), json).expect("write");
            load_ui_prefs(dir.path())
        };
        let heavy = UiPrefs {
            review_mode: ReviewMode::Heavy,
            ..UiPrefs::default()
        };
        let mut saved = serde_json::json!(heavy);
        saved.as_object_mut().expect("object").remove("frosted");
        assert_eq!(load(&saved.to_string()), heavy);
        saved["glass_style"] = "Nope".into();
        saved["opacity_pct"] = 900.into();
        assert_eq!(load(&saved.to_string()), heavy);
    }

    #[test]
    fn non_default_prefs_survive_theme_and_disk_round_trip() {
        let prefs = UiPrefs {
            review_mode: ReviewMode::Heavy,
            ..UiPrefs::default()
        };
        let dir = tempfile::tempdir().expect("tempdir");
        save_ui_prefs(dir.path(), &Theme::from_prefs(prefs).to_prefs()).expect("save");
        assert_eq!(load_ui_prefs(dir.path()), prefs);
    }

    #[test]
    fn edit_review_prefs_are_on_in_an_old_file_and_survive_a_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("ui.json"), r#"{"frosted":true}"#).expect("write");
        let old = load_ui_prefs(dir.path());
        assert!(old.frosted && old.auto_advance && old.keep_history);
        for (auto_advance, keep_history) in [(false, true), (true, false)] {
            let prefs = UiPrefs {
                auto_advance,
                keep_history,
                ..old
            };
            save_ui_prefs(dir.path(), &Theme::from_prefs(prefs).to_prefs()).expect("save");
            assert_eq!(load_ui_prefs(dir.path()), prefs);
        }
    }

    #[test]
    fn floating_overlays_stay_legible_over_the_window() {
        for frosted in [false, true] {
            for glass_style in [GlassStyle::FrostedLiquid, GlassStyle::Liquid] {
                for opacity_pct in 0..=100 {
                    let t = Theme::from_prefs(UiPrefs {
                        frosted,
                        glass_style,
                        opacity_pct,
                        ..UiPrefs::default()
                    });
                    let (floating, window) = (t.bg_floating().a, t.bg_base().a);
                    let at = format!("frosted={frosted} {glass_style:?} {opacity_pct}%");
                    if frosted {
                        assert!(floating >= 0.92, "{at}: {floating}");
                        assert!(floating - window >= 0.4, "{at}: {floating} vs {window}");
                    } else {
                        assert!((floating - 1.0).abs() < f32::EPSILON, "{at}: {floating}");
                    }
                }
            }
        }
    }

    fn themed(appearance: Appearance) -> Theme {
        Theme::from_prefs(UiPrefs {
            appearance,
            ..UiPrefs::default()
        })
    }

    #[test]
    fn appearance_defaults_to_dark_persists_and_falls_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let load = |json: &str| {
            std::fs::write(dir.path().join("ui.json"), json).expect("write");
            load_ui_prefs(dir.path())
        };
        assert_eq!(load(r#"{"frosted":true}"#).appearance, Appearance::Dark);
        let bad = load(r#"{"appearance":"Sepia","frosted":true}"#);
        assert_eq!((bad.appearance, bad.frosted), (Appearance::Dark, true));
        for appearance in [Appearance::Dark, Appearance::Light, Appearance::Auto] {
            let mut theme = themed(appearance);
            theme.review_mode = ReviewMode::Heavy;
            save_ui_prefs(dir.path(), &theme.to_prefs()).expect("save");
            assert_eq!(load_ui_prefs(dir.path()).appearance, appearance);
        }
    }

    #[test]
    fn only_auto_follows_the_system() {
        use WindowAppearance::{Dark, Light, VibrantDark, VibrantLight};
        for system in [Dark, Light, VibrantDark, VibrantLight] {
            let resolved = |a| {
                let mut t = themed(a);
                t.resolve(system);
                t.light
            };
            assert!(!resolved(Appearance::Dark));
            assert!(resolved(Appearance::Light));
            assert_eq!(
                resolved(Appearance::Auto),
                matches!(system, Light | VibrantLight)
            );
        }
        assert_eq!(Appearance::Auto.window_override(), None);
        assert_eq!(Appearance::Light.window_override(), Some(Light));
        assert_eq!(Appearance::Dark.window_override(), Some(Dark));
    }

    #[test]
    fn light_text_and_terminal_colors_are_readable() {
        let t = themed(Appearance::Light);
        let mut colors = vec![
            t.text_primary(),
            t.text_secondary(),
            t.text_muted(),
            t.notify(),
            t.warm_orange(0xff),
            t.warm_yellow(0xff),
            t.diff_add(),
            t.diff_del(),
            t.diff_hunk(),
        ];
        colors.extend((0..16).map(|i| t.ansi(i)));
        for (n, color) in colors.into_iter().enumerate() {
            for bg in [t.bg_base(), t.bg_pane()] {
                assert!(contrast(color, bg) >= 3.0, "color {n}: {color:?} on {bg:?}");
            }
        }
        let (bg, fg) = t.selection();
        assert!(contrast(fg, bg) >= 3.0);
    }

    #[test]
    fn icon_colour_stands_out_on_every_surface() {
        for (appearance, hex) in [(Appearance::Dark, 0xfaf9f5), (Appearance::Light, 0x373734)] {
            let t = themed(appearance);
            assert_eq!(t.icon(), with_alpha(hex, 0xff));
            for (name, bg) in [
                ("sidebar", t.bg_sidebar()),
                ("header", t.bg_header()),
                ("floating", t.bg_floating()),
                ("base", t.bg_base()),
                ("menubar", t.bg_menubar()),
                ("panel", t.bg_panel()),
                ("dropdown", t.bg_dropdown()),
                ("card", t.bg_card()),
                ("active card", t.bg_card_active()),
            ] {
                let ratio = contrast(t.icon(), bg);
                assert!(ratio >= 3.0, "{appearance:?} {name}: {ratio}");
            }
        }
    }

    #[test]
    fn ring_colors_stand_out_on_both_sidebars() {
        for appearance in [Appearance::Dark, Appearance::Light] {
            let t = themed(appearance);
            let rings = [
                t.ring_needs_input(),
                t.ring_failed(),
                t.ring_review(),
                t.ring_finished(),
                t.ring_working(),
            ];
            for color in rings {
                assert!(contrast(color, t.bg_sidebar()) >= 3.0, "{color:?}");
            }
        }
    }

    #[test]
    fn light_glass_surfaces_stay_readable_over_black() {
        for glass_style in [GlassStyle::FrostedLiquid, GlassStyle::Liquid] {
            for opacity_pct in 0..=100 {
                let t = Theme::from_prefs(UiPrefs {
                    frosted: true,
                    glass_style,
                    opacity_pct,
                    appearance: Appearance::Light,
                    ..UiPrefs::default()
                });
                let surfaces = [
                    t.bg_base(),
                    t.bg_pane(),
                    t.bg_sidebar(),
                    t.bg_menubar(),
                    t.bg_header(),
                    t.bg_panel(),
                ];
                let mut texts = vec![t.text_primary(), t.text_secondary(), t.text_muted()];
                texts.extend((0..16).map(|i| t.ansi(i)));
                for s in surfaces {
                    let over_black = Rgba {
                        r: s.r * s.a,
                        g: s.g * s.a,
                        b: s.b * s.a,
                        a: 1.0,
                    };
                    for c in &texts {
                        let ratio = contrast(*c, over_black);
                        assert!(ratio >= 3.0, "{opacity_pct}% {c:?} on {s:?}: {ratio}");
                    }
                }
            }
        }
    }

    #[test]
    fn dark_values_are_unchanged() {
        let t = themed(Appearance::Dark);
        for (got, want) in [
            (t.bg_base(), 0x070707ff),
            (t.bg_pane(), 0x090909ff),
            (t.text_primary(), 0xf2f2f2ff),
            (t.warm_orange(0xff), 0xfaf9f5ff),
            (t.warm_yellow(0xff), 0xfacc15ff),
            (t.diff_add_bg(), 0x73c9911a),
            (t.diff_del_bg(), 0xe06c751a),
            (t.scrim(0xaa), 0x000000aa),
            (t.glass_fill(), 0xffffff38),
            (t.ansi(1), 0xe06c75ff),
            (t.ansi(15), 0xffffffff),
        ] {
            assert_eq!(got, rgba(want));
        }
        assert_eq!(t.selection(), (t.border_focus(), t.bg_base()));
    }

    #[test]
    fn modified_files_are_warm_and_added_files_are_not() {
        for appearance in [Appearance::Dark, Appearance::Light] {
            let t = themed(appearance);
            let (modified, added) = (t.file_modified(), t.file_added());
            assert!(modified.r - modified.g >= 32. / 255., "{appearance:?}");
            assert!(added.g >= added.r, "{appearance:?}");
        }
        let t = themed(Appearance::Light);
        for colour in [
            t.file_added(),
            t.file_modified(),
            t.file_deleted(),
            t.file_renamed(),
        ] {
            // The file list sits on the rail, which uses the sidebar background.
            let ratio = contrast(colour, t.bg_sidebar());
            assert!(ratio >= 4.5, "{colour:?}: {ratio}");
        }
    }

    #[test]
    fn file_list_colours_match_the_table_in_both_themes() {
        for (appearance, frosted) in [
            (Appearance::Dark, false),
            (Appearance::Dark, true),
            (Appearance::Light, false),
            (Appearance::Light, true),
        ] {
            let mut t = themed(appearance);
            t.frosted = frosted;
            for (got, dark, light) in [
                (t.list_text(), 0xbfbfbfff, 0x202020ff),
                (t.list_icon(), 0x8c8c8cff, 0x606060ff),
                (t.list_hover(), 0xffffff14, 0x00000014),
                (t.list_selected(), 0xffffff22, 0x00000025),
                (t.list_guide(), 0x58585866, 0xa9a9a966),
                (t.file_added(), 0x73c991ff, 0x587c0cff),
                (t.file_modified(), 0xe5ba7dff, 0x895503ff),
                (t.file_deleted(), 0xf48771ff, 0xad0707ff),
                (t.file_renamed(), 0x73c991ff, 0x007100ff),
            ] {
                let want = if t.light { light } else { dark };
                assert_eq!(got, rgba(want), "{appearance:?} frosted={frosted}");
            }
        }
    }
}
