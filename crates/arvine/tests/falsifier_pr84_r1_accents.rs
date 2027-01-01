#![allow(warnings, clippy::all)]
//! No picture of the app is orange or yellow, and what is painted on the accent stays readable.

use arvine::theme::{GlassStyle, Theme, UiPrefs};
use gpui::Rgba;
use std::path::{Path, PathBuf};

/// A clearly coloured pixel with a hue from orange to yellow.
fn is_warm(p: [u8; 4]) -> bool {
    let [r, g, b, a] = p.map(i32::from);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    // Red leads, blue is last, and green is at least a quarter of the way up: 15 to 60 degrees.
    a > 0 && max - min > 60 && r == max && b == min && (g - b) * 4 >= r - b
}

fn decode(bytes: &[u8], name: &str) -> Vec<[u8; 4]> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().expect(name);
    let mut data = vec![0; reader.output_buffer_size().expect(name)];
    let info = reader.next_frame(&mut data).expect(name);
    let data = &data[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgba => data
            .chunks_exact(4)
            .map(|p| [p[0], p[1], p[2], p[3]])
            .collect(),
        png::ColorType::Rgb => data
            .chunks_exact(3)
            .map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks_exact(2)
            .map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => data.iter().map(|v| [*v, *v, *v, 255]).collect(),
        other => panic!("{name}: unexpected {other:?}"),
    }
}

/// Every PNG inside an icon file.
fn ico_images(bytes: &[u8], name: &str) -> Vec<Vec<u8>> {
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let count = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
    (0..count)
        .map(|i| {
            let (len, at) = (word(6 + 16 * i + 8), word(6 + 16 * i + 12));
            let image = bytes[at..at + len].to_vec();
            assert!(
                image.starts_with(b"\x89PNG"),
                "{name}: image {i} is not a PNG"
            );
            image
        })
        .collect()
}

fn files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            files(&path, found);
        } else {
            found.push(path);
        }
    }
}

#[test]
fn keeps_every_picture_of_the_app_free_of_orange_and_yellow() {
    for hex in [0xf7630cu32, 0xe2550b, 0xfb923c, 0xc2560c, 0xfacc15] {
        let [_, r, g, b] = hex.to_be_bytes();
        assert!(is_warm([r, g, b, 255]), "the check misses {hex:06x}");
    }
    for hex in [0xfaf9f5u32, 0x373734, 0xffffff, 0xc4c1b5, 0x000000] {
        let [_, r, g, b] = hex.to_be_bytes();
        assert!(!is_warm([r, g, b, 255]), "the check refuses {hex:06x}");
    }
    let mut found = Vec::new();
    files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"),
        &mut found,
    );
    let mut pictures = 0;
    for path in found {
        let name = path.display().to_string();
        let bytes = std::fs::read(&path).expect(&name);
        let images = match path.extension().and_then(|e| e.to_str()) {
            Some("png") => vec![bytes],
            Some("ico") => ico_images(&bytes, &name),
            _ => continue,
        };
        for image in images {
            pictures += 1;
            let pixels = decode(&image, &name);
            assert!(!pixels.is_empty(), "{name} is empty");
            let warm = pixels.iter().filter(|p| is_warm(**p)).count();
            assert_eq!(warm, 0, "{name}: orange or yellow pixels");
        }
    }
    assert!(pictures >= 3, "only {pictures} pictures looked at");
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

fn over(top: Rgba, under: Rgba, opacity: f32) -> Rgba {
    let a = top.a * opacity;
    let mix = |t: f32, u: f32| t * a + u * (1. - a);
    Rgba {
        r: mix(top.r, under.r),
        g: mix(top.g, under.g),
        b: mix(top.b, under.b),
        a: 1.,
    }
}

/// A main button is drawn at 90% while the pointer is on it, over any glass and any desktop.
#[test]
fn keeps_a_main_button_readable_while_it_is_hovered() {
    let mut cases = 0;
    for light in [false, true] {
        for frosted in [false, true] {
            for glass_style in [GlassStyle::FrostedLiquid, GlassStyle::Liquid] {
                for opacity_pct in 0..=100 {
                    let mut t = Theme::from_prefs(UiPrefs {
                        frosted,
                        glass_style,
                        opacity_pct,
                        ..UiPrefs::default()
                    });
                    t.light = light;
                    for desktop in [gpui::rgb(0x000000), gpui::rgb(0xffffff)] {
                        for surface in [t.bg_panel(), t.bg_card(), t.bg_base(), t.bg_floating()] {
                            for opacity in [1.0, 0.9] {
                                let behind = over(surface, desktop, 1.0);
                                let fill = over(t.icon(), behind, opacity);
                                let text = over(t.on_accent(), behind, opacity);
                                let ratio = contrast(text, fill);
                                assert!(
                                    ratio >= 4.5,
                                    "light={light} frosted={frosted} {glass_style:?} \
                                     {opacity_pct}% at {opacity} on {surface:?}: {ratio}"
                                );
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 2 * 2 * 2 * 101 * 2 * 4 * 2);
}
