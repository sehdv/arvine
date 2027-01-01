use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use arvine_mux::git::inspect_git;

use gpui::{FlexDirection, RenderImage, Styled};
use image::{Rgba, RgbaImage};

use super::*;
use crate::theme::UiPrefs;

const TEXT: &str = "\
diff --git a/a.png b/a.png
index 111..222 100644
Binary files a/a.png and b/a.png differ
diff --git a/B.PNG b/B.PNG
index 111..222 100644
Binary files a/B.PNG and b/B.PNG differ
diff --git a/v.svg b/v.svg
index 111..222 100644
diff --git a/old.png b/new.png
similarity index 90%
rename from old.png
rename to new.png
index 111..222 100644
Binary files a/old.png and b/new.png differ
diff --git a/src.png b/copy.png
similarity index 100%
copy from src.png
copy to copy.png
";

fn key(cwd: &str, path: &str, text: &str) -> Key {
    Key {
        cwd: PathBuf::from(cwd),
        path: path.to_string(),
        text: text.to_string(),
    }
}

fn picture(width: u32) -> Side {
    Side::Picture(Picture {
        width,
        height: 2,
        bytes: 10,
        shown: RgbaImage::new(3, 2),
    })
}

fn diff(width: u32) -> ImageDiff {
    ImageDiff {
        before: picture(width),
        after: picture(width),
    }
}

fn shown_width(state: &ImageDiffs) -> Option<u32> {
    match &state.shown.as_ref()?.1.after {
        Shown::Picture { width, .. } => Some(*width),
        _ => None,
    }
}

#[test]
fn a_picture_is_wanted_only_when_everything_holds() {
    let sections = parse_unified_diff(TEXT);
    let cases: [(bool, Option<&str>, bool); 9] = [
        (true, Some("a.png"), true),
        (true, Some("B.PNG"), true),
        (false, Some("a.png"), false),
        (true, None, false),
        (true, Some("v.svg"), false),
        (true, Some("gone.png"), false),
        (true, Some("new.png"), false),
        (true, Some("copy.png"), false),
        (true, Some("old.png"), false),
    ];
    for (shown, selected, wanted) in cases {
        let got = wanted_key(shown, Path::new("r"), selected, &sections);
        assert_eq!(got.is_some(), wanted, "{shown} {selected:?}");
    }
}

#[test]
fn the_key_changes_with_the_folder_the_path_and_the_picture() {
    let sections = parse_unified_diff(TEXT);
    let changed = parse_unified_diff(&TEXT.replace("..222", "..333"));
    let of = |cwd: &str, path: &str, s: &[FileDiffSection]| {
        wanted_key(true, Path::new(cwd), Some(path), s)
    };
    let first = of("r", "a.png", &sections);
    assert_eq!(first, of("r", "a.png", &sections));
    for other in [
        of("s", "a.png", &sections),
        of("r", "B.PNG", &sections),
        of("r", "a.png", &changed),
    ] {
        assert_ne!(first, other);
    }
}

#[test]
fn an_ended_load_is_used_dropped_or_done_again() {
    let a = key("r", "a.png", "1");
    let cases = [
        (Some(a.clone()), Next::Use),
        (None, Next::Discard),
        (Some(key("r", "a.png", "2")), Next::Again),
        (Some(key("r", "b.png", "1")), Next::Again),
        (Some(key("s", "a.png", "1")), Next::Again),
    ];
    for (wanted, next) in cases {
        assert_eq!(after_load(&a, wanted.as_ref()), next, "{wanted:?}");
    }
}

#[test]
fn only_one_load_runs_and_the_newest_wins() {
    let mut state = ImageDiffs::default();
    let (a, b) = (key("r", "a.png", "1"), key("r", "b.png", "1"));
    assert_eq!(state.want(Some(a.clone())).1, Some(a.clone()));
    for wanted in [Some(a.clone()), Some(b.clone()), None, Some(b.clone())] {
        assert_eq!(state.want(wanted).1, None);
    }
    assert!(state.finish(&a, diff(1)).is_empty());
    assert_eq!(shown_width(&state), None);
    assert_eq!(state.want(Some(b.clone())).1, Some(b.clone()));
    state.finish(&b, diff(2));
    assert_eq!(shown_width(&state), Some(2));
    assert_eq!(state.want(Some(b)).1, None);
}

