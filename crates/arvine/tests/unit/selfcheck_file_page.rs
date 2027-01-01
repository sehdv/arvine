use gpui::{Keystroke, Modifiers, Styled};

use super::*;
use crate::shortcuts::{CHORDS, LEADER};

fn stroke(key: &str, mods: Modifiers) -> Keystroke {
    Keystroke {
        modifiers: mods,
        key: key.to_string(),
        key_char: None,
    }
}

/// Modifiers from a word of the letters c, s, a and w.
fn held(letters: &str) -> Modifiers {
    Modifiers {
        control: letters.contains('c'),
        shift: letters.contains('s'),
        alt: letters.contains('a'),
        platform: letters.contains('w'),
        function: false,
    }
}

fn text(lines: &[&str], cut: bool) -> Result<Text, String> {
    let lines = lines.iter().map(|line| line.to_string()).collect();
    Ok(Text { lines, cut })
}

fn open(page: &mut FilePage, path: &str) -> u64 {
    page.open(PathBuf::from("repo"), path.to_string(), None)
}

#[test]
fn the_target_row_is_the_line_and_never_past_the_end() {
    let table = [
        (None, 10, None),
        (Some(0), 10, Some(0)),
        (Some(1), 10, Some(0)),
        (Some(7), 10, Some(6)),
        (Some(10), 10, Some(9)),
        (Some(11), 10, Some(9)),
        (Some(u32::MAX), 10, Some(9)),
        (Some(1), 1, Some(0)),
        (Some(1), 0, None),
        (Some(u32::MAX), 0, None),
    ];
    for (line, rows, row) in table {
        assert_eq!(target_row(line, rows), row, "{line:?} of {rows}");
    }
}

#[test]
fn every_chord_of_the_app_closes_the_page_and_paste_does_not() {
    assert!(!CHORDS.is_empty());
    for (shortcut, letter) in CHORDS {
        let key = letter.to_ascii_lowercase().to_string();
        let want = if shortcut == AppShortcut::PasteClipboard {
            PageKey::Swallow
        } else {
            PageKey::Leave
        };
        assert_eq!(page_key(&stroke(&key, held("cs"))), want, "{letter}");
        // With the Windows key on top it is no shortcut of the app.
        let with_windows = page_key(&stroke(&key, held("csw")));
        assert_eq!(with_windows, PageKey::Swallow, "{letter}");
    }
    // The leader key opens the way to every action of its own list.
    assert!(!LEADER.is_empty());
    assert_eq!(page_key(&stroke("space", held("c"))), PageKey::Leave);
}

#[test]
fn every_key_leaves_only_when_it_is_the_leader_or_a_shortcut_without_paste() {
    let named = [
        "escape",
        "enter",
        "tab",
        "space",
        "backspace",
        "delete",
        "insert",
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "pageup",
        "pagedown",
        "f1",
        "f4",
        "f12",
    ];
    let printed = "abcdefghijklmnopqrstuvwxyz0123456789[]\\-=;',./`@^_".chars();
    let keys: Vec<String> = printed
        .map(String::from)
        .chain(named.iter().map(|key| key.to_string()))
        .collect();
    let mut left = 0;
    for key in &keys {
        for bits in 0..16u8 {
            let letters: String = "cswa"
                .chars()
                .enumerate()
                .filter(|(bit, _)| bits & (1 << bit) != 0)
                .map(|(_, letter)| letter)
                .collect();
            let m = held(&letters);
            let mut ks = stroke(key, m);
            ks.key_char = (key.chars().count() == 1).then(|| key.clone());
            let action = map_keystroke(key, ks.key_char.as_deref(), m.control, m.shift, m.alt);
            let app =
                matches!(action, InputAction::Shortcut(s) if s != AppShortcut::PasteClipboard);
            let leader = key == "space" && m.control && !m.shift && !m.alt;
            let got = page_key(&ks);
            let leaves = !m.platform && (app || leader);
            assert_eq!(got == PageKey::Leave, leaves, "{key} {letters}");
            left += usize::from(leaves);
            if !leaves && (m.control || m.alt || m.platform) {
                assert_eq!(got, PageKey::Swallow, "{key} {letters}");
            }
        }
    }
    // Every chord but paste, the leader, both tab keys and both page scrolls.
    assert!(left >= CHORDS.len() - 1 + 5, "{left}");
}

