//! Validated external URL and repository-scoped file openers.

use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use crate::theme::EditorChoice;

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

/// Open `path` in `editor`: a repo file at `line`:`col` (1-based), or a directory inside the
/// repo (`.` is its root) as a folder. No shell is involved.
pub fn open_in_ide(
    editor: EditorChoice,
    repo_root: &Path,
    path: &str,
    line: u32,
    col: u32,
) -> Result<(), String> {
    let (program, args) = editor_launch(editor, repo_root, path, line, col)?;
    let program = resolve_editor(editor, program)?;
    let mut child = Command::new(&program)
        .args(args)
        // Set in editor-hosted terminals; it would turn the editor exe into plain Node.
        .env_remove("ELECTRON_RUN_AS_NODE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("start {}: {e}", program.display()))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn editor_launch(
    editor: EditorChoice,
    repo_root: &Path,
    path: &str,
    line: u32,
    col: u32,
) -> Result<(&'static str, Vec<std::ffi::OsString>), String> {
    let target = resolve_repo_file(repo_root, path)
        .ok_or_else(|| format!("not a file in the repository: {path}"))?;
    if target.is_dir() {
        return Ok(folder_command(editor, &plain_path(target)));
    }
    if !target.is_file() {
        return Err(format!("not a file in the repository: {path}"));
    }
    Ok(editor_command(editor, &plain_path(target), line, col))
}

/// The system default reveals the folder in the file manager.
fn folder_command(editor: EditorChoice, dir: &Path) -> (&'static str, Vec<std::ffi::OsString>) {
    match editor {
        EditorChoice::VsCode => ("code", vec![dir.into()]),
        EditorChoice::Cursor => ("cursor", vec![dir.into()]),
        EditorChoice::Zed => ("zed", vec![dir.into()]),
        EditorChoice::SystemDefault if cfg!(windows) => ("explorer.exe", vec![dir.into()]),
        // `-R` reveals, so an `.app` directory is never launched.
        EditorChoice::SystemDefault if cfg!(target_os = "macos") => {
            ("open", vec!["-R".into(), dir.into()])
        }
        EditorChoice::SystemDefault => ("xdg-open", vec![dir.into()]),
    }
}

/// Program name and argv for `editor`. The system default is a text editor, never the
/// file association, which would run a script or executable found in the repository.
fn editor_command(
    editor: EditorChoice,
    file: &Path,
    line: u32,
    col: u32,
) -> (&'static str, Vec<std::ffi::OsString>) {
    let mut target = file.as_os_str().to_owned();
    target.push(format!(":{}:{}", line.max(1), col.max(1)));
    match editor {
        EditorChoice::VsCode => ("code", vec!["-g".into(), target]),
        EditorChoice::Cursor => ("cursor", vec!["-g".into(), target]),
        EditorChoice::Zed => ("zed", vec![target]),
        EditorChoice::SystemDefault if cfg!(windows) => ("notepad.exe", vec![file.into()]),
        EditorChoice::SystemDefault if cfg!(target_os = "macos") => {
            ("open", vec!["-t".into(), file.into()])
        }
        // shortcut: xdg-open goes by MIME type; pick the text/plain handler if that bites.
        EditorChoice::SystemDefault => ("xdg-open", vec![file.into()]),
    }
}

/// Drop the `\\?\` prefix that `canonicalize` adds on Windows; editors do not accept it.
fn plain_path(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{share}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path
    }
}

#[cfg(not(windows))]
fn resolve_editor(_editor: EditorChoice, program: &str) -> Result<PathBuf, String> {
    Ok(PathBuf::from(program))
}

