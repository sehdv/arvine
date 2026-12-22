//! A clipboard image saved as a temp PNG, so its path can be typed into a pane.

use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{Image, ImageFormat};

/// Writes `image` as a new PNG in `dir` and returns its path. Blocking: run it off the UI thread.
pub fn save_png(image: &Image, dir: &Path) -> io::Result<PathBuf> {
    let png = to_png(image)?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    // A screenshot in a shared /tmp stays private.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("arvine-paste-{ts}-{n}.png"));
        match options.open(&path) {
            Ok(mut file) => return file.write_all(&png).map(|()| path),
            // Left by another process in the same millisecond: take the next number.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

fn to_png(image: &Image) -> io::Result<Vec<u8>> {
    if image.bytes.is_empty() {
        return Err(io::Error::other("clipboard image is empty"));
    }
    if image.format == ImageFormat::PNG {
        return Ok(image.bytes.clone());
    }
    let decoded = image::load_from_memory(&image.bytes).map_err(io::Error::other)?;
    let mut out = Cursor::new(Vec::new());
    decoded
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(io::Error::other)?;
    Ok(out.into_inner())
}

/// `path` quoted, if it needs it, for typing into a shell or agent prompt.
pub fn quote_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    let plain =
        |c: char| c.is_alphanumeric() || "/._-:~".contains(c) || (cfg!(windows) && c == '\\');
    if path.chars().all(plain) {
        path.into_owned()
    } else if !cfg!(windows) {
        format!("'{}'", path.replace('\'', r"'\''"))
    } else if path.contains(['$', '`']) {
        // PowerShell expands these inside double quotes.
        format!("'{}'", path.replace('\'', "''"))
    } else {
        format!("\"{path}\"")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

    fn encoded(format: image::ImageFormat) -> Vec<u8> {
        let pixels = image::RgbImage::from_pixel(2, 3, image::Rgb([200, 10, 10]));
        let mut out = Cursor::new(Vec::new());
        pixels.write_to(&mut out, format).expect("encode");
        out.into_inner()
    }

    #[test]
    fn png_bytes_are_written_unchanged() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bytes = encoded(image::ImageFormat::Png);
        let image = Image::from_bytes(ImageFormat::PNG, bytes.clone());
        let path = save_png(&image, dir.path()).expect("save");
        assert_eq!(std::fs::read(&path).expect("read"), bytes);
        let name = path.file_name().expect("name").to_string_lossy();
        assert!(name.starts_with("arvine-paste-") && name.ends_with(".png"));
    }

    #[test]
    fn other_formats_are_converted_to_png() {
        let dir = tempfile::tempdir().expect("tempdir");
        for (from, format) in [
            (image::ImageFormat::Bmp, ImageFormat::BMP),
            (image::ImageFormat::Jpeg, ImageFormat::JPEG),
            (image::ImageFormat::Tiff, ImageFormat::TIFF),
            (image::ImageFormat::Gif, ImageFormat::GIF),
            (image::ImageFormat::WebP, ImageFormat::WEBP),
        ] {
            let image = Image::from_bytes(format, encoded(from));
            let path = save_png(&image, dir.path()).expect("save");
            let written = std::fs::read(path).expect("read");
            assert!(written.starts_with(PNG_MAGIC));
            let decoded = image::load_from_memory(&written).expect("decode");
            assert_eq!((decoded.width(), decoded.height()), (2, 3));
        }
    }

    #[test]
    fn each_paste_gets_its_own_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let image = Image::from_bytes(ImageFormat::PNG, encoded(image::ImageFormat::Png));
        let first = save_png(&image, dir.path()).expect("save");
        let second = save_png(&image, dir.path()).expect("save");
        assert_ne!(first, second);
    }

    #[test]
    fn bad_images_leave_no_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        for image in [
            Image::empty(),
            Image::from_bytes(ImageFormat::BMP, b"not an image".to_vec()),
            Image::from_bytes(ImageFormat::SVG, b"<svg/>".to_vec()),
        ] {
            assert!(save_png(&image, dir.path()).is_err());
        }
        assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 0);
    }

    #[test]
    fn missing_directory_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let image = Image::from_bytes(ImageFormat::PNG, encoded(image::ImageFormat::Png));
        assert!(save_png(&image, &dir.path().join("gone")).is_err());
    }

    #[test]
    fn only_paths_that_need_it_are_quoted() {
        assert_eq!(quote_path(Path::new("/tmp/a-1.png")), "/tmp/a-1.png");
        let spaced = quote_path(Path::new("/tmp/a b.png"));
        let quote = if cfg!(windows) { '"' } else { '\'' };
        assert_eq!(spaced, format!("{quote}/tmp/a b.png{quote}"));
        let tricky = quote_path(Path::new("/tmp/$o'b.png"));
        let want = if cfg!(windows) {
            "'/tmp/$o''b.png'"
        } else {
            r"'/tmp/$o'\''b.png'"
        };
        assert_eq!(tricky, want);
    }
}
