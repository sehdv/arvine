//! The knobs of the switches and of the opacity slider stay visible on the accent.
//! No window can run here: colours come from the theme, their use is read from the source.

use arvine::theme::{Theme, UiPrefs};
use gpui::Rgba;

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

/// What is seen when `top` is painted on `under`.
fn over(top: Rgba, under: Rgba) -> Rgba {
    let mix = |t: f32, u: f32| t * top.a + u * (1. - top.a);
    Rgba {
        r: mix(top.r, under.r),
        g: mix(top.g, under.g),
        b: mix(top.b, under.b),
        a: 1.,
    }
}

#[test]
fn both_knobs_stand_out_on_every_track_in_every_theme() {
    for light in [false, true] {
        for frosted in [false, true] {
            for opacity_pct in [0, 36, 100] {
                let mut t = Theme::from_prefs(UiPrefs {
                    frosted,
                    opacity_pct,
                    ..UiPrefs::default()
                });
                t.light = light;
                let card = over(t.bg_card(), t.bg_floating());
                let (core, ring, filled) = (t.text_primary(), t.on_accent(), t.icon());
                let empty = over(t.border(), card);
                let table = [
                    ("switch knob on its track", t.on_accent(), filled),
                    ("slider ring on a filled step", ring, filled),
                    ("slider core on an empty step", core, empty),
                    ("slider core inside its ring", core, ring),
                ];
                for (what, a, b) in table {
                    let ratio = contrast(a, b);
                    assert!(
                        ratio >= 3.0,
                        "{what}, light {light} frosted {frosted} {opacity_pct}%: {ratio}"
                    );
                }
            }
        }
    }
}

/// Production source from `from` to `to`, each line trimmed and joined.
fn part(from: &str, to: &str) -> String {
    let src = include_str!("../src/gui/settings_overlay.rs");
    let src = &src[..src.find("#[cfg(test)]").expect("tests")];
    let flat: String = src.lines().map(str::trim).collect();
    let rest = &flat[flat.find(from).expect(from)..];
    rest[..rest.find(to).expect(to)].to_string()
}

#[test]
fn the_switch_and_the_slider_paint_those_colours() {
    let toggle = part("fn toggle(", "const OPACITY_TEXT_MIN_PX");
    for needle in [
        ".bg(if on { t.icon() } else { t.bg_card() })",
        ".bg(if on { t.on_accent() } else { t.text_muted() })",
        ".w(px(14.)).h(px(14.))",
        ".w(px(34.)).h(px(20.))",
        ".border_color(if on { t.border_focus() } else { t.border() })",
    ] {
        assert!(toggle.contains(needle), "{needle}");
    }
    let steps = part("let filled =", "let knob = ");
    let needle = ".bg(if filled { t.icon() } else { t.border() })";
    assert!(steps.contains(needle), "{needle}");
    let knob = part("let knob = ", "let view = cx.entity();");
    assert!(
        knob.contains(
            ".size(px(12.)).rounded(Radius::pill()).bg(t.text_primary())\
             .border_2().border_color(t.on_accent());"
        ),
        "{knob}"
    );
    assert!(!part("use ", "fn pending_files").contains("gpui::white()"));
}