#[test]
fn going_away_and_back_during_a_load_keeps_that_load() {
    let mut state = ImageDiffs::default();
    let a = key("r", "a.png", "1");
    state.want(Some(a.clone()));
    for wanted in [None, Some(a.clone())] {
        assert_eq!(state.want(wanted).1, None);
    }
    state.finish(&a, diff(4));
    assert_eq!(shown_width(&state), Some(4));
}

fn loaded(key: &Key) -> (ImageDiffs, Vec<Arc<RenderImage>>) {
    let mut state = ImageDiffs::default();
    state.want(Some(key.clone()));
    state.finish(key, diff(1));
    let images = state.shown.as_ref().map(|(_, pair)| pair.images());
    (state, images.unwrap_or_default())
}

#[test]
fn a_changed_picture_keeps_the_old_pair_until_the_new_one_is_there() {
    let (first, second) = (key("r", "a.png", "1"), key("r", "a.png", "2"));
    let (mut state, old) = loaded(&first);
    assert_eq!(old.len(), 2);
    let (dropped, start) = state.want(Some(second.clone()));
    assert!(dropped.is_empty());
    assert_eq!(start, Some(second.clone()));
    assert_eq!(shown_width(&state), Some(1));
    assert!(state.finish(&second, diff(7)) == old);
    assert_eq!(shown_width(&state), Some(7));
}

#[test]
fn another_file_folder_or_nothing_drops_the_pair_at_once() {
    let first = key("r", "a.png", "1");
    for wanted in [
        None,
        Some(key("r", "b.png", "1")),
        Some(key("s", "a.png", "1")),
    ] {
        let (mut state, old) = loaded(&first);
        let (dropped, _) = state.want(wanted.clone());
        assert!(dropped == old, "{wanted:?}");
        assert!(state.shown.is_none(), "{wanted:?}");
        assert!(state.want(wanted).0.is_empty(), "dropped once");
    }
}

#[test]
fn a_load_that_panics_still_ends_and_frees_the_gate() {
    let mut state = ImageDiffs::default();
    let (a, b) = (key("r", "a.png", "1"), key("r", "b.png", "1"));
    state.want(Some(a.clone()));
    let ended = guarded(|| panic!("decoder"));
    assert!(matches!(ended.before, Side::Unreadable(_)));
    assert!(matches!(ended.after, Side::Unreadable(_)));
    state.finish(&a, ended);
    assert!(state.shown.is_some());
    assert_eq!(state.want(Some(b.clone())).1, Some(b));
    assert!(matches!(guarded(|| diff(3)).after, Side::Picture(_)));
}

#[test]
fn red_and_blue_swap_and_green_and_alpha_stay() {
    for (width, height) in [(1, 1), (3, 2), (1, 5), (5, 1)] {
        for alpha in [0, 1, 128, 255] {
            let image = RgbaImage::from_fn(width, height, |x, y| {
                Rgba([x as u8 + 10, y as u8 + 100, 200, alpha])
            });
            let bytes = bgra(&image);
            assert_eq!(bytes.len(), image.as_raw().len());
            let got = bytes.as_chunks::<4>().0;
            for (got, want) in got.iter().zip(image.pixels()) {
                let [r, g, b, a] = want.0;
                assert_eq!(*got, [b, g, r, a]);
            }
        }
    }
}

#[test]
fn sizes_read_in_bytes_kilobytes_and_megabytes() {
    let cases = [
        (0, "0 B"),
        (1023, "1023 B"),
        (1024, "1 KB"),
        (34 * 1024, "34 KB"),
        (1_048_063, "1023 KB"),
        (1_048_064, "1.0 MB"),
        (1_048_576, "1.0 MB"),
        (20 * 1_048_576, "20.0 MB"),
    ];
    for (bytes, text) in cases {
        assert_eq!(size_text(bytes), text, "{bytes}");
    }
    let caption = caption(1200, 800, 34 * 1024);
    for part in ["1200", "800", "34 KB"] {
        assert!(caption.contains(part), "{caption}");
    }
}

