//! Loading the two sides of a changed image: formats, limits, hostile input and git.

use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use arvine::image_diff::{is_image, load, picture, ImageDiff, Picture, Side};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use tempfile::TempDir;

const MAX_FILE: usize = 20 * 1024 * 1024;
const FORMATS: [ImageFormat; 6] = [
    ImageFormat::Png,
    ImageFormat::Jpeg,
    ImageFormat::Gif,
    ImageFormat::Bmp,
    ImageFormat::WebP,
    ImageFormat::Tiff,
];

type Size = (u32, u32);

fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format).expect("encode");
    out.into_inner()
}

fn plain(width: u32, height: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_pixel(width, height, Rgb([200, 10, 10])))
}

fn png(width: u32, height: u32) -> Vec<u8> {
    encode(&plain(width, height), ImageFormat::Png)
}

fn shown(side: Side) -> Picture {
    match side {
        Side::Picture(picture) => picture,
        Side::Absent => panic!("a picture, not absent"),
        Side::Unreadable(why) => panic!("a picture, not: {why}"),
    }
}

/// The error of an unreadable side: one short sentence that names no path.
fn why(side: Side) -> String {
    let Side::Unreadable(why) = side else {
        panic!("expected an unreadable side");
    };
    assert!(!why.is_empty() && why.len() <= 100, "{why}");
    assert!(!why.contains(['\n', '/', '\\']), "{why}");
    why
}

fn real(side: Side) -> Size {
    let picture = shown(side);
    (picture.width, picture.height)
}

#[test]
fn only_picture_extensions_are_images() {
    for name in ["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff"] {
        assert!(is_image(&format!("a/b c.{name}")), "{name}");
        assert!(is_image(&format!("x.{}", name.to_uppercase())), "{name}");
        assert!(!is_image(name), "{name}");
        assert!(!is_image(&format!("x.{name}.txt")), "{name}");
    }
    for name in ["", "x.svg", "x.ico", "x.pngx", "x.", "png/readme"] {
        assert!(!is_image(name), "{name}");
    }
}

#[test]
fn every_format_loads_by_content_under_any_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    for format in FORMATS {
        let bytes = encode(&plain(7, 3), format);
        let len = u64::try_from(bytes.len()).expect("length");
        fs::write(dir.path().join("wrong.png"), &bytes).expect("write");
        for side in [picture(&bytes), load(dir.path(), "wrong.png").after] {
            let loaded = shown(side);
            assert_eq!((loaded.width, loaded.height), (7, 3), "{format:?}");
            assert_eq!(loaded.bytes, len, "{format:?}");
            assert_eq!(loaded.shown.dimensions(), (7, 3), "{format:?}");
        }
    }
}

#[test]
fn large_pictures_are_scaled_to_fit_and_small_ones_are_not_enlarged() {
    let cases: [(Size, Size); 9] = [
        ((1, 1), (1, 1)),
        ((1024, 1024), (1024, 1024)),
        ((1025, 1025), (1024, 1024)),
        ((2048, 512), (1024, 256)),
        ((512, 2048), (256, 1024)),
        ((1, 5000), (1, 1024)),
        ((5000, 1), (1024, 1)),
        ((12000, 1), (1024, 1)),
        ((1, 12000), (1, 1024)),
    ];
    for (size, small) in cases {
        let loaded = shown(picture(&png(size.0, size.1)));
        assert_eq!((loaded.width, loaded.height), size);
        assert_eq!(loaded.shown.dimensions(), small, "{size:?}");
    }
}

#[test]
fn transparent_and_16_bit_pictures_keep_their_colours() {
    for width in [4, 3000] {
        let clear = RgbaImage::from_pixel(width, 8, Rgba([9, 9, 9, 0]));
        let bytes = encode(&DynamicImage::ImageRgba8(clear), ImageFormat::Png);
        let loaded = shown(picture(&bytes));
        assert!(loaded.shown.pixels().all(|pixel| pixel.0[3] == 0));

        let deep = image::ImageBuffer::from_pixel(width, 8, Rgb([u16::MAX, 0x8080, 0]));
        let bytes = encode(&DynamicImage::ImageRgb16(deep), ImageFormat::Png);
        let loaded = shown(picture(&bytes));
        assert_eq!(loaded.shown.get_pixel(0, 0).0, [255, 128, 0, 255]);
    }
}

