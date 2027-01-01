//! Which panes are drawn weaker, and that their text stays readable.

use arvine::theme::{pane_dimmed, Appearance, Theme, UiPrefs};
use gpui::Rgba;

fn themed(appearance: Appearance, frosted: bool) -> Theme {
    Theme::from_prefs(UiPrefs {
        appearance,
        frosted,
        ..UiPrefs::default()
    })
}

/// `fg` drawn at `alpha` over `under`.
fn blend(fg: Rgba, under: Rgba, alpha: f32) -> Rgba {
    let mix = |a: f32, b: f32| a * alpha + b * (1.0 - alpha);
    Rgba {
        r: mix(fg.r, under.r),
        g: mix(fg.g, under.g),
        b: mix(fg.b, under.b),
        a: 1.0,
    }
}

/// WCAG contrast ratio, ignoring alpha.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let lum = |c: Rgba| {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    };
    let (a, b) = (lum(a), lum(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn only_an_idle_pane_without_focus_sync_or_a_question_is_dimmed() {
    // focused, sync, has_notif, dimmed
    for (focused, sync, notif, want) in [
        (false, false, false, true),
        (false, false, true, false),
        (false, true, false, false),
        (false, true, true, false),
        (true, false, false, false),
        (true, false, true, false),
        (true, true, false, false),
        (true, true, true, false),
    ] {
        assert_eq!(
            pane_dimmed(focused, sync, notif),
            want,
            "focused={focused} sync={sync} notif={notif}"
        );
    }
}

#[test]
fn dimmed_default_text_stays_readable() {
    for (appearance, about) in [(Appearance::Dark, 0.65), (Appearance::Light, 0.87)] {
        for frosted in [false, true] {
            let t = themed(appearance, frosted);
            let alpha = t.idle_opacity();
            assert!((alpha - about).abs() < 0.005, "{appearance:?}: {alpha}");
            let ratio = contrast(blend(t.text_primary(), t.bg_pane(), alpha), t.bg_pane());
            assert!(ratio >= 3.0, "{appearance:?} frosted={frosted}: {ratio}");
        }
    }
}

/// Light mode lets a program's color through from 3:1 up; dimmed, on the pane's own background,
/// it keeps 2.5:1. Cells a program colored are not held to that: the GPU fades cell and text
/// each on its own.
#[test]
fn the_weakest_light_text_stays_readable_when_dimmed() {
    let t = themed(Appearance::Light, false);
    let pane = t.bg_pane();
    let alpha = t.idle_opacity();
    let rgb = |r: f32, g: f32, b: f32| Rgba { r, g, b, a: 1.0 };
    let level = |v: u16| f32::from(v) / 255.0;
    // Every gray, the named colors, and every 3rd level of each channel.
    let mut colors: Vec<Rgba> = (0..=255)
        .map(|v| rgb(level(v), level(v), level(v)))
        .collect();
    colors.extend((0..16).map(|i| t.ansi(i)));
    let levels: Vec<f32> = (0..=255).step_by(3).map(level).collect();
    for &r in &levels {
        for &g in &levels {
            colors.extend(levels.iter().map(|&b| rgb(r, g, b)));
        }
    }
    assert_eq!(colors.len(), 256 + 16 + 86 * 86 * 86);
    for fg in colors {
        let drawn = t.readable(fg, pane);
        let ratio = contrast(blend(drawn, pane, alpha), pane);
        assert!(ratio >= 2.5, "{fg:?}: {ratio}");
    }
}

/// `Auto` follows the system, so the strength of the dimming does too.
#[test]
fn the_opacity_follows_the_appearance_in_use() {
    use gpui::WindowAppearance::{Dark, Light, VibrantDark, VibrantLight};
    let fixed = |a| themed(a, false).idle_opacity();
    let (dark, light) = (fixed(Appearance::Dark), fixed(Appearance::Light));
    assert!(0.0 < dark && dark < light && light < 1.0, "{dark} {light}");
    for system in [Dark, Light, VibrantDark, VibrantLight] {
        for appearance in [Appearance::Dark, Appearance::Light, Appearance::Auto] {
            let mut t = themed(appearance, false);
            t.resolve(system);
            let want = if t.light { light } else { dark };
            assert_eq!(t.idle_opacity(), want, "{appearance:?} {system:?}");
        }
    }
}
