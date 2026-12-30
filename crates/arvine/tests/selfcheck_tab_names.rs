//! Self-check for tab names: a new tab is named after the folder it opens in.

use std::path::{Path, PathBuf};

use arvine::gui::tab_name;
use arvine_mux::workspace::WorkspaceManager;

fn check(table: &[(&str, &str)]) {
    for (folder, name) in table {
        assert_eq!(tab_name(Path::new(folder)), *name, "{folder:?}");
    }
}

#[test]
fn the_name_is_the_last_part_else_the_path_itself() {
    check(&[
        ("a/b", "b"),
        ("/home/me/project", "project"),
        ("a/b/", "b"),
        ("a/b//", "b"),
        ("a/.", "a"),
        ("my project", "my project"),
        ("a/.config", ".config"),
        ("a/v1.2", "v1.2"),
        ("a/\u{fc}ber \u{65e5}\u{672c}", "\u{fc}ber \u{65e5}\u{672c}"),
        (".", "."),
        ("..", ".."),
        ("a/..", "a/.."),
        ("/", "/"),
        ("", ""),
    ]);
}

#[test]
fn every_parent_and_ending_leaves_the_folder_as_the_name() {
    let mut cases = 0;
    for parent in ["", "a/", "/a/b c/", "./"] {
        for leaf in ["b", ".hidden", "x y", "\u{65e5}\u{672c}", "v1.2", "..."] {
            for end in ["", "/", "//", "/."] {
                let folder = format!("{parent}{leaf}{end}");
                assert_eq!(tab_name(Path::new(&folder)), leaf, "{folder:?}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 96);
}

#[cfg(windows)]
#[test]
fn windows_drives_and_shares() {
    check(&[
        (r"C:\a\b", "b"),
        (r"C:\a\b\", "b"),
        ("C:/a/b/", "b"),
        (r"C:\", r"C:\"),
        ("C:/", "C:/"),
        ("C:", "C:"),
        (r"\\server\share", r"\\server\share"),
        (r"\\server\share\", r"\\server\share\"),
        (r"\\server\share\dir", "dir"),
    ]);
}

#[test]
fn tabs_of_one_folder_share_a_name_and_a_renamed_tab_keeps_its_own() {
    let folder = PathBuf::from("a/project");
    let mut mgr = WorkspaceManager::new();
    let open =
        |mgr: &mut WorkspaceManager| mgr.create_workspace(tab_name(&folder), folder.clone()).0;
    let first = open(&mut mgr);
    let second = open(&mut mgr);
    for id in [first, second] {
        assert_eq!(mgr.workspace(id).map(|w| w.name.as_str()), Some("project"));
    }
    assert!(mgr.rename_workspace(first, "mine").is_ok());
    open(&mut mgr);
    let names: Vec<_> = mgr.workspaces().iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["mine", "project", "project"]);
}

#[test]
fn both_places_that_open_a_tab_call_tab_name() {
    for (source, function) in [
        (include_str!("../src/gui/mod.rs"), "fn spawn_new_workspace("),
        (
            include_str!("../src/gui/startup.rs"),
            "fn open_current_dir(",
        ),
    ] {
        let body = source.split(function).nth(1).unwrap_or_default();
        let body = body.split("\n    }").next().unwrap_or_default();
        let body = body.split("\n}").next().unwrap_or_default();
        assert!(body.contains("create_workspace("), "{function}");
        assert!(body.contains("tab_name(&cwd)"), "{function}");
    }
}
