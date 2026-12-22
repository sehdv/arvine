use std::path::Path;

use arvine_mux::review::ReviewMode;
use gpui::{px, rgba, Pixels, Rgba, WindowBackgroundAppearance};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub frosted: bool,
    pub opacity_pct: u8,
    pub glass_style: GlassStyle,
    pub review_mode: ReviewMode,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            frosted: false,
            opacity_pct: DEFAULT_OPACITY_PCT,
            glass_style: GlassStyle::FrostedLiquid,
            review_mode: ReviewMode::No,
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

// Semantic accents (used strictly for notifications & git diff lines).
const NOTIFY_HEX: u32 = 0xe5e5e5;

/// Warm accents (deliberately outside the neutral surface set).
pub const WARM_ORANGE_HEX: u32 = 0xfb923c;
pub const WARM_YELLOW_HEX: u32 = 0xfacc15;
const DIFF_ADD_HEX: u32 = 0x73c991;
const DIFF_DEL_HEX: u32 = 0xe06c75;
const DIFF_HUNK_HEX: u32 = 0xa3a3a3;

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
        }
    }

    pub fn to_prefs(&self) -> UiPrefs {
        UiPrefs {
            frosted: self.frosted,
            opacity_pct: self.opacity_pct.min(100),
            glass_style: self.glass_style,
            review_mode: self.review_mode,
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
        ((u16::from(pct) * 255) / 100) as u8
    }

    pub fn bg_base_alpha(&self) -> u8 {
        if !self.frosted {
            return 0xff;
        }
        ((u32::from(self.opacity_pct.min(100)) * 255 * 45) / 10_000) as u8
    }

    pub fn bg_sidebar_alpha(&self) -> u8 {
        self.scaled_alpha(10)
    }

    pub fn bg_pane_alpha(&self) -> u8 {
        self.scaled_alpha(0)
    }

    pub fn bg_base(&self) -> Rgba {
        with_alpha(BG_BASE_HEX, self.bg_base_alpha())
    }

    pub fn bg_menubar(&self) -> Rgba {
        with_alpha(BG_MENUBAR_HEX, self.scaled_alpha(6))
    }

    pub fn bg_sidebar(&self) -> Rgba {
        with_alpha(BG_SIDEBAR_HEX, self.bg_sidebar_alpha())
    }

    pub fn bg_panel(&self) -> Rgba {
        with_alpha(BG_PANEL_HEX, self.scaled_alpha(12))
    }

    /// Dropdown menus & tooltips stay opaque so underlying text remains crisp.
    pub fn bg_dropdown(&self) -> Rgba {
        with_alpha(BG_PANEL_HEX, 0xff)
    }

    /// Floating glass panels (Overview, View Settings, Command Palette) keep only a hint of
    /// translucency in glass modes so their text never competes with what is underneath.
    pub fn bg_floating(&self) -> Rgba {
        with_alpha(BG_PANEL_HEX, self.scaled_alpha(24).max(FLOATING_MIN_ALPHA))
    }

    pub fn bg_pane(&self) -> Rgba {
        with_alpha(BG_PANE_HEX, self.bg_pane_alpha())
    }

    pub fn bg_header(&self) -> Rgba {
        with_alpha(BG_HEADER_HEX, self.scaled_alpha(4))
    }

    pub fn bg_card(&self) -> Rgba {
        with_alpha(BG_CARD_HEX, self.scaled_alpha(6))
    }

    pub fn bg_card_active(&self) -> Rgba {
        with_alpha(BG_CARD_ACTIVE_HEX, self.scaled_alpha(18))
    }

    pub fn border(&self) -> Rgba {
        if self.frosted {
            rgba(0xffffff1c)
        } else {
            with_alpha(BORDER_HEX, 0xff)
        }
    }

    pub fn border_focus(&self) -> Rgba {
        if self.frosted {
            rgba(0xffffff52)
        } else {
            with_alpha(BORDER_FOCUS_HEX, 0xff)
        }
    }

    pub fn text_primary(&self) -> Rgba {
        with_alpha(TEXT_PRIMARY_HEX, 0xff)
    }

    pub fn text_secondary(&self) -> Rgba {
        with_alpha(TEXT_SECONDARY_HEX, 0xff)
    }

    pub fn text_muted(&self) -> Rgba {
        with_alpha(TEXT_MUTED_HEX, 0xff)
    }

    pub fn notify(&self) -> Rgba {
        with_alpha(NOTIFY_HEX, 0xff)
    }

    pub fn diff_add(&self) -> Rgba {
        with_alpha(DIFF_ADD_HEX, 0xff)
    }

    pub fn diff_del(&self) -> Rgba {
        with_alpha(DIFF_DEL_HEX, 0xff)
    }

    pub fn diff_hunk(&self) -> Rgba {
        with_alpha(DIFF_HUNK_HEX, 0xff)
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

/// Warm orange (unread, sync) at the given alpha.
pub fn warm_orange(alpha: u8) -> Rgba {
    with_alpha(WARM_ORANGE_HEX, alpha)
}

/// Warm yellow (activity pulse) at the given alpha.
pub fn warm_yellow(alpha: u8) -> Rgba {
    with_alpha(WARM_YELLOW_HEX, alpha)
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
}
