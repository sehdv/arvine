//! Attack tests for the terminal look: pick after pick, odd font lists and stale cell sizes.

use gpui::{div, point, px, red, AbsoluteLength, Styled};
use std::cell::Cell;

use super::super::settings_rows::{rows, visible, Page};
use super::super::terminal_element::Grid;
use super::*;

use TerminalFont::{CascadiaMono, Consolas, FiraCode, JetBrainsMono};

const FONTS: [TerminalFont; 4] = [Consolas, CascadiaMono, JetBrainsMono, FiraCode];

fn looks() -> Vec<TerminalLook> {
    FONTS
        .into_iter()
        .flat_map(|font| {
            TerminalSize::ALL
                .into_iter()
                .map(move |size| TerminalLook { font, size })
        })
        .collect()
}

fn lists() -> Vec<Vec<TerminalFont>> {
    (0..16u32)
        .map(|mask| {
            (0..4)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| FONTS[i])
                .collect()
        })
        .collect()
}

fn names(there: &[TerminalFont]) -> Vec<String> {
    there.iter().map(|f| f.family().to_string()).collect()
}

/// What a pane must show, said without the code under test.
fn shown(look: TerminalLook, there: &[TerminalFont]) -> (&'static str, f32) {
    let family = if there.contains(&look.font) {
        look.font.family()
    } else {
        "Consolas"
    };
    let size = match look.size {
        TerminalSize::Small => 11.,
        TerminalSize::Normal => 12.,
        TerminalSize::Large => 14.,
        TerminalSize::Larger => 17.,
    };
    (family, size)
}

fn pane(settings: &TerminalSettings) -> (String, AbsoluteLength) {
    let mut body = settings.dress(div());
    let text = &Styled::style(&mut body).text;
    (
        text.font_family.as_ref().expect("family").to_string(),
        text.font_size.expect("size"),
    )
}

fn want_pane(look: TerminalLook, there: &[TerminalFont]) -> (String, AbsoluteLength) {
    let (family, size) = shown(look, there);
    (family.to_string(), px(size).into())
}

/// Grids as painted by several panes, some of which may never be painted again.
fn painted() -> Grids {
    let grids = Grids::default();
    for pid in [1u64, 2, 9, u64::MAX] {
        let grid = Grid {
            origin: point(px(0.), px(0.)),
            cell_w: px(6.6),
            line_h: px(19.),
        };
        grids.borrow_mut().insert(pid, grid);
    }
    grids
}

#[test]
fn cell_sizes_are_forgotten_exactly_when_the_pane_text_changes() {
    let (mut cleared, mut kept) = (0, 0);
    for there in lists() {
        for from in looks() {
            for to in looks() {
                let mut settings = TerminalSettings::load_from(from, || names(&there));
                settings.installed(|| names(&there));
                let grids = painted();
                settings.change(to, &grids);
                assert_eq!(settings.look, to);
                assert_eq!(pane(&settings), want_pane(to, &there));
                let changed = shown(from, &there) != shown(to, &there);
                let left = grids.borrow().len();
                assert_eq!(
                    left,
                    if changed { 0 } else { 4 },
                    "{from:?} to {to:?} with {there:?}"
                );
                if changed {
                    cleared += 1;
                } else {
                    kept += 1;
                }
            }
        }
    }
    assert_eq!(cleared + kept, 16 * 16 * 16);
    assert!(cleared > 0 && kept >= 16 * 16, "{cleared} {kept}");
}

