//! OSC 7 reports never name a folder on a network server.

use arvine_mux::osc::{parse_file_uri, OscEvent, OscParser};

fn feed(uri: &str) -> Vec<OscEvent> {
    OscParser::new().feed(format!("\x1b]7;{uri}\x07").as_bytes())
}

#[test]
fn a_server_folder_is_ignored_in_every_spelling() {
    for path in [
        "//host/share",
        "///host/share",
        "//C:/x",
        r"/\host\share",
        r"//\host",
        "/%2Fhost/share",
        "/%2fhost/share",
        "%2F/host",
        "/%5Chost/share",
        "/%5c%5chost/share",
        "/%2F%2Fhost",
        "/%2F%5Chost",
        "/%5C%5C%3F%5CUNC%5Chost%5Cshare",
    ] {
        // `%2F/host` has no literal slash first, so it is read as part of the host.
        for host in ["", "localhost", "evil"] {
            let uri = format!("file://{host}{path}");
            if path.starts_with('%') {
                assert_eq!(parse_file_uri(&uri).as_deref(), Some("/host"), "{uri}");
                continue;
            }
            assert_eq!(parse_file_uri(&uri), None, "{uri}");
            assert_eq!(feed(&uri), vec![], "{uri}");
        }
    }
}

#[test]
fn local_folders_still_come_through() {
    for (uri, folder) in [
        ("file:///", "/"),
        ("file:///tmp", "/tmp"),
        ("file://host/home/me/my%20repo", "/home/me/my repo"),
        ("file://evil/share", "/share"),
        ("file:///mnt/c/Users/me", "/mnt/c/Users/me"),
        ("file:///a//b", "/a//b"),
        ("file:///a%2Fb", "/a/b"),
        ("file:///a/%C3%A9", "/a/\u{e9}"),
        ("file:///C:/", "C:/"),
        ("file:///C:/Users/me/proj", "C:/Users/me/proj"),
        ("file:///c:%5CUsers%5Cme", r"c:\Users\me"),
        ("file://host/D%3A/work", "D:/work"),
    ] {
        assert_eq!(feed(uri), vec![OscEvent::Cwd(folder.into())], "{uri}");
    }
}

#[test]
fn a_drive_without_a_root_or_a_control_character_is_ignored() {
    for uri in [
        "file:///C:",
        "file:///C:repo",
        "file:///a%09b",
        "file:///a%7F",
    ] {
        assert_eq!(feed(uri), vec![], "{uri}");
    }
}

#[test]
fn no_report_gives_a_folder_on_another_machine() {
    let pieces = ["/", "\\", "%2F", "%5C", "C", ":", "a", "?"];
    let mut last = vec![String::new()];
    let mut folders = 0;
    for _ in 0..5 {
        last = last
            .iter()
            .flat_map(|w| pieces.iter().map(move |p| format!("{w}{p}")))
            .collect();
        for path in &last {
            let Some(got) = parse_file_uri(&format!("file:///{path}")) else {
                continue;
            };
            let sep = |c: char| c == '/' || c == '\\';
            let drive = matches!(got.get(..3), Some("C:/" | r"C:\" | "a:/" | r"a:\"));
            let rooted = got.starts_with('/') && !got[1..].starts_with(sep);
            assert!(drive || rooted, "{path:?} gave {got:?}");
            folders += 1;
        }
    }
    assert!(folders > 100, "only {folders} folders");
}