#[test]
fn plain_keys_close_scroll_or_are_swallowed() {
    let table = [
        ("escape", "", PageKey::Close),
        ("escape", "s", PageKey::Close),
        ("Escape", "", PageKey::Close),
        ("escape", "c", PageKey::Swallow),
        ("up", "", PageKey::Scroll(Move::Up)),
        ("down", "", PageKey::Scroll(Move::Down)),
        ("pageup", "", PageKey::Scroll(Move::PageUp)),
        ("pagedown", "", PageKey::Scroll(Move::PageDown)),
        ("home", "", PageKey::Scroll(Move::Top)),
        ("end", "", PageKey::Scroll(Move::Bottom)),
        ("home", "c", PageKey::Swallow),
        ("pageup", "s", PageKey::Leave),
        ("insert", "s", PageKey::Swallow),
        ("y", "cs", PageKey::Swallow),
        ("c", "c", PageKey::Swallow),
        ("q", "ca", PageKey::Swallow),
        ("a", "", PageKey::Swallow),
        ("a", "s", PageKey::Swallow),
        ("enter", "", PageKey::Swallow),
        ("tab", "", PageKey::Swallow),
        ("space", "", PageKey::Swallow),
        ("left", "", PageKey::Swallow),
        ("f4", "a", PageKey::Swallow),
    ];
    for (key, mods, want) in table {
        assert_eq!(page_key(&stroke(key, held(mods))), want, "{key} {mods}");
    }
}

#[test]
fn scrolling_stays_between_the_top_and_the_bottom() {
    // 100 rows in a view of 10 rows.
    let (rows, view) = (100, 10. * ROW);
    let end = 90. * ROW;
    let table = [
        (Move::Up, 0., 0.),
        (Move::Up, 5. * ROW, 4. * ROW),
        (Move::Down, 0., ROW),
        (Move::Down, end, end),
        (Move::PageUp, 50. * ROW, 41. * ROW),
        (Move::PageUp, ROW, 0.),
        (Move::PageDown, 0., 9. * ROW),
        (Move::PageDown, end - ROW, end),
        (Move::Top, 50. * ROW, 0.),
        (Move::Bottom, 0., end),
    ];
    for (by, top, want) in table {
        assert_eq!(scrolled(by, top, rows, view), want, "{by:?} from {top}");
    }
    let all = [
        Move::Up,
        Move::Down,
        Move::PageUp,
        Move::PageDown,
        Move::Top,
        Move::Bottom,
    ];
    for by in all {
        // A file that fits, and no file, never move.
        assert_eq!(scrolled(by, 0., 3, view), 0., "{by:?}");
        assert_eq!(scrolled(by, 0., 0, view), 0., "{by:?}");
    }
    // A view lower than one row still moves on a page key.
    assert_eq!(scrolled(Move::PageDown, 0., rows, 5.), ROW);
    assert_eq!(scrolled(Move::PageUp, ROW, rows, 5.), 0.);
}

