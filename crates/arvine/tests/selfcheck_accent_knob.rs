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
