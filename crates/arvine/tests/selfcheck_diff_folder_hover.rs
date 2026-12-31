//! The folder button of a changed file reacts to the pointer.
//! No window can run here: colours come from the theme, their use is read from the source.

use arvine::theme::{GlassStyle, Theme, UiPrefs};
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
fn the_button_paints_muted_at_rest_and_the_accent_on_hover() {
    let src = include_str!("../src/gui/diff_view.rs");
    let flat: String = src.lines().map(str::trim).collect();
    let start = flat.find(".id((\"diff-file-open\", idx))").expect("button");
    let rest = &flat[start..];
    let button = &rest[..rest.find(".id((\"diff-file-card\", idx))").expect("card")];
    for needle in [
        ".group(\"diff-file-open\")",
        ".hover(|s| s.bg(t.bg_base()))",
        "icons::icon(icons::FOLDER_OPEN,12.,t.text_muted(),)\
         .group_hover(\"diff-file-open\", |s| {s.text_color(t.icon())}),",
    ] {
        assert!(button.contains(needle), "{needle}\n{button}");
    }
    assert!(!button.contains("text_primary"), "{button}");
}

#[test]
fn hover_differs_from_rest_and_rest_reads_on_the_row() {
    let black = Rgba {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 1.,
    };
    let mut cases = 0;
    for light in [false, true] {
        for frosted in [false, true] {
            for glass_style in [GlassStyle::FrostedLiquid, GlassStyle::Liquid] {
                for opacity_pct in 0..=100 {
                    cases += 1;
                    let mut t = Theme::from_prefs(UiPrefs {
                        frosted,
                        glass_style,
                        opacity_pct,
                        ..UiPrefs::default()
                    });
                    t.light = light;
                    let at =
                        format!("light={light} frosted={frosted} {glass_style:?} {opacity_pct}%");
                    let ratio = contrast(t.text_muted(), t.icon());
                    assert!(ratio >= 1.8, "rest against hover, {at}: {ratio}");
                    let opaque = |c: Rgba| Rgba { a: 1., ..c };
                    let card = over(t.bg_card(), black);
                    // The row, the selected row, and the button's own hover fill on each.
                    let row = over(t.bg_base(), card);
                    let selected = over(t.bg_card_active(), card);
                    for (name, bg) in [
                        ("row", row),
                        ("selected row", selected),
                        ("button on the selected row", over(t.bg_base(), selected)),
                        ("button on the row", over(t.bg_base(), row)),
                        ("opaque row", opaque(t.bg_base())),
                        ("opaque selected row", opaque(t.bg_card_active())),
                    ] {
                        let ratio = contrast(t.text_muted(), bg);
                        assert!(ratio >= 3.0, "{name}, {at}: {ratio}");
                    }
                }
            }
        }
    }
    assert_eq!(cases, 2 * 2 * 2 * 101);
}