#[test]
fn only_the_newest_open_fills_the_page() {
    // Each digit is a file: its first appearance opens it, its second ends its read.
    fn orders(left: [u8; 3], so_far: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if left == [0; 3] {
            out.push(so_far.clone());
        }
        for (file, times) in left.iter().enumerate() {
            if *times > 0 {
                let mut rest = left;
                rest[file] -= 1;
                so_far.push(file);
                orders(rest, so_far, out);
                so_far.pop();
            }
        }
    }
    let mut all = Vec::new();
    orders([2; 3], &mut Vec::new(), &mut all);
    assert_eq!(all.len(), 90);
    let names = ["a", "b", "c"];
    for order in &all {
        // A close after any number of steps, or none at all.
        for close_at in 0..=order.len() + 1 {
            let mut page = FilePage::default();
            let mut tickets = [None; 3];
            let mut newest = None;
            let mut filled = false;
            for (step, &file) in order.iter().enumerate() {
                if step == close_at {
                    page.close();
                    newest = None;
                }
                match tickets[file] {
                    None => {
                        tickets[file] = Some(open(&mut page, names[file]));
                        newest = Some(file);
                        filled = false;
                    }
                    Some(ticket) => {
                        let took = page.finish(ticket, text(&[names[file]], false));
                        assert_eq!(took, newest == Some(file), "{order:?} {close_at}");
                        filled |= took;
                    }
                }
            }
            if close_at == order.len() {
                page.close();
                newest = None;
            }
            assert_eq!(
                page.open.is_some(),
                newest.is_some(),
                "{order:?} {close_at}"
            );
            if let (Some(file), Some(shown)) = (newest, &page.open) {
                assert_eq!(shown.path, names[file]);
                let lines = match &shown.content {
                    Content::Shown { lines, .. } => lines.clone(),
                    _ => Vec::new(),
                };
                assert_eq!(!lines.is_empty(), filled, "{order:?} {close_at}");
                assert!(lines.iter().all(|line| line == names[file]));
            }
        }
    }
}

#[test]
fn the_number_column_holds_the_last_line_number() {
    let digit = number_width(1);
    assert!(digit >= CODE * 0.55, "narrower than a Consolas digit");
    for (rows, digits) in [(0, 1.), (1, 1.), (9, 1.), (10, 2.), (999, 3.), (20_000, 5.)] {
        assert_eq!(number_width(rows), digit * digits, "{rows}");
    }
}

#[test]
fn the_page_is_most_of_the_window_up_to_a_limit() {
    let table = [
        ((0., 0.), (0., 0.)),
        ((200., 100.), (160., 80.)),
        ((1000., 700.), (800., 560.)),
        ((1400., 880.), (1100., 704.)),
        ((3840., 2160.), (1100., 800.)),
    ];
    for ((width, height), want) in table {
        assert_eq!(page_size(width, height), want, "{width}x{height}");
    }
}

#[test]
fn each_state_says_what_happened() {
    let mut page = FilePage::default();
    let notes = |page: &FilePage| {
        let content = &page.open.as_ref().expect("open").content;
        (content.instead(), content.below())
    };
    let ticket = open(&mut page, "a");
    assert_eq!(notes(&page), (Some("Loading…".to_string()), None));
    page.finish(ticket, Err("it is not a text file".into()));
    let failed = "This file cannot be shown: it is not a text file";
    assert_eq!(notes(&page), (Some(failed.to_string()), None));

    let table = [
        (text(&[], false), Some("The file is empty"), None),
        (text(&["x"], false), None, None),
        (text(&[""], false), None, None),
        (
            text(&["x"], true),
            None,
            Some("Only the beginning is shown"),
        ),
    ];
    for (result, instead, below) in table {
        let ticket = open(&mut page, "a");
        page.finish(ticket, result);
        assert_eq!(notes(&page), (instead.map(str::to_string), below));
    }
}

#[test]
fn a_panic_while_reading_ends_as_a_failure() {
    let ended = caught(|| panic!("boom"));
    let reason = ended.err().expect("a failure");
    assert!(!reason.is_empty() && !reason.contains("boom"), "{reason}");
    assert_eq!(caught(|| Err("no".into())).err().as_deref(), Some("no"));
    let read = caught(|| text(&["x"], true)).expect("the text");
    assert!(read.cut && read.lines == ["x"]);
}

#[test]
fn the_widest_line_sets_the_width_of_the_list() {
    let cases: [(&[&str], usize); 4] = [
        (&["a"], 0),
        (&["a", "abc", "ab"], 1),
        (&["ééé", "abcd", ""], 1),
        (&["", "", "x"], 2),
    ];
    for (lines, want) in cases {
        let mut page = FilePage::default();
        let ticket = open(&mut page, "a");
        page.finish(ticket, text(lines, false));
        match &page.open.as_ref().expect("open").content {
            Content::Shown { widest, .. } => assert_eq!(*widest, want, "{lines:?}"),
            _ => panic!("not shown"),
        }
    }
}

