//! The two sides of a changed image file, as small pictures loaded within fixed limits.

use std::fs;
use std::io::{Cursor, ErrorKind, Read};
use std::path::{Component, Path};
use std::process::{Command, Output};
use std::time::Duration;

use arvine_mux::git::output_with_timeout;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageError, ImageReader, Limits, RgbaImage};

const EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff"];
const MAX_FILE: u64 = 20 * 1024 * 1024;
const MAX_SIDE: u32 = 12_000;
const MAX_ALLOC: u64 = 256 * 1024 * 1024;
/// The box a shown picture fits in.
const SHOWN: u32 = 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

const NOT_A_PICTURE: &str = "The file is not a picture that can be shown.";
const DAMAGED: &str = "The picture is damaged and cannot be shown.";
const TOO_LARGE: &str = "The picture is too large to show.";
const OUTSIDE: &str = "The path does not stay inside the repository.";
const LINK: &str = "The path is a link, which is not followed.";
const NOT_A_FILE: &str = "The path is not a regular file.";
const WINDOWS_NAME: &str = "Windows cannot read a file of this name.";
const CHANGED: &str = "The file changed while it was read.";
const UNREAD: &str = "The file could not be read.";
const GIT_FAILED: &str = "Git could not read the last commit.";

pub struct Picture {
    /// The real size, turned as the picture is shown.
    pub width: u32,
    pub height: u32,
    /// The size of the file.
    pub bytes: u64,
    pub shown: RgbaImage,
}

pub enum Side {
    Absent,
    Picture(Picture),
    Unreadable(String),
}

pub struct ImageDiff {
    pub before: Side,
    pub after: Side,
}

/// A file's bytes, None where it does not exist, or why it cannot be read.
type Contents = Result<Option<Vec<u8>>, &'static str>;

pub fn is_image(path: &str) -> bool {
    let extension = Path::new(path).extension().and_then(|e| e.to_str());
    extension.is_some_and(|e| EXTENSIONS.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// The file in HEAD and on disk. `repo` is the root of the worktree. Blocking.
pub fn load(repo: &Path, path: &str) -> ImageDiff {
    if !stays_inside(path) {
        return ImageDiff {
            before: side(Err(OUTSIDE)),
            after: side(Err(OUTSIDE)),
        };
    }
    ImageDiff {
        before: side(in_head(repo, path)),
        after: side(on_disk(repo, path)),
    }
}

pub fn picture(bytes: &[u8]) -> Side {
    match decode(bytes) {
        Ok(picture) => Side::Picture(picture),
        Err(why) => Side::Unreadable(why.into()),
    }
}

fn side(contents: Contents) -> Side {
    match contents {
        Ok(Some(bytes)) => picture(&bytes),
        Ok(None) => Side::Absent,
        Err(why) => Side::Unreadable(why.into()),
    }
}

fn decode(bytes: &[u8]) -> Result<Picture, &'static str> {
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if len > MAX_FILE {
        return Err(TOO_LARGE);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| DAMAGED)?;
    if reader.format().is_none() {
        return Err(NOT_A_PICTURE);
    }
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().map_err(said)?;
    // As `ImageReader::decode` does: the decoder gets what the pixels leave free.
    limits.reserve(decoder.total_bytes()).map_err(said)?;
    decoder.set_limits(limits).map_err(said)?;
    // A tag that cannot be read turns nothing.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(said)?;

    let (mut width, mut height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return Err(DAMAGED);
    }
    if width > SHOWN || height > SHOWN {
        image = image.thumbnail(SHOWN, SHOWN);
    }
    // Turned after scaling, which copies far less.
    image.apply_orientation(orientation);
    if matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    ) {
        std::mem::swap(&mut width, &mut height);
    }
    Ok(Picture {
        width,
        height,
        bytes: len,
        shown: image.into_rgba8(),
    })
}

fn said(error: ImageError) -> &'static str {
    match error {
        ImageError::Limits(_) => TOO_LARGE,
        ImageError::Unsupported(_) => NOT_A_PICTURE,
        _ => DAMAGED,
    }
}

