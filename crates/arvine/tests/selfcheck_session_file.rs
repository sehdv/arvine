use std::fs;
use std::path::{Path, PathBuf};

use arvine::session::{load, save, Saver};
use arvine_mux::workspace::restore::{SavedLayout, SavedWorkspace};
use arvine_mux::workspace::{SplitAxis, SplitNode};

fn workspace(name: &str, layout: SplitNode, dirs: &[(u64, &str)]) -> SavedWorkspace {
    SavedWorkspace {
        name: name.into(),
        worktree_branch: None,
        active_pane: 1,
        layout,
        panes: dirs.iter().map(|&(id, d)| (id, PathBuf::from(d))).collect(),
    }
}

fn split(first: SplitNode, second: SplitNode) -> SplitNode {
    SplitNode::Split {
        axis: SplitAxis::Vertical,
        ratio: 0.25,
        first: Box::new(first),
        second: Box::new(second),
    }
}

fn one(name: &str) -> SavedLayout {
    SavedLayout {
        active: 0,
        workspaces: vec![workspace(name, SplitNode::Leaf(1), &[(1, "/a")])],
    }
}

fn empty() -> SavedLayout {
    SavedLayout {
        active: 0,
        workspaces: Vec::new(),
    }
}

/// A chain of `depth` nested splits.
fn deep(depth: u64) -> SavedLayout {
    let mut layout = one("deep");
    for id in 2..depth + 2 {
        let ws = &mut layout.workspaces[0];
        ws.layout = split(ws.layout.clone(), SplitNode::Leaf(id));
        ws.panes.insert(id, PathBuf::from("/a"));
    }
    layout
}

fn session(home: &Path) -> PathBuf {
    home.join("session.json")
}

fn tmp(home: &Path) -> PathBuf {
    home.join(format!("session.json.{}.tmp", std::process::id()))
}

/// The file as the format is specified, written by hand.
const GOOD: &str = r#"{"version":1,"layout":{"active":0,"workspaces":[{"name":"a",
"worktree_branch":null,"active_pane":1,"layout":{"Leaf":1},"panes":{"1":"/a"}}]}}"#;

#[test]
fn a_saved_layout_loads_equal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("not").join("there");
    let mut nested = workspace(
        "höme ✓",
        split(
            SplitNode::Leaf(1),
            split(SplitNode::Leaf(2), SplitNode::Leaf(3)),
        ),
        &[(1, "/a"), (2, "C:\\b c"), (3, "/ü")],
    );
    nested.worktree_branch = Some("feat/x".into());
    nested.active_pane = 3;
    let mut two = one("first");
    two.workspaces.push(nested);
    two.active = 1;
    for layout in [one("a"), two, deep(40)] {
        save(&home, &layout).expect("save");
        assert_eq!(load(&home), Some(layout));
    }
    assert!(!tmp(&home).exists());
}

#[test]
fn a_hand_written_file_loads_and_extra_keys_and_the_size_limit_are_allowed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let extra = GOOD.replacen('{', r#"{"extra":[1],"#, 1);
    let at_limit = format!("{GOOD}{}", " ".repeat((1 << 20) - GOOD.len()));
    for text in [GOOD.to_string(), extra, at_limit] {
        fs::write(session(dir.path()), text).expect("write");
        assert_eq!(load(dir.path()), Some(one("a")));
    }
}

#[test]
fn a_bad_file_gives_none_and_is_left_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(load(dir.path()), None);
    assert_eq!(load(&dir.path().join("no-home")), None);
    let version = |v: &str| GOOD.replace(r#""version":1,"#, v).into_bytes();
    let bad: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"not json".to_vec(),
        GOOD.as_bytes()[..GOOD.len() / 2].to_vec(),
        vec![0xff, 0xfe, 0x00],
        b"[]".to_vec(),
        b"{}".to_vec(),
        br#"{"version":1}"#.to_vec(),
        br#"{"version":1,"layout":{"active":0,"workspaces":[]}}"#.to_vec(),
        br#"{"version":1,"layout":{"active":0,"workspaces":7}}"#.to_vec(),
        version(""),
        version(r#""version":0,"#),
        version(r#""version":2,"#),
        version(r#""version":"1","#),
        format!("{GOOD}{}", " ".repeat((1 << 20) - GOOD.len() + 1)).into_bytes(),
        format!("{GOOD} x").into_bytes(),
    ];
    for (row, bytes) in bad.iter().enumerate() {
        fs::write(session(dir.path()), bytes).expect("write");
        assert_eq!(load(dir.path()), None, "row {row}");
        let left = fs::read(session(dir.path())).expect("read");
        assert_eq!(&left, bytes, "row {row}");
    }
    fs::remove_file(session(dir.path())).expect("remove");
    fs::create_dir(session(dir.path())).expect("dir");
    assert_eq!(load(dir.path()), None);
    assert!(save(dir.path(), &one("a")).is_err());
    assert!(!tmp(dir.path()).exists());
}

#[test]
fn a_failed_or_unloadable_save_keeps_the_old_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    save(dir.path(), &one("old")).expect("save");
    let old = fs::read(session(dir.path())).expect("read");

    let mut nan = deep(1);
    if let SplitNode::Split { ratio, .. } = &mut nan.workspaces[0].layout {
        *ratio = f32::NAN;
    }
    for layout in [one(&"x".repeat(1 << 20)), deep(70), nan] {
        assert!(save(dir.path(), &layout).is_err());
        assert_eq!(fs::read(session(dir.path())).expect("read"), old);
    }

    fs::create_dir(tmp(dir.path())).expect("dir");
    assert!(save(dir.path(), &one("new")).is_err());
    assert_eq!(fs::read(session(dir.path())).expect("read"), old);
}

#[test]
fn a_leftover_temporary_file_is_replaced() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(tmp(dir.path()), "half a fi").expect("write");
    save(dir.path(), &one("a")).expect("save");
    assert_eq!(load(dir.path()), Some(one("a")));
    assert!(!tmp(dir.path()).exists());
}

