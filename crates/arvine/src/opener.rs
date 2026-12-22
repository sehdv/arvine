//! Validated external URL and repository-scoped file openers.

use std::path::{Component, Path, PathBuf};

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

/// Whether `path` may be handed to the system default app. The default verb runs scripts and
/// programs, so only inert text and image types pass; anything else is revealed instead.
/// A trailing dot or space makes the extension miss the list, so it is revealed too.
pub fn is_inert(path: &Path) -> bool {
    const INERT: &[&str] = &[
        "rs", "toml", "md", "txt", "json", "yaml", "yml", "lock", "c", "h", "cpp", "hpp", "go",
        "java", "kt", "cs", "swift", "css", "scss", "ts", "tsx", "jsx", "log", "csv", "ini", "cfg",
        "conf", "png", "jpg", "jpeg", "gif", "webp",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| INERT.iter().any(|i| e.eq_ignore_ascii_case(i)))
}

/// Drop the Windows `\\?\` prefix that `canonicalize` adds; the file manager cannot parse it.
pub fn shell_path(path: &Path) -> PathBuf {
    match path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) => match rest.strip_prefix(r"UNC\") {
            Some(share) => PathBuf::from(format!(r"\\{share}")),
            None => PathBuf::from(rest),
        },
        None => path.to_path_buf(),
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
    fn only_inert_extensions_are_opened() {
        for (name, open) in [
            ("src/main.rs", true),
            ("README.MD", true),
            ("Cargo.lock", true),
            ("shot.PnG", true),
            ("a.cmd.txt", true),
            ("a.cmd", false),
            ("A.BAT", false),
            ("a.exe", false),
            ("a.ps1", false),
            ("a.js", false),
            ("a.py", false),
            ("a.html", false),
            ("a.svg", false),
            ("a.lnk", false),
            ("a.txt.cmd", false),
            ("a.cmd ", false),
            ("a.cmd.", false),
            ("a.txt.", false),
            ("a.txt ", false),
            ("Makefile", false),
            (".gitignore", false),
            ("txt", false),
        ] {
            assert_eq!(is_inert(Path::new(name)), open, "{name:?}");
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
