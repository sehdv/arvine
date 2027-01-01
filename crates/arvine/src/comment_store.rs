//! Unsent line comments, kept in `comments.json` in the Arvine home folder. Of the diff, only the
//! start of each commented line is written.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arvine_mux::flatten_line;
use serde::{Deserialize, Serialize};

use crate::line_comments::Side;

const FILE: &str = "comments.json";
const DAMAGED: &str = "comments.json.damaged";
const MAX_BYTES: usize = 1 << 20;
const MAX_COMMENTS: usize = 500;
const MAX_TEXT_CHARS: usize = 10_000;
const MAX_QUOTED_CHARS: usize = 200;
const MAX_AGE_SECS: u64 = 30 * 24 * 60 * 60;
const HEAD: &[u8] = br#"{"version":1,"comments":["#;
const TAIL: &[u8] = b"]}";

/// What held the comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Holder {
    Edit,
    Review,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Side")]
enum SideAs {
    Old,
    New,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub holder: Holder,
    pub repo: PathBuf,
    pub file: String,
    #[serde(with = "SideAs")]
    pub side: Side,
    pub line: usize,
    pub text: String,
    /// Start of the commented line, see [`quote_matches`].
    pub quoted: String,
    /// Unix seconds of the first save; 0 for a comment not saved before.
    pub saved_at: u64,
}

#[derive(Deserialize)]
struct Stored {
    comments: Vec<Saved>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    pub comments: Vec<Saved>,
    /// One line on why the file could not be used.
    pub problem: Option<String>,
}

/// True when `line` is the line `quoted` was taken from, whole or cut.
pub fn quote_matches(line: &str, quoted: &str) -> bool {
    line == quoted || (quoted.chars().count() == MAX_QUOTED_CHARS && line.starts_with(quoted))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn parse(bytes: &[u8]) -> Result<Vec<Saved>, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("larger than {MAX_BYTES} bytes"));
    }
    serde_json::from_slice::<Stored>(bytes)
        .map(|stored| stored.comments)
        .map_err(|e| e.to_string())
}

/// Windows refuses to open a file while another window is removing or replacing it, so a refusal
/// is asked again for a moment.
fn read(path: &Path) -> io::Result<Vec<u8>> {
    for _ in 0..20 {
        match read_once(path) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(5));
            }
            done => return done,
        }
    }
    read_once(path)
}

fn read_once(path: &Path) -> io::Result<Vec<u8>> {
    // Opening a named pipe would block.
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("not a file"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn unused(reason: String) -> Loaded {
    Loaded {
        comments: Vec::new(),
        problem: Some(flatten_line(&reason).chars().take(300).collect()),
    }
}

/// The saved comments of the last 30 days. A damaged file is moved to `comments.json.damaged`,
/// replacing an earlier one.
pub fn load(home: &Path) -> Loaded {
    let path = home.join(FILE);
    let bytes = match read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Loaded::default(),
        Err(e) => return unused(format!("{FILE} not read: {e}")),
    };
    match parse(&bytes) {
        Ok(mut comments) => {
            let now = now();
            comments.retain(|c| now.saturating_sub(c.saved_at) <= MAX_AGE_SECS);
            Loaded {
                comments,
                problem: None,
            }
        }
        // shortcut: a window saving between the read and this rename has its file moved aside,
        // lock the file if that shows up.
        Err(why) => unused(match fs::rename(&path, home.join(DAMAGED)) {
            Ok(()) => format!("{FILE} is damaged, kept as {DAMAGED}: {why}"),
            Err(e) => format!("{FILE} is damaged and could not be moved ({e}): {why}"),
        }),
    }
}

/// The file's text, with the newest comments that fit, and how many were left out.
fn pack(comments: &[Saved]) -> (Vec<u8>, usize) {
    let now = now();
    let stamped: Vec<Saved> = comments
        .iter()
        .map(|c| Saved {
            text: c.text.chars().take(MAX_TEXT_CHARS).collect(),
            quoted: c.quoted.chars().take(MAX_QUOTED_CHARS).collect(),
            saved_at: if c.saved_at == 0 { now } else { c.saved_at },
            ..c.clone()
        })
        .collect();
    let mut newest: Vec<usize> = (0..stamped.len()).collect();
    newest.sort_by_key(|&i| std::cmp::Reverse((stamped[i].saved_at, i)));
    // There is one comma fewer than entries.
    let mut size = HEAD.len() + TAIL.len() - 1;
    let mut kept = Vec::new();
    for i in newest {
        // A path that is not UTF-8 cannot be written; it must not cost the others.
        let Ok(json) = serde_json::to_vec(&stamped[i]) else {
            continue;
        };
        // With its comma.
        size += json.len() + 1;
        if size > MAX_BYTES || kept.len() == MAX_COMMENTS {
            break;
        }
        kept.push((i, json));
    }
    kept.sort_by_key(|(i, _)| *i);
    let left_out = comments.len() - kept.len();
    let entries: Vec<Vec<u8>> = kept.into_iter().map(|(_, json)| json).collect();
    ([HEAD, &entries.join(&b','), TAIL].concat(), left_out)
}

/// Replaces the saved comments in one step and returns how many were left out; an empty list
/// removes the file.
pub fn save(home: &Path, comments: &[Saved]) -> Result<usize, String> {
    static SAVES: AtomicU64 = AtomicU64::new(0);
    let path = home.join(FILE);
    if comments.is_empty() {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                Err(format!("remove {}: {e}", path.display()))
            }
            _ => Ok(0),
        };
    }
    let (json, left_out) = pack(comments);
    fs::create_dir_all(home).map_err(|e| format!("create {}: {e}", home.display()))?;
    // Keeps two windows, and two threads of one, apart.
    // shortcut: a crash can leave one temporary file behind, sweep them if they ever pile up.
    let tmp = home.join(format!(
        "{FILE}.{}.{}.tmp",
        std::process::id(),
        SAVES.fetch_add(1, Ordering::Relaxed)
    ));
    // A crashed process with the same id can have left one behind.
    let _ = fs::remove_file(&tmp);
    let replaced = write_new(&tmp, &json).and_then(|()| fs::rename(&tmp, &path));
    if replaced.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    replaced
        .map(|()| left_out)
        .map_err(|e| format!("write {}: {e}", path.display()))
}

/// A new file that only its owner can read (on Windows the folder decides), flushed to disk.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
