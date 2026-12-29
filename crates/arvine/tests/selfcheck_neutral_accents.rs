//! The accents are off-white on dark and charcoal on light; colours with a meaning stay.

use arvine::theme::{warm_orange, Appearance, GlassStyle, Theme, UiPrefs, WARM_ORANGE_HEX};
use gpui::{rgba, Rgba, WindowAppearance};

/// Every look of both themes, with whether it is light.
fn themes() -> Vec<(bool, Theme, String)> {
    use WindowAppearance::{Dark, Light, VibrantDark, VibrantLight};
    let mut all = Vec::new();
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
                        let light = appearance == Appearance::Light
                            || (appearance == Appearance::Auto
                                && matches!(system, Light | VibrantLight));
                        let at = format!(
                            "{appearance:?} {system:?} frosted={frosted} {glass_style:?} {opacity_pct}%"
                        );
                        all.push((light, t, at));
                    }
                }
            }
        }
    }
    all
}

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
fn the_accents_are_off_white_on_dark_and_charcoal_on_light() {
    let all = themes();
    assert_eq!(all.len(), 3 * 4 * 2 * 2 * 101);
    for (light, t, at) in all {
        let (accent, text) = if light {
            (0x3737_3400, 0xfaf9_f5ff)
        } else {
            (0xfaf9_f500, 0x1a1a_1aff)
        };
        assert_eq!(t.icon(), rgba(accent | 0xff), "{at}");
        assert_eq!(t.on_accent(), rgba(text), "{at}");
        for alpha in [0, 0x24, 0x88, 0x99, 0xff] {
            assert_eq!(
                t.warm_orange(alpha),
                rgba(accent | u32::from(alpha)),
                "{at}"
            );
        }
    }
    assert_eq!(WARM_ORANGE_HEX, 0xfaf9f5);
    for alpha in [0, 0x24, 0xff] {
        assert_eq!(warm_orange(alpha), rgba(0xfaf9_f500 | u32::from(alpha)));
    }
}

#[test]
fn text_on_the_accent_and_the_accent_on_surfaces_are_readable() {
    for (_, t, at) in themes() {
        let ratio = contrast(t.on_accent(), t.icon());
        assert!(ratio >= 7.0, "on_accent {at}: {ratio}");
        for (name, bg) in [
            ("base", t.bg_base()),
            ("menubar", t.bg_menubar()),
            ("sidebar", t.bg_sidebar()),
            ("header", t.bg_header()),
            ("panel", t.bg_panel()),
            ("dropdown", t.bg_dropdown()),
            ("floating", t.bg_floating()),
            ("card", t.bg_card()),
            ("active card", t.bg_card_active()),
        ] {
            let over_black = Rgba {
                r: bg.r * bg.a,
                g: bg.g * bg.a,
                b: bg.b * bg.a,
                a: 1.0,
            };
            for behind in [bg, over_black] {
                let ratio = contrast(t.icon(), behind);
                assert!(ratio >= 3.0, "{name} {at}: {ratio}");
            }
        }
    }
}

#[test]
fn colours_that_carry_a_meaning_are_unchanged() {
    for light in [false, true] {
        let mut t = Theme::from_frosted(false);
        t.light = light;
        for (name, got, dark, pale) in [
            ("ring input", t.ring_needs_input(), 0xfbbf24ff, 0xb45309ff),
            ("ring review", t.ring_review(), 0xc084fcff, 0x7e22ceff),
            ("ring finished", t.ring_finished(), 0x4ade80ff, 0x15803dff),
            ("ring working", t.ring_working(), 0x60a5faff, 0x1d4ed8ff),
            ("diff add", t.diff_add(), 0x73c991ff, 0x1a7f37ff),
            ("diff del", t.diff_del(), 0xe06c75ff, 0xc0343fff),
            ("diff hunk", t.diff_hunk(), 0xa3a3a3ff, 0x66665fff),
            ("diff add bg", t.diff_add_bg(), 0x73c9911a, 0x1a7f371a),
            ("diff del bg", t.diff_del_bg(), 0xe06c751a, 0xc0343f1a),
            ("file added", t.file_added(), 0x73c991ff, 0x587c0cff),
            ("file modified", t.file_modified(), 0xe5ba7dff, 0x895503ff),
            ("file deleted", t.file_deleted(), 0xf48771ff, 0xad0707ff),
            ("file renamed", t.file_renamed(), 0x73c991ff, 0x007100ff),
            ("warm yellow", t.warm_yellow(0xff), 0xfacc15ff, 0x8a6a00ff),
            ("notify", t.notify(), 0xe5e5e5ff, 0x262626ff),
            ("focus border", t.border_focus(), 0x5c5c5cff, 0x9a9a96ff),
            ("selection", t.selection().0, 0x5c5c5cff, 0xc9d8eeff),
            ("selected text", t.selection().1, 0x070707ff, 0x1a1a1aff),
            ("base", t.bg_base(), 0x070707ff, 0xf2f2f0ff),
            ("menubar", t.bg_menubar(), 0x0c0c0cff, 0xf7f7f5ff),
            ("sidebar", t.bg_sidebar(), 0x0e0e0eff, 0xf7f7f5ff),
            ("panel", t.bg_panel(), 0x101010ff, 0xffffffff),
            ("dropdown", t.bg_dropdown(), 0x101010ff, 0xffffffff),
            ("floating", t.bg_floating(), 0x101010ff, 0xffffffff),
            ("pane", t.bg_pane(), 0x090909ff, 0xffffffff),
            ("header", t.bg_header(), 0x131313ff, 0xf7f7f5ff),
            ("card", t.bg_card(), 0x171717ff, 0xffffffff),
            ("active card", t.bg_card_active(), 0x242424ff, 0xe9e9e6ff),
            ("border", t.border(), 0x2a2a2aff, 0xdededbff),
            ("text", t.text_primary(), 0xf2f2f2ff, 0x1a1a1aff),
            ("secondary text", t.text_secondary(), 0xb8b8b8ff, 0x454545ff),
            ("muted text", t.text_muted(), 0x808080ff, 0x6b6b68ff),
            ("list text", t.list_text(), 0xbfbfbfff, 0x202020ff),
            ("list icon", t.list_icon(), 0x8c8c8cff, 0x606060ff),
            ("list hover", t.list_hover(), 0xffffff14, 0x00000014),
            ("list selected", t.list_selected(), 0xffffff22, 0x00000025),
            ("list guide", t.list_guide(), 0x58585866, 0xa9a9a966),
            ("glass fill", t.glass_fill(), 0xffffff38, 0x0000001c),
        ] {
            let want = if light { pale } else { dark };
            assert_eq!(got, rgba(want), "{name} light={light}");
        }
        let cursor = Rgba {
            a: if light { 0.35 } else { 0.5 },
            ..t.text_primary()
        };
        assert_eq!(t.cursor(), cursor, "cursor light={light}");
        let ansi: [u32; 16] = if light {
            [
                0x1a1a1a, 0xc0343f, 0x1a7f37, 0x8a6100, 0x1f63c4, 0x9a36b5, 0x0e7480, 0x5c5c5c,
                0x6a6a66, 0xcc2430, 0x22803a, 0x946200, 0x2a6fd0, 0xa644c2, 0x0f7a87, 0x505050,
            ]
        } else {
            arvine_pty::ANSI16.map(|(r, g, b)| u32::from_be_bytes([0, r, g, b]))
        };
        for (i, hex) in (0u8..).zip(ansi) {
            assert_eq!(t.ansi(i), rgba((hex << 8) | 0xff), "ansi {i} light={light}");
        }
    }
}
