//! Validated external URL and repository-scoped file openers.

use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crate::window_controls::Os;

/// macOS launches a bundle it is asked to open, and a bundle is just a directory.
fn macos_reveals(os: Os) -> bool {
    os == Os::MacOs
}

/// The trailing separator stops Windows running a sibling `foo.bat` when asked to open `foo`.
fn folder_target(dir: &Path) -> PathBuf {
    let mut target = shell_path(dir);
    target.push("");
    target
}

/// Show a folder in the file manager. Anything that is not a directory is ignored.
pub fn show_folder(cx: &gpui::App, dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    if macos_reveals(Os::current()) {
        cx.reveal_path(dir);
    } else {
        cx.open_with_system(&folder_target(dir));
    }
}

/// Return `Some(trimmed)` if `raw` is an `http://` or `https://` URL with a non-empty host
/// and no whitespace or control characters.
pub fn validate_http_url(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &trimmed[8..]
    } else if lower.starts_with("http://") {
        &trimmed[7..]
    } else {
        return None;
    };
    if rest.is_empty() || rest.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        return None;
    }
    Some(trimmed)
}

/// Resolve `rel_path` inside `repo_root`, rejecting absolute paths, `..` traversal,
/// NUL bytes, and symlinks/targets that escape `repo_root`.
pub fn resolve_repo_file(repo_root: &Path, rel_path: &str) -> Option<PathBuf> {
    if rel_path.is_empty() || rel_path.contains('\0') {
        return None;
    }
    let rel = Path::new(rel_path);
    if rel.is_absolute() {
        return None;
    }
    for comp in rel.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    let canon_root = std::fs::canonicalize(repo_root).ok()?;
    let canon_file = std::fs::canonicalize(canon_root.join(rel)).ok()?;
    if !canon_file.starts_with(&canon_root) {
        return None;
    }
    Some(canon_file)
}

/// The path as the Windows file manager parses it: no `\\?\` prefix from `canonicalize`, and
/// backslashes where git prints `/`.
pub fn shell_path(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    let plain = match text.strip_prefix(r"\\?\") {
        Some(rest) => match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => rest.to_string(),
        },
        None => text.to_string(),
    };
    if cfg!(windows) {
        plain.replace('/', r"\").into()
    } else {
        plain.into()
    }
}

/// The file or folder at the absolute `path`, or why it cannot be used.
pub fn on_disk(root: &Path, path: &Path) -> Result<PathBuf, &'static str> {
    const OUTSIDE: &str = "it is outside its project";
    let rel = path.strip_prefix(root).map_err(|_| OUTSIDE)?;
    let rel = rel.to_str().ok_or("its name cannot be read")?;
    resolve_repo_file(root, rel).ok_or_else(|| match path.exists() {
        true => OUTSIDE,
        false => "the file no longer exists",
    })
}

/// Bytes looked at to tell binary content from text.
const BINARY_PROBE: u64 = 8 * 1024;

/// The file if a text editor can show it, or why not.
pub fn text_file(root: &Path, path: &Path) -> Result<PathBuf, &'static str> {
    let file = on_disk(root, path)?;
    if !file.is_file() {
        return Err("it is not a file");
    }
    let mut start = Vec::new();
    File::open(&file)
        .and_then(|f| f.take(BINARY_PROBE).read_to_end(&mut start))
        .map_err(|_| "it could not be read")?;
    if start.contains(&0) {
        return Err("it is binary, not text");
    }
    Ok(file)
}

const NO_EDITOR: &str = "the text editor did not start";

/// Whether `os` has a text editor at a fixed place.
pub fn has_editor(os: Os) -> bool {
    os != Os::Linux
}