#[test]
fn the_file_limit_is_20_mib() {
    let mut bytes = png(2, 2);
    bytes.resize(MAX_FILE, 0);
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join("a.png");
    fs::write(&file, &bytes).expect("write");
    assert_eq!(real(picture(&bytes)), (2, 2));
    assert_eq!(real(load(dir.path(), "a.png").after), (2, 2));
    bytes.push(0);
    fs::write(&file, &bytes).expect("write");
    why(picture(&bytes));
    why(load(dir.path(), "a.png").after);
}

fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |c, _| {
            (c >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(c & 1))
        })
    })
}

/// A small PNG whose header claims another size, with a correct checksum.
fn claiming(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = encode(&DynamicImage::new_rgba8(1, 1), ImageFormat::Png);
    bytes.splice(16..24, [width.to_be_bytes(), height.to_be_bytes()].concat());
    let sum = crc(&bytes[12..29]).to_be_bytes();
    bytes.splice(29..33, sum);
    bytes
}

#[test]
fn huge_pictures_are_refused_as_too_large_before_decoding() {
    let too_large = why(picture(&png(12001, 1)));
    assert_eq!(why(picture(&png(1, 12001))), too_large);
    for (width, height) in [
        (12001, 12001),
        (100_000, 100_000),
        (i32::MAX.unsigned_abs(), 1),
        // Within the side limit, but over 256 MiB once decoded.
        (12000, 12000),
        (9000, 8000),
    ] {
        assert_eq!(why(picture(&claiming(width, height))), too_large);
    }
    let mut bmp = encode(&plain(1, 1), ImageFormat::Bmp);
    bmp.splice(
        18..26,
        [30_000i32.to_le_bytes(), 30_000i32.to_le_bytes()].concat(),
    );
    why(picture(&bmp));
    let mut gif = encode(&plain(1, 1), ImageFormat::Gif);
    gif.splice(6..10, [0xFF; 4]);
    why(picture(&gif));
}

fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed | 1;
    std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()[0]
    })
    .take(len)
    .collect()
}

/// Damaged bytes may still decode, but never to another size and never with a panic.
fn survives(bytes: &[u8]) {
    match picture(bytes) {
        Side::Picture(picture) => assert!(picture.width <= 12000 && picture.height <= 12000),
        side => drop(why(side)),
    }
}

#[test]
fn damaged_and_random_bytes_never_panic() {
    let mixed = RgbImage::from_fn(23, 17, |x, y| {
        Rgb(noise(u64::from(x * 31 + y), 3).try_into().expect("rgb"))
    });
    let mixed = DynamicImage::ImageRgb8(mixed);
    for format in FORMATS {
        let bytes = encode(&mixed, format);
        for cut in (0..bytes.len()).step_by(7).chain(0..32.min(bytes.len())) {
            survives(&bytes[..cut]);
        }
        for seed in 0..200 {
            let mut broken = bytes.clone();
            let at = usize::try_from(seed * 13).expect("offset") % bytes.len();
            let junk = noise(seed, 4);
            let end = broken.len().min(at + junk.len());
            broken.splice(at..end, junk);
            survives(&broken);
            let magic = [&bytes[..12], &noise(seed, 300)].concat();
            survives(&magic);
        }
    }
    for seed in 0..100 {
        survives(&noise(seed, 1000));
    }
    why(picture(b""));
    why(picture(b"<svg xmlns='http://www.w3.org/2000/svg'/>"));
}