/// PATH usually holds a `.cmd` launcher, which would route the file name through cmd.exe;
/// find the real `.exe` it stands for instead.
#[cfg(windows)]
fn resolve_editor(editor: EditorChoice, program: &str) -> Result<PathBuf, String> {
    if editor == EditorChoice::SystemDefault {
        return Ok(PathBuf::from(program));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_exe(std::env::split_paths(&path), program)
        .ok_or_else(|| format!("{program}.exe not found through PATH"))
}

#[cfg(windows)]
fn find_exe(dirs: impl Iterator<Item = PathBuf>, name: &str) -> Option<PathBuf> {
    let exe = format!("{name}.exe");
    // Relative entries would resolve against the current directory, possibly the repo.
    for dir in dirs.filter(|d| d.is_absolute()) {
        if dir.join(&exe).is_file() {
            return Some(dir.join(&exe));
        }
        if dir.join(format!("{name}.cmd")).is_file() {
            // VS Code keeps the exe one level above the launcher, Cursor three.
            let found = dir.ancestors().take(4).map(|a| a.join(&exe));
            if let Some(found) = found.into_iter().find(|p| p.is_file()) {
                return Some(found);
            }
        }
    }
    None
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

    #[test]
    fn editor_command_passes_the_file_as_one_argument() {
        let file = Path::new("a b & c.rs");
        for (editor, program, args) in [
            (EditorChoice::VsCode, "code", &["-g", "a b & c.rs:3:1"][..]),
            (
                EditorChoice::Cursor,
                "cursor",
                &["-g", "a b & c.rs:3:1"][..],
            ),
            (EditorChoice::Zed, "zed", &["a b & c.rs:3:1"][..]),
        ] {
            let (got, argv) = editor_command(editor, file, 3, 0);
            assert_eq!(got, program);
            assert_eq!(argv, args);
        }
        let (_, argv) = editor_command(EditorChoice::SystemDefault, file, 3, 1);
        assert_eq!(argv.last().expect("arg"), "a b & c.rs");
    }

    #[test]
    fn open_in_ide_refuses_anything_but_a_repo_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("src")).expect("mkdir");
        for path in ["../x", "/etc/passwd", "missing.rs", "src/..", ""] {
            let err = open_in_ide(EditorChoice::Zed, dir.path(), path, 1, 1);
            assert!(err.is_err_and(|e| e.starts_with("not a file")), "{path}");
        }
    }

    #[test]
    fn the_repo_root_and_its_directories_open_as_folders() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("src")).expect("mkdir");
        for path in [".", "src"] {
            let want = plain_path(std::fs::canonicalize(dir.path().join(path)).expect("canon"));
            let (program, args) =
                editor_launch(EditorChoice::Zed, dir.path(), path, 3, 4).expect("folder");
            assert_eq!(program, "zed");
            assert_eq!(args, vec![want.clone().into_os_string()]);
            let (_, args) =
                editor_launch(EditorChoice::SystemDefault, dir.path(), path, 1, 1).expect("folder");
            assert_eq!(args.last(), Some(&want.into_os_string()));
        }
    }

    #[test]
    fn plain_path_drops_the_verbatim_prefix() {
        let plain = |p: &str| plain_path(PathBuf::from(p));
        assert_eq!(plain(r"\\?\C:\r\a.rs"), PathBuf::from(r"C:\r\a.rs"));
        assert_eq!(plain(r"\\?\UNC\h\s\a.rs"), PathBuf::from(r"\\h\s\a.rs"));
        assert_eq!(plain("/r/a.rs"), PathBuf::from("/r/a.rs"));
    }

    #[cfg(windows)]
    #[test]
    fn find_exe_follows_a_cmd_launcher_to_the_exe() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = dir.path().join("cursor");
        let bin = app.join("resources").join("app").join("bin");
        std::fs::create_dir_all(&bin).expect("mkdir");
        std::fs::write(bin.join("cursor.cmd"), "").expect("cmd");
        let dirs = || std::iter::once(bin.clone());
        assert_eq!(find_exe(dirs(), "cursor"), None);
        std::fs::write(app.join("cursor.exe"), "").expect("exe");
        assert_eq!(find_exe(dirs(), "cursor"), Some(app.join("cursor.exe")));
    }
}