/// Program and arguments that show `file` as text; None where only the file manager can show it.
/// `system_root` is the Windows variable of that name.
fn editor(
    os: Os,
    system_root: Option<OsString>,
    file: &Path,
) -> Result<Option<(PathBuf, Vec<OsString>)>, &'static str> {
    let file = shell_path(file).into_os_string();
    Ok(match os {
        Os::Windows => {
            let root = system_root.map(PathBuf::from).filter(|r| r.is_absolute());
            let program = root.ok_or(NO_EDITOR)?.join("System32").join("notepad.exe");
            Some((program, vec![file]))
        }
        Os::MacOs => Some(("/usr/bin/open".into(), vec!["-t".into(), file])),
        Os::Linux => None,
    })
}

/// Shows a file in a fixed text editor, or selects it in the file manager where there is none.
/// The system's default action is never used: it could run the file.
pub fn open_text(cx: &gpui::App, root: &Path, path: &Path) -> Result<(), &'static str> {
    let os = Os::current();
    if !has_editor(os) {
        return reveal(cx, root, path);
    }
    let file = text_file(root, path)?;
    if let Some((program, args)) = editor(os, std::env::var_os("SystemRoot"), &file)? {
        let child = Command::new(program).args(args).spawn();
        let mut child = child.map_err(|_| NO_EDITOR)?;
        // Waited for so that it does not stay behind as a zombie.
        std::thread::spawn(move || child.wait());
    }
    Ok(())
}