/// A 2000 or 16 wide JPEG, red left and blue right, that a photo tag turns a quarter clockwise.
fn turned(width: u32, height: u32) -> Vec<u8> {
    let image = RgbImage::from_fn(width, height, |x, _| {
        Rgb(if x < width / 2 {
            [255, 0, 0]
        } else {
            [0, 0, 255]
        })
    });
    let mut bytes = encode(&DynamicImage::ImageRgb8(image), ImageFormat::Jpeg);
    let tag =
        b"\xff\xe1\0\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    bytes.splice(2..2, tag.iter().copied());
    bytes
}

#[test]
fn a_photo_is_turned_as_its_tag_says() {
    let loaded = shown(picture(&turned(16, 8)));
    assert_eq!((loaded.width, loaded.height), (8, 16));
    assert_eq!(loaded.shown.dimensions(), (8, 16));
    let [top, bottom] = [1, 14].map(|y| loaded.shown.get_pixel(4, y).0);
    assert!(top[0] > 200 && top[2] < 60, "{top:?}");
    assert!(bottom[2] > 200 && bottom[0] < 60, "{bottom:?}");

    let loaded = shown(picture(&turned(2000, 1000)));
    assert_eq!((loaded.width, loaded.height), (1000, 2000));
    assert_eq!(loaded.shown.dimensions(), (512, 1024));
}

#[test]
fn an_animation_shows_its_first_frame() {
    let mut bytes = Vec::new();
    let colours = [[255, 0, 0, 255], [0, 0, 255, 255]];
    let frames = colours.map(|c| image::Frame::new(RgbaImage::from_pixel(4, 4, Rgba(c))));
    image::codecs::gif::GifEncoder::new(&mut bytes)
        .encode_frames(frames)
        .expect("gif");
    let loaded = shown(picture(&bytes));
    assert_eq!(loaded.shown.get_pixel(0, 0).0, colours[0]);
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "core.autocrlf=false", "-c", "core.protectNTFS=false"])
        .args(args)
        .output()
        .expect("git");
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn repository() -> TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    git(dir.path(), &["init", "-q", "-b", "trunk"]);
    dir
}

fn put(root: &Path, name: &str, bytes: &[u8]) {
    let file = root.join(name);
    fs::create_dir_all(file.parent().expect("parent")).expect("folders");
    fs::write(file, bytes).expect("write");
}

fn commit(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "--allow-empty", "-m", "c"]);
}

/// Commits an entry that the file system here may not be able to hold.
fn commit_entry(root: &Path, mode: &str, id: &str, name: &str) {
    let entry = format!("{mode},{id},{name}");
    git(root, &["update-index", "--add", "--cacheinfo", &entry]);
    git(root, &["commit", "-q", "-m", "c"]);
}

fn blob(root: &Path, bytes: &[u8]) -> String {
    put(root, "scratch", bytes);
    let id = git(root, &["hash-object", "-w", "scratch"]);
    fs::remove_file(root.join("scratch")).expect("remove");
    id
}

#[test]
fn changed_added_and_deleted_files_have_their_sides() {
    let repo = repository();
    let root = repo.path();
    // Without commits.
    put(root, "a.png", &png(3, 2));
    let ImageDiff { before, after } = load(root, "a.png");
    assert!(matches!(before, Side::Absent));
    assert_eq!(real(after), (3, 2));
    git(root, &["add", "-A"]);
    assert!(matches!(load(root, "a.png").before, Side::Absent));

    commit(root);
    put(root, "a.png", &png(5, 4));
    put(root, "new.png", &png(1, 1));
    let ImageDiff { before, after } = load(root, "a.png");
    assert_eq!((real(before), real(after)), ((3, 2), (5, 4)));
    let added = load(root, "new.png");
    assert!(matches!(added.before, Side::Absent));
    assert_eq!(real(added.after), (1, 1));

    fs::remove_file(root.join("a.png")).expect("remove");
    let deleted = load(root, "a.png");
    assert_eq!(real(deleted.before), (3, 2));
    assert!(matches!(deleted.after, Side::Absent));
    let never = load(root, "gone/never.png");
    assert!(matches!(never.before, Side::Absent));
    assert!(matches!(never.after, Side::Absent));
}