#[test]
fn the_card_has_the_surface_of_the_command_search() {
    let themes = [false, true].map(|light| Theme {
        light,
        ..Theme::from_frosted(false)
    });
    for t in themes {
        let mut got = card(t);
        let mut like = gpui::div()
            .bg(t.bg_floating())
            .shadow_lg()
            .border_1()
            .border_color(t.border())
            .rounded(Radius::lg());
        let (got, like) = (got.style(), like.style());
        assert_eq!(got.background, like.background);
        assert_eq!(got.border_color, like.border_color);
        assert_eq!(got.border_widths, like.border_widths);
        assert_eq!(got.corner_radii, like.corner_radii);
        assert_eq!(got.box_shadow, like.box_shadow);
    }
}

#[test]
fn every_target_row_is_inside_the_file() {
    let mut cases = 0;
    for rows in 0..=40usize {
        for line in (0..=50u32).chain([u32::MAX - 1, u32::MAX]) {
            let row = target_row(Some(line), rows);
            let want = (rows > 0).then(|| (line.max(1) as usize).min(rows) - 1);
            assert_eq!(row, want, "line {line} of {rows}");
            cases += 1;
        }
        assert_eq!(target_row(None, rows), None, "{rows}");
    }
    assert_eq!(cases, 41 * 53);
}

