use std::path::PathBuf;

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

fn assets() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")
}

#[test]
fn rc_embeds_the_ico_as_resource_one() {
    let rc = std::fs::read_to_string(assets().join("arvine.rc")).expect("arvine.rc committed");
    assert!(rc.contains("1 ICON \"arvine.ico\""));
}

#[test]
fn build_rs_wires_arvine_ico_and_rc() {
    let build_rs =
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("build.rs"))
            .expect("build.rs committed");
    assert!(build_rs.contains("assets/arvine.ico"));
    assert!(build_rs.contains("assets/arvine.rc"));
}

#[test]
fn icon_slot_files_are_valid_when_present() {
    let ico_path = assets().join("arvine.ico");
    if ico_path.exists() {
        let ico = std::fs::read(&ico_path).expect("read arvine.ico");
        assert!(ico.len() >= 6 && ico[0..4] == [0, 0, 1, 0], "ICO magic");
    }

    let png_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/arvine-icon-256.png");
    if png_path.exists() {
        let png = std::fs::read(&png_path).expect("read arvine-icon-256.png");
        assert!(png.len() >= 26 && png[..8] == PNG_MAGIC, "PNG magic");
        assert_eq!(&png[12..16], b"IHDR");
        let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
        let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
        assert_eq!((w, h), (256, 256));
    }
}

/// The bytes at `at..at + len`, or a failure that says which read ran past the end.
fn bytes<'a>(ico: &'a [u8], at: usize, len: usize, what: &str) -> &'a [u8] {
    at.checked_add(len)
        .and_then(|end| ico.get(at..end))
        .unwrap_or_else(|| panic!("{what}: {len} bytes at {at} run past {} bytes", ico.len()))
}

fn number(ico: &[u8], at: usize, len: usize, what: &str) -> usize {
    bytes(ico, at, len, what)
        .iter()
        .rev()
        .fold(0, |n, &b| n << 8 | usize::from(b))
}

/// WCAG relative luminance.
fn luminance(rgb: &[u8]) -> f64 {
    let linear = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2])
}

fn assert_solid_with_letters(name: &str, data: &[u8], size: u32) {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder
        .read_info()
        .unwrap_or_else(|e| panic!("{name}: not a PNG: {e}"));
    let len = reader.output_buffer_size().expect("image fits in memory");
    let mut pixels = vec![0; len];
    let info = reader
        .next_frame(&mut pixels)
        .unwrap_or_else(|e| panic!("{name}: cannot decode: {e}"));
    assert_eq!((info.width, info.height), (size, size), "{name}: size");
    assert_eq!(info.color_type, png::ColorType::Rgba, "{name}: colour");

    let pixels = &pixels[..info.buffer_size()];
    let solid: Vec<&[u8; 4]> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] > 200)
        .collect();
    let share = |n: usize, of: usize| n as f64 / of.max(1) as f64;

    let covered = share(solid.len(), pixels.len() / 4);
    assert!(
        covered >= 0.70,
        "{name}: solid share {covered:.3} under 0.70"
    );
    let white = solid.iter().filter(|p| p[..3].iter().all(|&c| c >= 230));
    let white = share(white.count(), solid.len());
    assert!(
        white >= 0.10,
        "{name}: near white share {white:.3} under 0.10"
    );
    // White on the pixel reaches 4.5 to 1: 1.05 / (L + 0.05) >= 4.5.
    let dark = solid
        .iter()
        .filter(|p| 1.05 / (luminance(&p[..]) + 0.05) >= 4.5);
    let dark = share(dark.count(), solid.len());
    assert!(dark >= 0.50, "{name}: dark share {dark:.3} under 0.50");
}

#[test]
fn the_icon_is_solid_and_its_letters_stand_out() {
    let ico = std::fs::read(assets().join("arvine.ico")).expect("read arvine.ico");
    let count = number(&ico, 4, 2, "image count");
    assert!(count > 0, "arvine.ico holds no image");
    for entry in 0..count {
        let at = 6 + 16 * entry;
        // A size byte of 0 means 256.
        let size = match number(&ico, at, 1, "entry width") {
            0 => 256,
            n => n as u32,
        };
        let name = format!("arvine.ico {size} px");
        let len = number(&ico, at + 8, 4, &name);
        let offset = number(&ico, at + 12, 4, &name);
        assert_solid_with_letters(&name, bytes(&ico, offset, len, &name), size);
    }

    let png_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/arvine-icon-256.png");
    let png = std::fs::read(&png_path).expect("read arvine-icon-256.png");
    assert_solid_with_letters("arvine-icon-256.png", &png, 256);
}