#[test]
fn each_side_without_a_picture_says_why() {
    let (before, after) = (absent_text(false), absent_text(true));
    assert!(!before.is_empty() && !after.is_empty());
    assert_ne!(before, after);
    let mut state = ImageDiffs::default();
    let a = key("r", "a.png", "1");
    state.want(Some(a.clone()));
    let why = "some reason";
    state.finish(
        &a,
        ImageDiff {
            before: Side::Absent,
            after: Side::Unreadable(why.to_string()),
        },
    );
    let pair = state.shown.map(|(_, pair)| pair);
    assert!(pair.is_some_and(|p| {
        !p.is_empty()
            && matches!(p.before, Shown::Absent)
            && matches!(p.after, Shown::Unreadable(said) if said == why)
    }));
    let neither = Pair {
        before: Shown::Absent,
        after: Shown::Absent,
    };
    assert!(neither.is_empty());
}

#[test]
fn the_two_sides_are_in_a_row_from_420_px() {
    let cases = [(0.0, false), (419.0, false), (420.0, true), (900.0, true)];
    for (card, row) in cases {
        assert_eq!(side_by_side(card), row, "{card}");
        let mut sides = sides_box(row);
        let expected = if row {
            FlexDirection::Row
        } else {
            FlexDirection::Column
        };
        assert_eq!(sides.style().flex_direction, Some(expected));
        assert_eq!(sides.style().flex_shrink, Some(0.0));
        let width = side_width(card);
        assert!(width >= 1.0 && width <= card.max(1.0), "{card} {width}");
        assert!(!row || width * 2.0 < card);
    }
}

#[test]
fn a_picture_is_never_enlarged_and_keeps_its_shape() {
    let sizes = [
        (1, 1),
        (16, 9),
        (200, 320),
        (1200, 800),
        (800, 1200),
        (12_000, 10),
        (10, 12_000),
        (12_000, 12_000),
    ];
    for (width, height) in sizes {
        for column in [200.0, 420.0] {
            let (w, h) = fitted(width, height, column);
            let (real_w, real_h) = (width as f32, height as f32);
            assert!(w >= 1.0 && h >= 1.0, "{width}x{height}");
            assert!(w <= real_w && h <= real_h.min(320.0) && w <= column);
            if w > 1.0 && h > 1.0 {
                let skew = w / h * real_h / real_w;
                assert!((skew - 1.0).abs() < 0.01, "{width}x{height} {w}x{h}");
            }
            if real_w <= column && height <= 320 {
                assert_eq!((w, h), (real_w, real_h));
            }
        }
    }
}

#[test]
fn the_ground_has_the_size_of_the_picture_and_is_not_squashed() {
    let mut ground = ground_box(Theme::from_prefs(UiPrefs::default()), 30.0, 20.0);
    let style = ground.style();
    assert_eq!(style.flex_shrink, Some(0.0));
    assert_eq!(style.size.width, Some(px(30.0).into()));
    assert_eq!(style.size.height, Some(px(20.0).into()));
    assert!(style.background.is_some());
}

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn put(root: &Path, name: &str, shade: u8, width: u32) {
    let file = root.join(name);
    std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
    let image = RgbaImage::from_pixel(width, 2, Rgba([shade, 0, 0, 255]));
    image
        .save_with_format(file, image::ImageFormat::Png)
        .expect("png");
}

fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "-q"]);
    for (name, value) in [
        ("user.email", "t@example.com"),
        ("user.name", "t"),
        ("commit.gpgsign", "false"),
        ("core.autocrlf", "false"),
        ("core.symlinks", "false"),
        ("core.hooksPath", "no-hooks"),
    ] {
        git(root, &["config", name, value]);
    }
    dir
}

fn commit(root: &Path) {
    git(root, &["commit", "-q", "-m", "c"]);
}

/// The key of every listed file, as the panel would select it.
fn keys(cwd: &Path) -> Vec<(String, Option<Key>)> {
    let summary = inspect_git(cwd).expect("git summary");
    let sections = parse_unified_diff(&summary.unified_diff);
    let key = |path: &str| wanted_key(true, cwd, Some(path), &sections);
    let listed = summary.files.iter();
    listed.map(|f| (f.path.clone(), key(&f.path))).collect()
}

fn key_of(cwd: &Path, path: &str) -> Key {
    let found = keys(cwd).into_iter().find(|(p, _)| p == path);
    found.and_then(|(_, key)| key).expect(path)
}