#[test]
fn an_empty_layout_removes_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    save(dir.path(), &empty()).expect("nothing to remove");
    save(dir.path(), &one("a")).expect("save");
    save(dir.path(), &empty()).expect("remove");
    assert!(!session(dir.path()).exists());
    assert_eq!(load(dir.path()), None);
}

#[test]
fn the_saver_writes_only_changes_and_retries_a_failure() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path();
    let mut saver = Saver::default();
    assert_eq!(saver.save_if_changed(home, &one("a")), Ok(true));
    fs::remove_file(session(home)).expect("remove");
    assert_eq!(saver.save_if_changed(home, &one("a")), Ok(false));
    assert!(!session(home).exists());
    assert_eq!(saver.save_if_changed(home, &one("b")), Ok(true));
    assert_eq!(load(home), Some(one("b")));

    fs::create_dir(tmp(home)).expect("dir");
    assert!(saver.save_if_changed(home, &one("c")).is_err());
    assert!(saver.save_if_changed(home, &one("c")).is_err());
    fs::remove_dir(tmp(home)).expect("rmdir");
    assert_eq!(saver.save_if_changed(home, &one("c")), Ok(true));
    assert_eq!(load(home), Some(one("c")));

    assert_eq!(saver.save_if_changed(home, &empty()), Ok(true));
    assert_eq!(saver.save_if_changed(home, &empty()), Ok(false));
    assert!(!session(home).exists());
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    for path in [session(dir.path()), tmp(dir.path())] {
        fs::write(&path, "old").expect("write");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod");
    }
    save(dir.path(), &one("a")).expect("save");
    let mode = fs::metadata(session(dir.path()))
        .expect("meta")
        .permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
}

#[test]
fn every_truncation_of_a_good_file_gives_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    for len in 0..GOOD.len() {
        fs::write(session(dir.path()), &GOOD.as_bytes()[..len]).expect("write");
        assert_eq!(load(dir.path()), None, "length {len}");
    }
}

#[test]
fn every_depth_is_saved_whole_or_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut kept = one("a");
    save(dir.path(), &kept).expect("save");
    for depth in 0..80 {
        let layout = deep(depth);
        match save(dir.path(), &layout) {
            Ok(()) => kept = layout,
            Err(e) => assert!(depth > 40, "depth {depth}: {e}"),
        }
        assert_eq!(load(dir.path()).as_ref(), Some(&kept), "depth {depth}");
    }
}

#[test]
fn a_file_of_exactly_the_limit_is_saved_and_one_byte_more_is_not() {
    let dir = tempfile::tempdir().expect("tempdir");
    save(dir.path(), &one("")).expect("save");
    let base = fs::read(session(dir.path())).expect("read").len();
    let fits = one(&"x".repeat((1 << 20) - base));
    save(dir.path(), &fits).expect("at the limit");
    assert_eq!(load(dir.path()).as_ref(), Some(&fits));
    assert!(save(dir.path(), &one(&"x".repeat((1 << 20) - base + 1))).is_err());
    assert_eq!(load(dir.path()), Some(fits));
}

#[test]
fn ratios_and_names_come_back_exactly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let names = ["", "a\"b\\c", "line\r\nbreak", "\0\u{1}", "😀 e\u{301}"];
    let ratios = (0..1000u16).map(|k| f32::from(k) / 997.0).chain([
        0.05,
        0.95,
        f32::MIN_POSITIVE,
        f32::EPSILON,
    ]);
    for (case, ratio) in ratios.enumerate() {
        let mut layout = deep(1);
        layout.workspaces[0].name = names[case % names.len()].into();
        if let SplitNode::Split { ratio: r, .. } = &mut layout.workspaces[0].layout {
            *r = ratio;
        }
        save(dir.path(), &layout).expect("save");
        assert_eq!(load(dir.path()), Some(layout), "ratio {ratio}");
    }
}

#[test]
fn a_home_that_is_a_file_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    fs::write(&home, "x").expect("write");
    assert_eq!(load(&home), None);
    assert!(save(&home, &one("a")).is_err());
    assert_eq!(fs::read(&home).expect("read"), b"x");
}

#[cfg(unix)]
#[test]
fn a_folder_that_is_not_utf8_keeps_the_old_file() {
    use std::os::unix::ffi::OsStringExt;
    let dir = tempfile::tempdir().expect("tempdir");
    save(dir.path(), &one("old")).expect("save");
    let mut layout = one("new");
    let odd = std::ffi::OsString::from_vec(vec![b'/', 0xff]);
    layout.workspaces[0].panes.insert(1, PathBuf::from(odd));
    assert!(save(dir.path(), &layout).is_err());
    assert_eq!(load(dir.path()), Some(one("old")));
}