#[test]
fn a_folder_that_became_a_file_leaves_nothing_after() {
    let repo = repository();
    let root = repo.path();
    put(root, "d/a.png", &png(3, 2));
    commit(root);
    fs::remove_dir_all(root.join("d")).expect("remove");
    put(root, "d", b"now a file");
    let diff = load(root, "d/a.png");
    assert_eq!(real(diff.before), (3, 2));
    assert!(matches!(diff.after, Side::Absent));
}

#[test]
fn outside_a_repository_only_the_disk_is_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    put(dir.path(), "a.png", &png(3, 2));
    let diff = load(dir.path(), "a.png");
    why(diff.before);
    assert_eq!(real(diff.after), (3, 2));
}

#[test]
fn odd_names_are_names_and_nothing_else() {
    let repo = repository();
    let root = repo.path();
    let names = [
        "a b/\u{e9} \u{4e2d}.png",
        "-x.png",
        "--help.png",
        "[a].png",
        "HEAD",
    ];
    for (width, name) in (2..).zip(names) {
        put(root, name, &png(width, 1));
    }
    put(root, "a.png", &png(100, 1));
    commit(root);
    for (width, name) in (2..).zip(names) {
        let diff = load(root, name);
        let sides = (real(diff.before), real(diff.after));
        assert_eq!(sides, ((width, 1), (width, 1)), "{name}");
    }
    for name in ["*.png", "?.png"] {
        assert!(matches!(load(root, name).before, Side::Absent), "{name}");
    }
}

#[test]
fn a_colon_in_a_name_is_not_revision_syntax() {
    let repo = repository();
    let root = repo.path();
    let id = blob(root, &png(3, 2));
    // `mktree` takes names that the index refuses on Windows.
    let mut mktree = Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("mktree")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git");
    let entry = format!("100644 blob {id}\ta:b.png\n");
    let mut stdin = mktree.stdin.take().expect("stdin");
    stdin.write_all(entry.as_bytes()).expect("write");
    drop(stdin);
    let out = mktree.wait_with_output().expect("git");
    assert!(out.status.success());
    let tree = String::from_utf8_lossy(&out.stdout);
    let made = git(root, &["commit-tree", "-m", "c", tree.trim()]);
    git(root, &["update-ref", "HEAD", &made]);
    assert_eq!(real(load(root, "a:b.png").before), (3, 2));
    if cfg!(windows) {
        // Here the name means a hidden stream of the file "a".
        put(root, "a", b"x");
        why(load(root, "a:b.png").after);
    } else {
        put(root, "a:b.png", &png(4, 4));
        assert_eq!(real(load(root, "a:b.png").after), (4, 4));
    }
}

#[cfg(windows)]
#[test]
fn names_that_windows_reads_as_something_else_are_refused() {
    let repo = repository();
    let root = repo.path();
    put(root, "a.png", &png(3, 2));
    put(root, "d/a.png", &png(3, 2));
    commit(root);
    for name in [
        "a.png.",
        "a.png ",
        "d./a.png",
        "d /a.png",
        "NUL",
        "con",
        "Com1.png",
        "d/LPT9.a.png",
        "aux .png",
        "CONOUT$",
        "a.png::$DATA",
        "d\\a.png",
    ] {
        why(load(root, name).after);
    }
    for name in ["console.png", "com.png", "nul_.png"] {
        assert!(matches!(load(root, name).after, Side::Absent), "{name}");
    }
}