const CHANGED: [&str; 6] = [
    "mod.png",
    "sp ace.png",
    "ümlaut ✓.png",
    "x b/p.png",
    "[1].png",
    "UP.JPG",
];

#[test]
fn what_git_lists_is_wanted_and_loads_from_a_subfolder() {
    let dir = repository();
    let root = dir.path();
    for name in CHANGED.iter().chain(&["gone.png", "from.png"]) {
        put(root, name, 1, 3);
    }
    std::fs::write(root.join("note.txt"), "a\n").expect("note");
    git(root, &["add", "."]);
    commit(root);
    for name in CHANGED {
        put(root, name, 2, 5);
    }
    put(root, "new.png", 3, 4);
    std::fs::write(root.join("note.txt"), "b\n").expect("note");
    std::fs::remove_file(root.join("gone.png")).expect("remove");
    git(root, &["mv", "from.png", "to.png"]);
    git(root, &["add", "new.png"]);

    let listed = keys(root);
    assert_eq!(listed.len(), CHANGED.len() + 4, "{listed:?}");
    for (path, key) in &listed {
        let wanted = path != "note.txt" && path != "to.png";
        assert_eq!(key.is_some(), wanted, "{path}");
    }

    let below = root.join("x b");
    let width = |side: &Side| match side {
        Side::Picture(p) => Some(p.width),
        _ => None,
    };
    let cases = CHANGED.map(|name| (name, Some(3), Some(5)));
    let others = [("new.png", None, Some(4)), ("gone.png", Some(3), None)];
    for (path, before, after) in cases.into_iter().chain(others) {
        let top = repo_toplevel(&below).expect("top");
        let diff = guarded(|| image_diff::load(&top, path));
        assert_eq!(width(&diff.before), before, "{path}");
        assert_eq!(width(&diff.after), after, "{path}");
    }
}

#[test]
fn every_new_content_of_a_picture_is_a_new_key() {
    let dir = repository();
    let root = dir.path();
    put(root, "a.png", 1, 3);
    git(root, &["add", "."]);
    commit(root);
    let of = |shade: u8| {
        put(root, "a.png", shade, 3);
        key_of(root, "a.png")
    };
    let (two, three) = (of(2), of(3));
    assert_ne!(two, three);
    assert_eq!(of(2), two);
    git(root, &["add", "."]);
    assert_eq!(key_of(root, "a.png"), two, "staging shows the same");
}

/// Git shows a file that was a link in the last commit as two sections.
#[test]
fn a_picture_that_replaced_a_link_reloads_when_it_changes() {
    let dir = repository();
    let root = dir.path();
    std::fs::write(root.join("target"), "elsewhere").expect("target");
    let link = git(root, &["hash-object", "-w", "target"]);
    let entry = format!("120000,{link},a.png");
    git(root, &["update-index", "--add", "--cacheinfo", &entry]);
    commit(root);
    let of = |shade: u8| {
        put(root, "a.png", shade, 3);
        let blob = git(root, &["hash-object", "-w", "a.png"]);
        let entry = format!("100644,{blob},a.png");
        git(root, &["update-index", "--cacheinfo", &entry]);
        key_of(root, "a.png")
    };
    let first = of(1);
    let diff = inspect_git(root).expect("git").unified_diff;
    let sections = parse_unified_diff(&diff);
    let of_path = sections.iter().filter(|s| s.path == "a.png").count();
    assert_eq!(of_path, 2, "{diff}");
    assert_ne!(first, of(2));
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Want(Option<usize>),
    End,
}

