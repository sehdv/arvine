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
        assert!(ico.len() >= 6 && &ico[0..4] == &[0, 0, 1, 0], "ICO magic");
    }

    let png_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/arvine-icon-256.png");
    if png_path.exists() {
        let png = std::fs::read(&png_path).expect("read arvine-icon-256.png");
        assert!(png.len() >= 26 && &png[..8] == &PNG_MAGIC, "PNG magic");
        assert_eq!(&png[12..16], b"IHDR");
        let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
        let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
        assert_eq!((w, h), (256, 256));
    }
}
