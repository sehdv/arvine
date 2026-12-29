//! The light theme's pointer highlight is charcoal; its falloff and the dark one are unchanged.

use arvine::theme::Theme;
use gpui::Rgba;

const LIGHT: &[u8] = include_bytes!("../assets/icons/sheen-light.png");
const DARK: &[u8] = include_bytes!("../assets/icons/sheen.png");
const SIDE: usize = 392;

fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// RGBA pixels, decoded without transformations so the file itself must be 8-bit RGBA.
fn light_pixels() -> Vec<u8> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(LIGHT))
        .read_info()
        .expect("header");
    let mut data = vec![0; reader.output_buffer_size().expect("size")];
    let info = reader.next_frame(&mut data).expect("pixels");
    assert_eq!((info.width as usize, info.height as usize), (SIDE, SIDE));
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    reader.finish().expect("end of file");
    data
}

#[test]
fn every_light_pixel_is_the_light_accent() {
    let mut theme = Theme::from_frosted(false);
    theme.light = true;
    let accent = theme.warm_orange(0xff);
    let want = [accent.r, accent.g, accent.b].map(|c| (c * 255.0).round() as u8);
    assert_eq!(want, [0x37, 0x37, 0x34]);
    let data = light_pixels();
    assert_eq!(data.len(), SIDE * SIDE * 4);
    let wrong = data
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3] != want)
        .count();
    assert_eq!(wrong, 0, "pixels of another colour, clear ones included");
}

#[test]
fn light_falloff_and_dark_sprite_are_unchanged() {
    let alpha = light_pixels().into_iter().skip(3).step_by(4);
    assert_eq!(fnv(alpha), 0xe3c7_0835_871b_22fd);
    assert_eq!(
        (DARK.len(), fnv(DARK.iter().copied())),
        (9084, 0x59a7_57f9_134d_4b3c)
    );
}

/// WCAG relative luminance.
fn luminance(c: Rgba) -> f32 {
    let lin = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

#[test]
fn muted_text_stays_readable_on_white_and_chrome() {
    let mut theme = Theme::from_frosted(false);
    theme.light = true;
    let data = light_pixels();
    let top = &data[(SIDE / 2 * SIDE + SIDE / 2) * 4..][..4];
    let [r, g, b, a] = [0, 1, 2, 3].map(|i| f32::from(top[i]) / 255.0);
    for under in [
        theme.bg_floating(),
        theme.bg_dropdown(),
        theme.bg_sidebar(),
        theme.bg_header(),
        theme.bg_menubar(),
    ] {
        let mix = |top: f32, bottom: f32| top * a + bottom * (1.0 - a);
        let lit = Rgba {
            r: mix(r, under.r),
            g: mix(g, under.g),
            b: mix(b, under.b),
            a: 1.0,
        };
        let ratio = (luminance(lit) + 0.05) / (luminance(theme.text_muted()) + 0.05);
        assert!(ratio >= 4.5, "{ratio} on {under:?}");
    }
}