#[test]
fn every_order_of_choices_and_load_ends_keeps_the_rules() {
    let keys = [
        key("r", "a.png", "1"),
        key("r", "a.png", "2"),
        key("r", "b.png", "1"),
        key("s", "a.png", "1"),
    ];
    let mut steps = vec![Step::End, Step::Want(None)];
    steps.extend((0..keys.len()).map(|i| Step::Want(Some(i))));
    let length = 6;
    let orders = steps.len().pow(length);
    for order in 0..orders {
        let mut rest = order;
        let mut state = ImageDiffs::default();
        let mut running: Option<Key> = None;
        let mut wanted: Option<Key> = None;
        let mut done = Vec::new();
        for _ in 0..length {
            let step = steps[rest % steps.len()];
            rest /= steps.len();
            done.push(step);
            let held = images(&state);
            let dropped = match step {
                Step::Want(choice) => {
                    wanted = choice.map(|i| keys[i].clone());
                    let (dropped, start) = state.want(wanted.clone());
                    if let Some(start) = start {
                        assert!(running.is_none(), "two loads: {done:?}");
                        assert_eq!(Some(&start), wanted.as_ref(), "{done:?}");
                        running = Some(start);
                    }
                    let shown = state.shown.as_ref().map(|(key, _)| key);
                    let right = shown
                        .is_none_or(|shown| wanted.as_ref().is_some_and(|w| w.same_file(shown)));
                    assert!(right, "another file's pair: {done:?}");
                    dropped
                }
                Step::End => match running.take() {
                    Some(ended) => state.finish(&ended, diff(1)),
                    None => Vec::new(),
                },
            };
            // Each picture held is either still held or handed back, never both.
            if images(&state) == held {
                assert!(dropped.is_empty(), "{done:?}");
            } else {
                assert!(dropped == held, "{done:?}");
            }
        }
        // Once the choice stands still, its picture arrives.
        for _ in 0..2 {
            if let Some(ended) = running.take() {
                state.finish(&ended, diff(1));
            }
            running = state.want(wanted.clone()).1;
        }
        assert!(running.is_none(), "still loading: {done:?}");
        let shown = state.shown.as_ref().map(|(key, _)| key);
        assert_eq!(shown, wanted.as_ref(), "{done:?}");
    }
    assert_eq!(orders, 46_656);
}

fn images(state: &ImageDiffs) -> Vec<Arc<RenderImage>> {
    let pair = state.shown.as_ref().map(|(_, pair)| pair.images());
    pair.unwrap_or_default()
}

#[test]
fn a_loaded_picture_keeps_its_shape_and_colours() {
    for (width, height) in [(1, 1), (7, 2), (2, 7), (1024, 1)] {
        let shown = RgbaImage::from_pixel(width, height, Rgba([1, 2, 3, 4]));
        let side = shown_side(Side::Picture(Picture {
            width: width * 2,
            height: height * 2,
            bytes: 9,
            shown,
        }));
        let Shown::Picture {
            image, width: real, ..
        } = side
        else {
            panic!("{width}x{height}");
        };
        assert_eq!(real, width * 2);
        let size = image.size(0);
        assert_eq!((size.width.0, size.height.0), (width as i32, height as i32));
        let bytes = image.as_bytes(0).expect("frame");
        assert_eq!(bytes.len(), (width * height * 4) as usize);
        assert!(bytes.as_chunks::<4>().0.iter().all(|p| *p == [3, 2, 1, 4]));
    }
}

#[test]
fn sizes_and_boxes_hold_for_many_inputs() {
    let near = [0, 1, 512, 1023, 1024, 1536, 1_048_575, 20 * 1_048_576];
    let sizes = near
        .into_iter()
        .flat_map(|b: u64| b.saturating_sub(600)..b + 600);
    let mut checked = 0;
    for bytes in sizes {
        let text = size_text(bytes);
        let (number, unit) = text.split_once(' ').expect("unit");
        let number: f64 = number.parse().expect("number");
        let scale = match unit {
            "B" => 1.0,
            "KB" => 1024.0,
            "MB" => 1_048_576.0,
            _ => panic!("{text}"),
        };
        assert!(number < 1024.0, "{bytes}: {text}");
        let off = (number * scale - bytes as f64).abs();
        assert!(off <= scale * 0.5, "{bytes}: {text}");
        checked += 1;
    }
    assert!(checked > 5_000);
    let card = card_width();
    let pad = f32::from(Space::sm());
    let used = 2.0 * side_width(card) + 3.0 * pad;
    assert!(side_by_side(card) && used <= card, "{card} {used}");
    let sides = [1, 2, 3, 319, 320, 321, 419, 1023, 1025, 11_999, 12_000];
    for width in sides {
        for height in sides {
            let (w, h) = fitted(width, height, side_width(card));
            let inside = w >= 1.0 && h >= 1.0 && w <= side_width(card);
            assert!(inside && h <= 320.0, "{width}x{height} {w}x{h}");
        }
    }
}
