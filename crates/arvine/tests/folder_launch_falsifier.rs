//! Regressions: showing a folder must never run a program, and a refused request must not be
//! reported as running. Each check accepts any of several fixes.
//!
//! On Windows `ShellExecuteW("open", r"C:\x\foo")` runs `C:\x\foo.bat` (or `.exe`, `.cmd`) when it
//! sits beside the folder `foo`, even though the folder exists.

use std::path::Path;

const WORKTREES: &str = "src/gui/worktrees_view.rs";

fn read(rel: &str) -> String {
    let path = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

/// Production code only: no tests, no comments, and no `shell_path`, whose result has no
/// trailing separator.
fn code(src: &str) -> String {
    let src = src.split("#[cfg(test)]").next().unwrap_or_default();
    let plain: Vec<&str> = src
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect();
    let plain = plain.join("\n");
    match plain.split_once("fn shell_path(") {
        Some((before, rest)) => {
            let after = rest.split_once("\n}").map_or("", |(_, after)| after);
            format!("{before}{after}")
        }
        None => plain,
    }
}

/// The code treats Windows apart, names the folder as a folder, or looks for the sibling.
fn cannot_run_a_sibling(code: &str) -> bool {
    [
        "MAIN_SEPARATOR",
        "join(\"\")",
        "push(\"\")",
        "r\"\\\"",
        "'\\\\'",
        "\"\\\\\"",
        "PATHEXT",
        "explorer",
        "windows",
        "Os::Windows",
        "Os::Linux",
    ]
    .iter()
    .any(|t| code.contains(t))
}

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).expect("read source");
            out.push((path.display().to_string(), code(&text)));
        }
    }
}

#[test]
fn show_folder_never_runs_a_program_named_like_the_folder() {
    let src = code(&read("src/opener.rs"));
    assert!(src.contains("fn show_folder("), "missing show_folder");
    assert!(
        !src.contains("open_with_system(") || cannot_run_a_sibling(&src),
        "on Windows, opening the folder `foo` runs `foo.bat` or `foo.exe` beside it"
    );
}

#[test]
fn no_system_open_can_run_a_program_named_like_its_target() {
    let mut files = Vec::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    sources(&root, &mut files);
    let bad: Vec<&str> = files
        .iter()
        .filter(|(_, src)| src.contains("open_with_system(") && !cannot_run_a_sibling(src))
        .map(|(file, _)| file.as_str())
        .collect();
    assert!(bad.is_empty(), "ambiguous system open in: {bad:?}");
}

/// The code from `from` up to `to`, without whitespace.
fn between(src: &str, from: &str, to: &str) -> String {
    let (_, rest) = src
        .split_once(from)
        .unwrap_or_else(|| panic!("missing {from}"));
    let (body, _) = rest
        .split_once(to)
        .unwrap_or_else(|| panic!("missing {to}"));
    body.split_whitespace().collect()
}

/// An `if` statement; a bare "if" would also match `notify`.
fn conditional(code: &str) -> bool {
    [";if", "{if", "}if"].iter().any(|t| code.contains(t))
}

/// `body` reports progress, then starts the work only under a condition, and says nothing else
/// when the condition fails.
fn claims_work_it_may_not_start(body: &str, status: &str, start: &str) -> bool {
    let Some((before, after)) = body.split_once(start) else {
        return false;
    };
    before
        .split_once(status)
        .is_some_and(|(_, gap)| conditional(gap) && !after.contains("else"))
}

#[test]
fn a_second_name_is_not_reported_as_being_created_when_it_is_dropped() {
    let src = code(&read(WORKTREES));
    let submit = between(
        &src,
        "WorktreeInputOutcome::Submit(slug) =>",
        "fn create_worktree_async(",
    );
    assert!(
        !claims_work_it_may_not_start(&submit, "Some(CREATING", "self.create_worktree_async("),
        "Enter on name B while A is being created shows \"Creating worktree...\", but B is \
         dropped and the message disappears when A is done"
    );
}

#[test]
fn no_worktree_action_reports_progress_for_work_it_does_not_start() {
    let src = code(&read(WORKTREES));
    let actions = [
        (
            "create",
            between(&src, "fn worktree_input_key(", "fn create_worktree_async("),
            "Some(CREATING",
            "self.create_worktree_async(",
        ),
        (
            "remove",
            between(
                &src,
                "fn close_panes_and_remove(",
                "fn close_checked_panes_and_remove(",
            ),
            "Some(\"Removingworktree...\"",
            "cx.spawn_in(",
        ),
    ];
    let bad: Vec<&str> = actions
        .iter()
        .filter(|(_, body, status, start)| claims_work_it_may_not_start(body, status, start))
        .map(|(name, ..)| *name)
        .collect();
    assert!(bad.is_empty(), "false progress message: {bad:?}");
}
