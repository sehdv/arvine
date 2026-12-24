//! Guard for the list colours that came with the file type icons: only the light or dark
//! choice changes them, they stay off the app accent, and names stay readable on the rail.
//! Rules only, no colour values, so that the values can still be tuned.
#![allow(warnings, clippy::all)]

use arvine::theme::{Appearance, GlassStyle, Theme, UiPrefs};
use gpui::{Rgba, WindowAppearance};

/// Colours that names, status letters and counts are written in.
fn inks(t: &Theme) -> [(&'static str, Rgba); 5] {
    [
        ("list_text", t.list_text()),
        ("file_added", t.file_added()),
        ("file_modified", t.file_modified()),
        ("file_deleted", t.file_deleted()),
        ("file_renamed", t.file_renamed()),
    ]
}

fn marks(t: &Theme) -> [(&'static str, Rgba); 4] {
    [
        ("list_icon", t.list_icon()),
        ("list_hover", t.list_hover()),
        ("list_selected", t.list_selected()),
        ("list_guide", t.list_guide()),
    ]
}

fn luminance(c: Rgba) -> f32 {
    let linear = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn keeps_list_colours_following_the_resolved_theme_off_the_accent_and_readable() {
    let appearances = [Appearance::Dark, Appearance::Light, Appearance::Auto];
    let systems = [
        WindowAppearance::Light,
        WindowAppearance::VibrantLight,
        WindowAppearance::Dark,
        WindowAppearance::VibrantDark,
    ];
    let mut cases = 0;
    for appearance in appearances {
        for system in systems {
            for frosted in [false, true] {
                for glass_style in [GlassStyle::FrostedLiquid, GlassStyle::Liquid] {
                    for opacity_pct in [0, 36, 100, 255] {
                        let mut t = Theme::from_prefs(UiPrefs {
                            appearance,
                            frosted,
                            glass_style,
                            opacity_pct,
                            ..UiPrefs::default()
                        });
                        t.resolve(system);
                        let light = match appearance {
                            Appearance::Dark => false,
                            Appearance::Light => true,
                            Appearance::Auto => matches!(
                                system,
                                WindowAppearance::Light | WindowAppearance::VibrantLight
                            ),
                        };
                        let mut plain = Theme::from_frosted(false);
                        plain.light = light;
                        let at = format!(
                            "{appearance:?} {system:?} frosted={frosted} {glass_style:?} {opacity_pct}"
                        );
                        let got: Vec<_> = inks(&t).into_iter().chain(marks(&t)).collect();
                        let want: Vec<_> = inks(&plain).into_iter().chain(marks(&plain)).collect();
                        assert_eq!(got, want, "{at}");
                        for (name, colour) in got {
                            for accent in [t.icon(), t.warm_orange(0xff)] {
                                let hue = |c: Rgba| (c.r, c.g, c.b);
                                assert_ne!(hue(colour), hue(accent), "{name}: {at}");
                            }
                        }
                        for (name, ink) in inks(&t) {
                            let ratio = contrast(ink, plain.bg_sidebar());
                            assert!(ratio >= 3.0, "{name} has {ratio}: {at}");
                        }
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 3 * 4 * 2 * 2 * 4);
}
