//! The folder button of a worktree row is muted at rest and takes the accent under the pointer.

use arvine::theme::{Appearance, GlassStyle, Theme, UiPrefs};
use gpui::{Rgba, WindowAppearance};

const SOURCE: &str = include_str!("../src/gui/worktrees_view.rs");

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

#[test]
fn the_folder_icon_is_muted_at_rest_and_accented_on_hover() {
    let source: String = SOURCE.chars().filter(|c| !c.is_whitespace()).collect();
    let (_, rest) = source.split_once("\"wt-reveal\"").expect("folder button");
    let (button, _) = rest.split_once("\"wt-rm\"").expect("remove button");
    assert!(
        button.contains(
            "icons::icon(icons::FOLDER_OPEN,12.,t.text_muted())\
             .group_hover(\"wt-reveal\",|s|s.text_color(t.icon()))"
        ),
        "{button}"
    );
    assert!(!button.contains("text_primary"), "{button}");
}

#[test]
fn hovering_is_visible_and_the_resting_icon_is_readable() {
    use WindowAppearance::{Dark, Light, VibrantDark, VibrantLight};
    for appearance in [Appearance::Dark, Appearance::Light, Appearance::Auto] {
        for system in [Dark, Light, VibrantDark, VibrantLight] {
            for frosted in [false, true] {
                for glass_style in [GlassStyle::FrostedLiquid, GlassStyle::Liquid] {
                    for opacity_pct in 0..=100 {
                        let mut t = Theme::from_prefs(UiPrefs {
                            appearance,
                            frosted,
                            glass_style,
                            opacity_pct,
                            ..UiPrefs::default()
                        });
                        t.resolve(system);
                        let at = format!(
                            "{appearance:?} {system:?} frosted={frosted} {glass_style:?} {opacity_pct}%"
                        );
                        let ratio = contrast(t.text_muted(), t.icon());
                        assert!(ratio >= 1.8, "rest to hover {at}: {ratio}");
                        for (name, bg) in [
                            ("active card", t.bg_card_active()),
                            ("panel", t.bg_panel()),
                            ("floating", t.bg_floating()),
                            ("sidebar", t.bg_sidebar()),
                            ("base", t.bg_base()),
                        ] {
                            // Flat, and as glass over a black desktop, the worst case on light.
                            let over_black = Rgba {
                                r: bg.r * bg.a,
                                g: bg.g * bg.a,
                                b: bg.b * bg.a,
                                a: 1.0,
                            };
                            for under in [bg, over_black] {
                                let ratio = contrast(t.text_muted(), under);
                                assert!(ratio >= 3.0, "{name} {at}: {ratio}");
                            }
                        }
                    }
                }
            }
        }
    }
}
