//! Validated external URL and repository-scoped file openers.

use std::path::{Component, Path, PathBuf};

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