#[test]
fn a_path_that_leaves_the_repository_is_never_read() {
    let outer = tempfile::tempdir().expect("tempdir");
    put(outer.path(), "x.png", &png(3, 2));
    put(outer.path(), "repo/d/x.png", &png(3, 2));
    let root = outer.path().join("repo");
    git(&root, &["init", "-q", "-b", "trunk"]);
    commit(&root);
    let absolute = outer.path().join("x.png");
    let inside = root.join("d/x.png");
    for name in [
        "../x.png",
        "d/../../x.png",
        "d/../d/x.png",
        "./d/x.png",
        "d//x.png",
        "d/x.png/",
        "/x.png",
        "",
        ".",
        "..",
        "d/x.png\0",
        absolute.to_str().expect("path"),
        inside.to_str().expect("path"),
    ] {
        let diff = load(&root, name);
        why(diff.before);
        why(diff.after);
    }
}

#[test]
fn folders_links_and_submodules_are_unreadable() {
    let repo = repository();
    let root = repo.path();
    put(root, "d.png/a.png", &png(3, 2));
    commit(root);
    let diff = load(root, "d.png");
    why(diff.before);
    why(diff.after);

    let target = blob(root, b"d.png/a.png");
    commit_entry(root, "120000", &target, "link.png");
    why(load(root, "link.png").before);
    let head = git(root, &["rev-parse", "HEAD"]);
    commit_entry(root, "160000", &head, "module.png");
    why(load(root, "module.png").before);
}

/// False where this system or user may not make the link.
#[cfg(unix)]
fn link(target: &Path, at: &Path) -> bool {
    std::os::unix::fs::symlink(target, at).is_ok()
}

#[cfg(windows)]
fn link(target: &Path, at: &Path) -> bool {
    if !target.is_dir() {
        return std::os::windows::fs::symlink_file(target, at).is_ok();
    }
    // A junction needs no special right.
    Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([at, target])
        .output()
        .is_ok_and(|out| out.status.success())
}

#[test]
fn a_link_on_disk_is_never_followed() {
    let outer = tempfile::tempdir().expect("tempdir");
    put(outer.path(), "out/a.png", &png(3, 2));
    put(outer.path(), "repo/in/a.png", &png(3, 2));
    let root = outer.path().join("repo");
    for (at, target) in [
        ("file-out.png", outer.path().join("out/a.png")),
        ("file-in.png", root.join("in").join("a.png")),
        ("gone.png", outer.path().join("nothing")),
    ] {
        let made = link(&target, &root.join(at));
        // Windows may refuse a link to a file.
        assert!(made || cfg!(windows), "{at}");
        if made {
            why(load(&root, at).after);
        }
    }
    for (at, target) in [
        ("out", outer.path().join("out")),
        ("again", root.join("in")),
    ] {
        if link(&target, &root.join(at)) {
            why(load(&root, &format!("{at}/a.png")).after);
            why(load(&root, at).after);
        } else {
            let may_fail = !cfg!(windows);
            assert!(may_fail, "a junction can always be made");
        }
    }
}

#[test]
fn pointers_and_oversized_blobs_are_unreadable() {
    let repo = repository();
    let root = repo.path();
    let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:0\nsize 9\n";
    put(root, "lfs.png", pointer);
    let mut big = png(2, 2);
    big.resize(MAX_FILE + 1, 0);
    put(root, "big.png", &big);
    big.pop();
    put(root, "full.png", &big);
    commit(root);
    for name in ["lfs.png", "big.png"] {
        let diff = load(root, name);
        why(diff.before);
        why(diff.after);
    }
    assert_eq!(real(load(root, "full.png").before), (2, 2));
}

/// The box rule: scaled by one factor, never enlarged, never nothing.
fn assert_fits(size: Size, small: Size) {
    let longest = size.0.max(size.1);
    let scale = (1024.0 / f64::from(longest)).min(1.0);
    for (real, shown) in [(size.0, small.0), (size.1, small.1)] {
        let exact = f64::from(real) * scale;
        assert!((1..=1024).contains(&shown), "{size:?} {small:?}");
        assert!(
            (f64::from(shown) - exact).abs() <= 1.0,
            "{size:?} {small:?}"
        );
    }
    assert_eq!(
        small.0.max(small.1),
        longest.min(1024),
        "{size:?} {small:?}"
    );
}