#[test]
fn no_scroll_key_leaves_the_file_or_skips_a_row() {
    let mut cases = 0;
    for rows in [0, 1, 2, 9, 10, 11, 100, 20_000] {
        for view in [0., 5., ROW, ROW + 1., 10. * ROW, 10.5 * ROW, 4000.] {
            let end = (rows as f32 * ROW - view).max(0.);
            // Whole pixels, so that the differences below are exact.
            for top in [0., (end / 3.).floor(), (end / 2.).floor(), end] {
                let to = |by| scrolled(by, top, rows, view);
                let step = (view - ROW).max(ROW);
                let at = format!("{rows} rows, view {view}, top {top}");
                assert!(to(Move::Up) <= top && top - to(Move::Up) <= ROW, "{at}");
                assert!(to(Move::Down) >= top && to(Move::Down) - top <= ROW, "{at}");
                assert!(to(Move::PageUp) <= to(Move::Up), "{at}");
                assert!(to(Move::PageDown) >= to(Move::Down), "{at}");
                assert!(top - to(Move::PageUp) <= step, "{at}");
                assert!(to(Move::PageDown) - top <= step, "{at}");
                assert_eq!((to(Move::Top), to(Move::Bottom)), (0., end), "{at}");
                for by in [Move::Up, Move::Down, Move::PageUp, Move::PageDown] {
                    assert!((0. ..=end).contains(&to(by)), "{by:?} {at}");
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 8 * 7 * 4);
}

#[test]
fn a_key_moves_the_lines_down_or_up_and_keeps_the_sideways_place() {
    let mut page = FilePage::default();
    let ticket = open(&mut page, "a");
    let all = [
        Move::Down,
        Move::PageDown,
        Move::Up,
        Move::PageUp,
        Move::Bottom,
        Move::Top,
    ];
    // Nothing to move while the file is loading.
    all.into_iter().for_each(|by| page.scroll(by));
    let lines = ["x"; 100];
    page.finish(ticket, text(&lines, false));
    let handle = page.open.as_ref().map(|open| open.scroll.clone());
    let handle = handle.expect("open").0.borrow().base_handle.clone();
    handle.set_offset(gpui::point(px(-30.), px(0.)));
    let mut top = 0.;
    for by in all {
        // Nothing is painted here, so the view has no height.
        top = scrolled(by, top, lines.len(), 0.);
        page.scroll(by);
        assert_eq!(handle.offset(), gpui::point(px(-30.), px(-top)), "{by:?}");
    }
    page.close();
    page.scroll(Move::Down);
}

#[test]
fn the_page_goes_to_its_line_in_the_middle_of_the_view() {
    for (line, want) in [
        (None, None),
        (Some(1), Some(0)),
        (Some(40), Some(39)),
        (Some(999), Some(99)),
    ] {
        let mut page = FilePage::default();
        let ticket = page.open(PathBuf::from("repo"), "a".into(), line);
        page.finish(ticket, text(&["x"; 100], false));
        let open = page.open.as_ref().expect("open");
        let state = open.scroll.0.borrow();
        let asked = state.deferred_scroll_to_item;
        assert_eq!(asked.map(|to| to.item_index), want, "{line:?}");
        if let Some(to) = asked {
            assert_eq!(to.strategy, ScrollStrategy::Center);
            // Also when the row is already in sight.
            assert!(to.scroll_strict);
        }
    }
}

#[test]
fn a_read_that_nobody_waits_for_changes_nothing() {
    let mut page = FilePage::default();
    assert!(!page.finish(0, text(&["x"], false)));
    assert!(!page.finish(1, text(&["x"], false)));
    let first = open(&mut page, "a");
    page.close();
    assert!(!page.finish(first, text(&["x"], false)));
    assert!(!page.is_open());
    let second = open(&mut page, "a");
    assert!(!page.finish(first, Err("old".into())));
    assert!(page.finish(second, text(&["x"], false)));
    assert!(page.is_open());
}

#[test]
fn only_unmodified_named_keys_close_or_scroll_the_page() {
    let named = ["escape", "up", "down", "pageup", "pagedown", "home", "end"];
    let others = ["a", "q", "é", "中", "@", "enter", "tab", "insert", "f1", ""];
    let mut cases = 0;
    for key in named.into_iter().chain(others) {
        for mods in [
            "", "s", "c", "a", "w", "ca", "cs", "as", "sw", "cw", "aw", "casw",
        ] {
            let mut ks = stroke(key, held(mods));
            // What a keyboard types with these, AltGr included.
            ks.key_char = (key.chars().count() == 1).then(|| key.to_string());
            let got = page_key(&ks);
            let acts = matches!(got, PageKey::Close | PageKey::Scroll(_));
            let unmodified = mods.is_empty() || mods == "s";
            // Shift with a page key is the app's own scroll of the pane.
            let apps = mods == "s" && key.starts_with("page");
            let want = unmodified && named.contains(&key) && !apps;
            assert_eq!(acts, want, "{key:?} {mods}: {got:?}");
            cases += 1;
        }
    }
    assert_eq!(cases, 17 * 12);
}

#[test]
fn real_files_of_the_repository_are_shown_or_refused() {
    let repo = tempfile::tempdir().expect("temp");
    let write = |name: &str, bytes: &[u8]| {
        std::fs::write(repo.path().join(name), bytes).expect("write");
    };
    write("crlf é.txt", b"one\r\n\ttwo, the longest\r\n\r\n");
    write("empty", b"");
    write("binary", b"a\0b");
    std::fs::create_dir(repo.path().join("folder")).expect("folder");
    let read = |name: &str| {
        let mut page = FilePage::default();
        let ticket = open(&mut page, name);
        let result = caught(|| repo_files::read(repo.path(), name));
        assert!(page.finish(ticket, result));
        page.open.expect("open").content
    };
    match read("crlf é.txt") {
        Content::Shown { lines, cut, widest } => {
            assert_eq!(lines, ["one", "    two, the longest", ""]);
            assert!(!cut && widest == 1);
        }
        other => panic!("{:?}", other.instead()),
    }
    let empty = read("empty").instead();
    assert_eq!(empty.as_deref(), Some("The file is empty"));
    for name in [
        "binary",
        "folder",
        "missing",
        "../outside",
        ".git/config",
        "",
    ] {
        let said = read(name).instead().unwrap_or_default();
        assert!(
            said.starts_with("This file cannot be shown: "),
            "{name:?} {said}"
        );
    }
}

// The list measures its widest line with the text style around it, not with its own.
#[test]
fn the_box_around_the_lines_sets_the_code_font() {
    let mut got = code_area();
    let mut like = gpui::div()
        .font_family(CODE_FONT)
        .text_size(px(CODE))
        .line_height(px(ROW));
    let (got, like) = (&got.style().text, &like.style().text);
    assert_eq!(got.font_family, like.font_family);
    assert_eq!(got.font_size, like.font_size);
    assert_eq!(got.line_height, like.line_height);
}