#[test]
fn any_two_picks_show_at_once() {
    let (mut cases, mut want_cases) = (0, 0);
    for there in lists() {
        let offered = 1 + there.iter().filter(|f| **f != Consolas).count() + 4;
        for start in looks() {
            want_cases += offered * offered;
            for first in 0..offered {
                for second in 0..offered {
                    let mut settings = TerminalSettings::load_from(start, || names(&there));
                    for index in [first, second] {
                        // The window, as it is drawn before each click.
                        let installed = settings.installed(|| names(&there)).to_vec();
                        let mut choices = font_choices(settings.look, &installed);
                        choices.extend(size_choices(settings.look));
                        assert_eq!(choices.len(), offered);
                        assert_eq!(choices.iter().filter(|c| c.active).count(), 2);
                        let pick = choices[index].look;
                        settings.change(pick, &painted());
                        assert_eq!(
                            pane(&settings),
                            want_pane(pick, &there),
                            "{start:?} {first} {second} {there:?}"
                        );
                    }
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, want_cases);
    assert!(cases > 10_000, "{cases}");
}

#[test]
fn every_look_is_the_same_after_a_restart() {
    let home = tempfile::tempdir().expect("temp dir");
    let mut cases = 0;
    for there in lists() {
        for look in looks() {
            look.save(home.path()).expect("save");
            let again = TerminalSettings::load(home.path(), || names(&there));
            assert_eq!(again.look, look);
            assert_eq!(pane(&again), want_pane(look, &there), "{there:?}");
            cases += 1;
        }
    }
    assert_eq!(cases, 16 * 16);
}

#[test]
fn only_the_exact_family_name_in_any_ascii_case_counts() {
    let mut cases = 0;
    for font in [CascadiaMono, JetBrainsMono, FiraCode] {
        let name = font.family();
        let not = [
            String::new(),
            format!(" {name}"),
            format!("{name} "),
            format!("{name}\0"),
            format!("{name} Retina"),
            format!("{name}\u{301}"),
            name.replace(' ', ""),
            name.replace(' ', "  "),
            name.replace(' ', "\u{a0}"),
            name.replace('o', "\u{43e}"),
            name.replace('i', "\u{130}"),
            "x".repeat(1 << 20),
        ];
        let not: Vec<_> = not.into_iter().filter(|n| n != name).collect();
        let mut huge: Vec<String> = (0..100_000).map(|i| format!("Font {i}")).collect();
        huge.push(name.to_ascii_lowercase());
        huge.push(name.to_ascii_uppercase());
        let table = not
            .iter()
            .map(|n| (vec![n.clone(), n.clone()], false))
            .chain([(huge, true), (vec![name.to_string(); 3], true)]);
        for (list, there) in table {
            let look = TerminalLook {
                font,
                size: TerminalSize::Large,
            };
            let settings = TerminalSettings::load_from(look, || list.clone());
            let have: &[TerminalFont] = if there { &[font] } else { &[] };
            assert_eq!(pane(&settings), want_pane(look, have), "{:.40?}", list);
            let offered: Vec<_> = font_choices(look, &list).iter().map(|c| c.label).collect();
            let want: &[&str] = if there {
                &["Consolas", name]
            } else {
                &["Consolas"]
            };
            assert_eq!(offered, want, "{:.40?}", list);
            cases += 1;
        }
    }
    assert!(cases >= 36, "{cases}");
}

#[test]
fn a_list_without_the_font_is_not_asked_for_again() {
    for font in [CascadiaMono, JetBrainsMono, FiraCode] {
        let asked = Cell::new(0);
        let list = || {
            asked.set(asked.get() + 1);
            Vec::new()
        };
        let look = TerminalLook {
            font,
            size: TerminalSize::Small,
        };
        let settings = TerminalSettings::load_from(look, list);
        assert!(settings.installed(list).is_empty());
        assert_eq!(pane(&settings), want_pane(look, &[]));
        assert_eq!(asked.get(), 1);
    }
}

#[test]
fn dressing_a_pane_sets_nothing_but_family_and_size() {
    for look in looks() {
        let settings = TerminalSettings::load_from(look, || names(&FONTS));
        let mut body = settings.dress(div().text_color(red()).p(px(8.)));
        let style = Styled::style(&mut body);
        assert_eq!(style.text.color, Some(red()));
        // The row height follows the size.
        assert_eq!(style.text.line_height, None);
        assert_eq!(style.text.font_weight, None);
        assert!(style.padding.left.is_some());
    }
}

#[test]
fn the_old_rows_are_all_still_there_around_the_two_new_ones() {
    let titles: Vec<_> = rows().iter().map(|r| r.title).collect();
    assert_eq!(titles[3..5], ["Terminal font", "Terminal text size"]);
    let old: Vec<_> = titles[..3].iter().chain(&titles[5..]).copied().collect();
    assert!(old.len() >= 23, "{old:?}");
    assert_eq!(old[..3], ["Theme", "Surface", "Opacity"]);
    assert_eq!(old[3], "Commit and merge review");
    let all = rows();
    for query in ["text size", "INSTALLED", "terminal font", "how large"] {
        let found = visible(&all, Page::Keyboard, query);
        assert!(!found.is_empty(), "{query}");
        assert!(
            found.iter().all(|r| r.page == Page::Appearance),
            "{query}: {found:?}"
        );
    }
}