#[test]
fn every_size_and_colour_type_keeps_its_shape_and_colour() {
    let sides = [1, 2, 3, 7, 1023, 1024, 1025, 2047, 2049, 3001, 12000];
    let colour = Rgba([255, 0, 255, 255]);
    let mut cases = 0;
    for width in sides {
        for height in sides {
            if u64::from(width) * u64::from(height) > 1_100_000 {
                continue;
            }
            let base = DynamicImage::ImageRgba8(RgbaImage::from_pixel(width, height, colour));
            let kind = match cases % 6 {
                0 => base,
                1 => DynamicImage::ImageRgb8(base.to_rgb8()),
                2 => DynamicImage::ImageLumaA8(base.to_luma_alpha8()),
                3 => DynamicImage::ImageLuma16(base.to_luma16()),
                4 => DynamicImage::ImageRgba16(base.to_rgba16()),
                _ => DynamicImage::ImageLumaA16(base.to_luma_alpha16()),
            };
            let want = kind.to_rgba8().get_pixel(0, 0).0;
            let loaded = shown(picture(&encode(&kind, ImageFormat::Png)));
            assert_eq!((loaded.width, loaded.height), (width, height));
            assert_fits((width, height), loaded.shown.dimensions());
            let off = loaded
                .shown
                .pixels()
                .find(|p| p.0.iter().zip(want).any(|(a, b)| a.abs_diff(b) > 1));
            assert_eq!(off, None, "{width}x{height} {:?}", kind.color());
            cases += 1;
        }
    }
    assert_eq!(cases, 81);
}

/// `bytes`, a PNG, with one more chunk after its header.
fn with_chunk(mut bytes: Vec<u8>, kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let body = [&kind[..], data].concat();
    let len = u32::try_from(data.len()).expect("length");
    let chunk = [&len.to_be_bytes()[..], &body, &crc(&body).to_be_bytes()].concat();
    bytes.splice(33..33, chunk);
    bytes
}

/// Where the stored pixel (x, y) is shown, as the EXIF standard gives each tag.
fn placed(tag: u8, (x, y): Size, (w, h): Size) -> Size {
    match tag {
        2 => (w - 1 - x, y),
        3 => (w - 1 - x, h - 1 - y),
        4 => (x, h - 1 - y),
        5 => (y, x),
        6 => (h - 1 - y, x),
        7 => (h - 1 - y, w - 1 - x),
        8 => (y, w - 1 - x),
        _ => (x, y),
    }
}

#[test]
fn all_orientation_tags_are_followed() {
    for tag in 0..=9u8 {
        for (w, h) in [(3, 2), (2048, 1024)] {
            let stored = RgbImage::from_fn(w, h, |x, y| {
                let [column, row] = [(x, w), (y, h)].map(|(at, of)| at * 3 / of);
                Rgb([u8::try_from(column * 80 + row * 40).expect("shade"), 0, 0])
            });
            let exif = [
                &b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0"[..],
                &[tag, 0, 0, 0, 0, 0, 0],
            ]
            .concat();
            let bytes = encode(&DynamicImage::ImageRgb8(stored.clone()), ImageFormat::Png);
            let loaded = shown(picture(&with_chunk(bytes, b"eXIf", &exif)));
            let turned = (5..=8).contains(&tag);
            let real = if turned { (h, w) } else { (w, h) };
            assert_eq!((loaded.width, loaded.height), real, "tag {tag}");
            assert_fits(real, loaded.shown.dimensions());
            // The middle of each of the six areas, which scaling leaves alone.
            let small = loaded.shown.dimensions();
            let small_stored = if turned { (small.1, small.0) } else { small };
            for column in 0..3 {
                for row in 0..2 {
                    let at = |(w, h): Size| ((2 * column + 1) * w / 6, (2 * row + 1) * h / 4);
                    let (x, y) = at(small_stored);
                    let (to_x, to_y) = placed(tag, (x, y), small_stored);
                    let (from_x, from_y) = at((w, h));
                    let want = stored.get_pixel(from_x, from_y).0[0];
                    let got = loaded.shown.get_pixel(to_x, to_y).0[0];
                    assert_eq!(got, want, "tag {tag}, {w}x{h}, area {column},{row}");
                }
            }
        }
    }
}