/// Only plain names with `/` between them: nothing absolute, no `.` and no `..`.
/// Windows calls the start of `a:b` a drive: HEAD may hold such a name, and the disk walk refuses it.
fn stays_inside(path: &str) -> bool {
    !path.contains('\0')
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && !Path::new(path).has_root()
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::Prefix(_)))
}

fn in_head(repo: &Path, path: &str) -> Contents {
    // Git for Windows takes a bare "a:b" for a drive; "./" keeps it a name.
    let relative = format!("./{path}");
    let listed = git(repo, &["ls-tree", "-z", "-l", "HEAD", "--", &relative])?;
    if !listed.status.success() {
        // Exit 1 means there is no commit yet.
        let head = git(repo, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
        return match head.status.code() {
            Some(1) => Ok(None),
            _ => Err(GIT_FAILED),
        };
    }
    // Each record is "mode type id size<TAB>path".
    let entry = listed.stdout.split(|b| *b == 0).find_map(|record| {
        let tab = record.iter().position(|b| *b == b'\t')?;
        let (meta, name) = record.split_at(tab);
        (&name[1..] == path.as_bytes()).then(|| String::from_utf8_lossy(meta))
    });
    let Some(entry) = entry else {
        return Ok(None);
    };
    let mut fields = entry.split_whitespace();
    let (Some(mode), Some(_), Some(id), Some(size)) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Err(GIT_FAILED);
    };
    match mode {
        "100644" | "100755" => {}
        "120000" => return Err(LINK),
        _ => return Err(NOT_A_FILE),
    }
    // "BAD" stands for the size of a blob that is missing.
    let size: u64 = size.parse().map_err(|_| GIT_FAILED)?;
    // Checked before the blob is read, so a huge one never reaches memory.
    if size > MAX_FILE {
        return Err(TOO_LARGE);
    }
    let blob = git(repo, &["cat-file", "blob", id])?;
    if !blob.status.success() {
        return Err(GIT_FAILED);
    }
    Ok(Some(blob.stdout))
}

fn git(repo: &Path, args: &[&str]) -> Result<Output, &'static str> {
    let mut git = Command::new("git");
    git.arg("-C")
        .arg(repo)
        .arg("--literal-pathspecs")
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0");
    output_with_timeout(&mut git, TIMEOUT).map_err(|_| GIT_FAILED)
}

/// Reads the file without following a link anywhere below `repo`.
// shortcut: a link swapped in between the check and the open is followed; open each part
// without following links if something hostile can write to the worktree while it is shown.
fn on_disk(repo: &Path, path: &str) -> Contents {
    let mut file = repo.to_path_buf();
    let mut parts = path.split('/').peekable();
    let mut checked = 0;
    while let Some(part) = parts.next() {
        if cfg!(windows) && windows_reads_otherwise(part) {
            return Err(WINDOWS_NAME);
        }
        file.push(part);
        let meta = match fs::symlink_metadata(&file) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(UNREAD),
        };
        if meta.is_symlink() {
            return Err(LINK);
        }
        if parts.peek().is_some() {
            // A file where a folder was: the path is gone.
            if meta.is_file() {
                return Ok(None);
            }
        } else if !meta.is_file() {
            return Err(NOT_A_FILE);
        }
        checked = meta.len();
    }
    if checked > MAX_FILE {
        return Err(TOO_LARGE);
    }
    let open = fs::File::open(&file).map_err(|_| UNREAD)?;
    let meta = open.metadata().map_err(|_| UNREAD)?;
    if !meta.is_file() || meta.len() != checked {
        return Err(CHANGED);
    }
    let mut bytes = Vec::new();
    // One byte over the limit, so a file that grows is reported as too large.
    open.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNREAD)?;
    Ok(Some(bytes))
}

/// Another folder level, a stream of another file, a trailing dot or space that is dropped,
/// or a device.
fn windows_reads_otherwise(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    name.contains([':', '\\'])
        || name.ends_with(['.', ' '])
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || port.is_some_and(|number| {
            let mut digits = number.chars();
            matches!(digits.next(), Some('0'..='9' | '¹' | '²' | '³')) && digits.next().is_none()
        })
}