/// Selects a file in the file manager.
pub fn reveal(cx: &gpui::App, root: &Path, path: &Path) -> Result<(), &'static str> {
    cx.reveal_path(&shell_path(&on_disk(root, path)?));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_http_url_accepts_http_https_and_rejects_others() {
        assert_eq!(
            validate_http_url("  https://github.com/sehdv/arvine/pull/1  "),
            Some("https://github.com/sehdv/arvine/pull/1")
        );
        assert_eq!(
            validate_http_url("HTTP://localhost:3000/test"),
            Some("HTTP://localhost:3000/test")
        );
        assert_eq!(validate_http_url("javascript:alert(1)"), None);
        assert_eq!(validate_http_url("file:///etc/passwd"), None);
        assert_eq!(validate_http_url("https://"), None);
        assert_eq!(validate_http_url("https://foo bar.com"), None);
    }

    #[test]
    fn only_macos_reveals_a_folder_instead_of_opening_it() {
        assert!(macos_reveals(Os::MacOs));
        assert!(!macos_reveals(Os::Windows));
        assert!(!macos_reveals(Os::Linux));
    }

    #[test]
    fn folder_target_always_ends_with_a_separator() {
        let cases: &[(&str, &str)] = if cfg!(windows) {
            &[
                (r"C:\x\foo", "C:\\x\\foo\\"),
                ("C:\\x\\foo\\", "C:\\x\\foo\\"),
                ("C:/x/foo", "C:\\x\\foo\\"),
                (r"\\?\C:\x\foo", "C:\\x\\foo\\"),
                ("C:\\", "C:\\"),
                (r"\\host\share", "\\\\host\\share\\"),
                (r"\\?\UNC\host\share\foo", "\\\\host\\share\\foo\\"),
            ]
        } else {
            &[("/x/foo", "/x/foo/"), ("/x/foo/", "/x/foo/"), ("/", "/")]
        };
        for (input, want) in cases {
            // Compared as text: path equality ignores a trailing separator.
            let got = folder_target(Path::new(input));
            assert_eq!(got.to_str(), Some(*want), "{input}");
        }
    }

    #[test]
    fn shell_path_drops_the_verbatim_prefix() {
        for (input, want) in [
            (r"\\?\C:\repo\a.cmd", r"C:\repo\a.cmd"),
            (r"\\?\UNC\host\share\a.cmd", r"\\host\share\a.cmd"),
            ("/repo/a.cmd", "/repo/a.cmd"),
        ] {
            assert_eq!(shell_path(Path::new(input)), PathBuf::from(want));
        }
    }

    #[test]
    fn shell_path_uses_native_separators() {
        let want = if cfg!(windows) {
            r"C:\repo-wt\feat-x"
        } else {
            "C:/repo-wt/feat-x"
        };
        let got = shell_path(Path::new("C:/repo-wt/feat-x"));
        assert_eq!(got.to_str(), Some(want));
    }

    /// A canonical project folder, and a file beside it.
    fn project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path())
            .expect("canon")
            .join("repo");
        std::fs::create_dir_all(root.join("src")).expect("mkdir");
        std::fs::write(root.with_file_name("outside.txt"), "x").expect("write");
        (dir, root)
    }

    #[test]
    fn the_editor_is_a_fixed_program_with_the_file_as_one_argument() {
        let (folder, system) = if cfg!(windows) {
            (r"C:\repo", r"C:\Windows")
        } else {
            ("/repo", "/windows")
        };
        let notepad = Path::new(system).join("System32").join("notepad.exe");
        for name in ["-t.bat", "a b.cmd", "x.lnk", "a\"b & c.sh"] {
            let file = Path::new(folder).join(name);
            let run = |os| editor(os, Some(system.into()), &file).unwrap();
            let arg = file.clone().into_os_string();
            assert_eq!(
                run(Os::Windows),
                Some((notepad.clone(), vec![arg.clone()])),
                "{name}"
            );
            let open = ("/usr/bin/open".into(), vec!["-t".into(), arg]);
            assert_eq!(run(Os::MacOs), Some(open), "{name}");
            assert_eq!(run(Os::Linux), None, "{name}");
        }
        assert!(has_editor(Os::Windows) && has_editor(Os::MacOs) && !has_editor(Os::Linux));
    }

    #[test]
    fn windows_needs_an_absolute_system_root() {
        for root in [None, Some(""), Some("Windows"), Some("..")] {
            let got = editor(Os::Windows, root.map(Into::into), Path::new("a"));
            assert_eq!(got, Err(NO_EDITOR), "{root:?}");
        }
    }

    #[test]
    fn only_a_text_file_of_the_project_is_opened_as_text() {
        let (_dir, root) = project();
        let put = |name: &str, bytes: &[u8]| std::fs::write(root.join(name), bytes).unwrap();
        let mut late = vec![b'a'; BINARY_PROBE as usize];
        put("full.txt", &late);
        late.push(0);
        put("late.txt", &late);
        late[BINARY_PROBE as usize - 1] = 0;
        put("last.bin", &late);
        put("empty", b"");
        put("run.cmd", b"echo");
        for name in ["full.txt", "late.txt", "empty", "run.cmd"] {
            let path = root.join(name);
            assert_eq!(text_file(&root, &path), Ok(path.clone()), "{name}");
        }
        for (path, why) in [
            (root.join("last.bin"), "it is binary, not text"),
            (root.join("src"), "it is not a file"),
            (root.join("gone.rs"), "the file no longer exists"),
            (
                root.with_file_name("outside.txt"),
                "it is outside its project",
            ),
            (
                root.join("src/../../outside.txt"),
                "it is outside its project",
            ),
        ] {
            assert_eq!(text_file(&root, &path), Err(why), "{path:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_not_opened_as_text() {
        let (_dir, root) = project();
        let link = root.join("link.txt");
        std::os::unix::fs::symlink(root.with_file_name("outside.txt"), &link).unwrap();
        assert_eq!(text_file(&root, &link), Err("it is outside its project"));
    }

    #[test]
    fn resolve_repo_file_allows_in_repo_and_blocks_traversal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("repo");
        let sub = root.join("src");
        std::fs::create_dir_all(&sub).expect("mkdir");
        let file = sub.join("main.rs");
        std::fs::write(&file, "fn main() {}\n").expect("write");

        let resolved = resolve_repo_file(&root, "src/main.rs").expect("resolve");
        assert_eq!(resolved, std::fs::canonicalize(&file).expect("canon"));

        assert_eq!(resolve_repo_file(&root, "../outside.txt"), None);
        assert_eq!(resolve_repo_file(&root, "/etc/passwd"), None);
        assert_eq!(resolve_repo_file(&root, "src/missing.rs"), None);
        assert_eq!(resolve_repo_file(&root, ""), None);
    }
}