#[test]
fn an_animated_png_shows_its_first_frame() {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_animated(2, 0).expect("animated");
    let mut writer = encoder.write_header().expect("header");
    for frame in [[255u8, 0, 0], [0, 0, 255]] {
        writer.write_image_data(&frame.repeat(4)).expect("frame");
    }
    writer.finish().expect("finish");
    let loaded = shown(picture(&bytes));
    assert_eq!(loaded.shown.get_pixel(0, 0).0, [255, 0, 0, 255]);
}

fn riff(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let len = u32::try_from(data.len()).expect("length");
    let pad = [0u8].repeat(data.len() % 2);
    [&kind[..], &len.to_le_bytes(), data, &pad].concat()
}

#[test]
fn an_animated_webp_shows_its_first_frame() {
    let frame = |colour: [u8; 4]| {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, Rgba(colour)));
        let file = encode(&image, ImageFormat::WebP);
        // Offset and size less one (3 bytes each), duration, flags, then the picture.
        let head = [0, 0, 0, 0, 0, 0, 3, 0, 0, 3, 0, 0, 100, 0, 0, 2];
        riff(b"ANMF", &[&head[..], &file[12..]].concat())
    };
    let body = [
        b"WEBP".to_vec(),
        riff(b"VP8X", &[0x12, 0, 0, 0, 3, 0, 0, 3, 0, 0]),
        riff(b"ANIM", &[0; 6]),
        frame([255, 0, 0, 255]),
        frame([0, 0, 255, 255]),
    ]
    .concat();
    let loaded = shown(picture(&riff(b"RIFF", &body)));
    assert_eq!((loaded.width, loaded.height), (4, 4));
    assert_eq!(loaded.shown.get_pixel(0, 0).0, [255, 0, 0, 255]);
}

#[test]
fn every_header_byte_can_be_wrong_without_a_panic() {
    let mut cases = 0;
    let mut files = FORMATS.map(|f| encode(&plain(9, 5), f)).to_vec();
    files.push(turned(16, 8));
    files.push(with_chunk(png(9, 5), b"eXIf", b"MM\0\x2a\xff\xff\xff\xff"));
    files.push(with_chunk(png(9, 5), b"iCCP", b"p\0\0junk"));
    for bytes in &files {
        // Both ends: TIFF keeps its tags at the end.
        let tail = bytes.len().saturating_sub(200);
        for at in (0..bytes.len().min(400)).chain(tail..bytes.len()) {
            for value in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut broken = bytes.clone();
                broken.splice(at..=at, [value]);
                survives(&broken);
                cases += 1;
            }
        }
    }
    assert!(cases > 4000, "{cases}");
}

#[test]
fn a_gif_frame_far_larger_than_its_screen_is_refused() {
    let mut bytes = encode(&plain(1, 1), ImageFormat::Gif);
    let frame = bytes
        .windows(9)
        .position(|w| w == [0x2C, 0, 0, 0, 0, 1, 0, 1, 0])
        .expect("image descriptor");
    bytes.splice(frame + 5..frame + 9, [0xFF; 4]);
    why(picture(&bytes));
}

/// No path, however spelled, shows a picture from above the repository.
#[test]
fn no_spelling_of_a_path_reads_above_the_repository() {
    let outer = tempfile::tempdir().expect("tempdir");
    for name in ["x.png", "d/x.png"] {
        put(outer.path(), name, &png(9, 9));
        put(outer.path(), &format!("repo/{name}"), &png(5, 5));
    }
    let root = outer.path().join("repo");
    git(&root, &["init", "-q", "-b", "trunk"]);
    commit(&root);
    let parts = ["..", ".", "", "d", "x.png", "..\\x.png", "d\\..", "C:", "~"];
    let mut paths: Vec<String> = parts.map(String::from).to_vec();
    for _ in 0..2 {
        let longer = paths
            .iter()
            .flat_map(|path| parts.map(|part| format!("{path}/{part}")));
        paths = paths.iter().cloned().chain(longer).collect();
    }
    paths.sort();
    paths.dedup();
    assert!(paths.len() > 700, "{}", paths.len());
    for path in &paths {
        let diff = load(&root, path);
        for side in [diff.before, diff.after] {
            if let Side::Picture(picture) = side {
                assert_eq!(picture.width, 5, "{path}");
            }
        }
    }
}

#[test]
fn a_repository_reached_through_a_link_is_read() {
    let outer = tempfile::tempdir().expect("tempdir");
    let real_root = outer.path().join("repo");
    put(&real_root, "d/a.png", &png(3, 2));
    git(&real_root, &["init", "-q", "-b", "trunk"]);
    commit(&real_root);
    let through = outer.path().join("through");
    if link(&real_root, &through) {
        let diff = load(&through, "d/a.png");
        assert_eq!((real(diff.before), real(diff.after)), ((3, 2), (3, 2)));
    } else {
        let may_fail = cfg!(windows);
        assert!(may_fail, "a link can be made here");
    }
}

#[test]
fn a_folder_that_became_a_link_is_not_read_through() {
    let outer = tempfile::tempdir().expect("tempdir");
    put(outer.path(), "out/a.png", &png(9, 9));
    let root = outer.path().join("repo");
    put(&root, "d/a.png", &png(3, 2));
    git(&root, &["init", "-q", "-b", "trunk"]);
    commit(&root);
    fs::remove_dir_all(root.join("d")).expect("remove");
    assert!(link(&outer.path().join("out"), &root.join("d")));
    for name in ["d/a.png", "d\\a.png"] {
        let diff = load(&root, name);
        if let Side::Picture(picture) = diff.after {
            panic!("{name} read {} wide through the link", picture.width);
        }
    }
    assert_eq!(real(load(&root, "d/a.png").before), (3, 2));
}

#[test]
fn a_damaged_repository_is_not_called_too_large_or_absent() {
    let too_large = why(picture(&png(12001, 1)));
    let repo = repository();
    let root = repo.path();
    put(root, "a.png", &png(3, 2));
    commit(root);
    for object in ["HEAD:a.png", "HEAD"] {
        let id = git(root, &["rev-parse", object]);
        let file = root.join(".git/objects").join(&id[..2]).join(&id[2..]);
        let mut writable = fs::metadata(&file).expect("object").permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        writable.set_readonly(false);
        fs::set_permissions(&file, writable).expect("permissions");
        fs::remove_file(&file).expect("remove");
        let diff = load(root, "a.png");
        assert_ne!(why(diff.before), too_large, "{object}");
        assert_eq!(real(diff.after), (3, 2));
    }
}

#[cfg(windows)]
#[test]
fn a_file_another_program_holds_is_unreadable() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    put(dir.path(), "a.png", &png(3, 2));
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.path().join("a.png"))
        .expect("open");
    why(load(dir.path(), "a.png").after);
    drop(held);
    assert_eq!(real(load(dir.path(), "a.png").after), (3, 2));
}

#[test]
fn names_no_file_system_takes_do_not_panic() {
    let repo = repository();
    let root = repo.path();
    put(root, "a.png", &png(3, 2));
    commit(root);
    for name in [
        "x".repeat(300),
        "y/".repeat(200) + "a.png",
        "<a>|\".b?.png".to_string(),
        "tab\there\n.png".to_string(),
    ] {
        let diff = load(root, &name);
        assert!(!matches!(diff.after, Side::Picture(_)), "{name}");
        assert!(!matches!(diff.before, Side::Picture(_)), "{name}");
    }
}
