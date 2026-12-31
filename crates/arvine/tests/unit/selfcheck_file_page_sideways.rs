use gpui::{point, Styled};

use super::*;
use crate::theme::GlassStyle;

fn themes() -> impl Iterator<Item = Theme> {
    [(false, false), (false, true), (true, false), (true, true)]
        .into_iter()
        .map(|(frosted, light)| Theme {
            light,
            ..Theme::from_frosted(frosted)
        })
}

#[test]
fn the_number_cell_moves_by_what_was_scrolled_and_never_left_of_the_edge() {
    let table = [
        (0., 0.),
        (-0.5, 0.5),
        (-30., 30.),
        (-10_000., 10_000.),
        (5., 0.),
    ];
    for (offset, at) in table {
        assert_eq!(pinned_at(px(offset)), at, "{offset}");
    }
}

#[test]
fn the_pinned_cell_covers_the_text_only_while_it_is_scrolled_sideways() {
    for t in themes() {
        for marked in [false, true] {
            for at in [0., 0.5, 300.] {
                let case = format!("frosted {} light {} {marked} {at}", t.frosted, t.light);
                let mut got = pinned_cell(t, 4, 30., marked, at);
                let got = got.style();
                let mut place = gpui::div().absolute().top_0().left(px(at));
                let place = place.style();
                assert_eq!(got.position, place.position, "{case}");
                assert_eq!(got.inset.left, place.inset.left, "{case}");
                assert_eq!(got.inset.top, place.inset.top, "{case}");

                let solid = gpui::Rgba {
                    a: 1.,
                    ..t.bg_floating()
                };
                let ground = if marked {
                    solid.blend(t.bg_card_active())
                } else {
                    solid
                };
                assert_eq!(ground.a, 1., "{case}");
                let mut like = gpui::div().when(at > 0., |el| el.bg(ground));
                assert_eq!(got.background, like.style().background, "{case}");

                let edge = if marked {
                    t.border_focus()
                } else {
                    gpui::transparent_black().into()
                };
                let mut like = gpui::div().border_color(edge);
                assert_eq!(got.border_color, like.style().border_color, "{case}");
            }
        }
    }
}

// The copy in the row holds the room, so the text starts where the pinned cell ends.
#[test]
fn the_cell_in_the_row_takes_the_room_of_the_pinned_one() {
    let t = Theme::from_frosted(false);
    for marked in [false, true] {
        let mut held = number_cell(t, 30., String::new(), marked);
        let mut pinned = pinned_cell(t, 4, 30., marked, 12.);
        let mut like = gpui::div()
            .h(px(ROW))
            .border_l_2()
            .pl(Space::sm())
            .pr(Space::md());
        let (held, pinned, like) = (held.style(), pinned.style(), like.style());
        for got in [held, pinned] {
            assert_eq!(got.border_widths, like.border_widths);
            assert_eq!(got.padding, like.padding);
            assert_eq!(got.size, like.size);
            assert_eq!(got.margin, like.margin);
        }
    }
}

#[test]
fn the_row_adds_no_room_of_its_own_and_keeps_the_marked_ground() {
    let t = Theme::from_frosted(false);
    for marked in [false, true] {
        for at in [0., 50.] {
            let mut got = line_row(t, 0, "text", 30., marked, at);
            let got = got.style();
            let mut like = gpui::div()
                .pr(Space::md())
                .when(marked, |el| el.bg(t.bg_card_active()));
            let like = like.style();
            assert_eq!(got.background, like.background, "{marked} {at}");
            assert_eq!(got.padding, like.padding, "{marked} {at}");
            assert_eq!(got.gap, like.gap, "{marked} {at}");
            assert_eq!(got.border_widths, like.border_widths, "{marked} {at}");
        }
    }
}

#[test]
fn another_file_starts_at_the_left_edge_and_the_top() {
    let mut page = FilePage::default();
    for path in ["a", "a", "b"] {
        page.open(PathBuf::from("repo"), path.into(), None);
        let open = page.open.as_ref().expect("open");
        let handle = open.scroll.0.borrow().base_handle.clone();
        assert_eq!(handle.offset(), point(px(0.), px(0.)), "{path}");
        handle.set_offset(point(px(-300.), px(-40.)));
    }
}

#[test]
fn any_offset_puts_the_cell_at_what_was_scrolled() {
    let steps = [0., 0.001, 0.5, 1., 2., 29.999, 30., 1_099.5, 65_536., 4e6];
    for step in steps {
        for offset in [step, -step] {
            let at = pinned_at(px(offset));
            assert!(at >= 0., "{offset}: {at}");
            assert_eq!(at, if offset < 0. { step } else { 0. }, "{offset}");
        }
    }
}

#[test]
fn under_every_look_the_ground_is_solid_and_the_colour_of_the_row() {
    let mut cases = 0;
    for base in themes() {
        for glass_style in [GlassStyle::FrostedLiquid, GlassStyle::Liquid] {
            for opacity_pct in [0, 1, 40, 76, 82, 99, 100] {
                let t = Theme {
                    glass_style,
                    opacity_pct,
                    ..base
                };
                for (marked, row) in [(false, 0), (true, 0), (false, 99_999), (true, 9)] {
                    for at in [0., -0., 0.001, 1., 100_000.] {
                        let case = format!(
                            "frosted {} light {} {opacity_pct} {marked} {row} {at}",
                            t.frosted, t.light
                        );
                        // What the row shows: its tint over the colour of the card.
                        let (card, tint) = (t.bg_floating(), t.bg_card_active());
                        let part = if marked { tint.a } else { 0. };
                        let mix = |under: f32, over: f32| under * (1. - part) + over * part;
                        let ground = gpui::Rgba {
                            r: mix(card.r, tint.r),
                            g: mix(card.g, tint.g),
                            b: mix(card.b, tint.b),
                            a: 1.,
                        };
                        let mut got = pinned_cell(t, row, 30., marked, at);
                        let mut like = gpui::div().when(at > 0., |el| el.bg(ground));
                        let background = like.style().background.clone();
                        assert_eq!(got.style().background, background, "{case}");
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 4 * 2 * 7 * 4 * 5);
}

#[test]
fn no_line_and_no_sideways_place_changes_the_box_of_a_row() {
    let t = Theme::from_frosted(true);
    let long = "x".repeat(100_000);
    let lines = ["", " ", "a", "é中😀", "\ttab", long.as_str()];
    let mut cases = 0;
    for marked in [false, true] {
        let mut like = line_row(t, 0, "a", 30., marked, 0.);
        let like = like.style();
        for line in lines {
            for at in [0., 1., 100_000.] {
                let mut got = line_row(t, 7, line, 30., marked, at);
                assert!(got.style() == like, "{marked} {at} {}", line.len());
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 2 * 6 * 3);
}

#[test]
fn the_page_reads_the_sideways_place_of_the_file_it_shows() {
    let mut page = FilePage::default();
    assert_eq!(page.sideways(), 0.);
    for path in ["a", "b"] {
        let ticket = page.open(PathBuf::from("repo"), path.into(), None);
        // While loading and after, a new file is at the left edge.
        assert_eq!(page.sideways(), 0., "{path}");
        let lines = vec!["x".to_string()];
        page.finish(ticket, Ok(Text { lines, cut: false }));
        assert_eq!(page.sideways(), 0., "{path}");
        let open = page.open.as_ref().expect("open");
        let handle = open.scroll.0.borrow().base_handle.clone();
        for x in [-1., -300., 0.] {
            handle.set_offset(point(px(x), px(-40.)));
            assert_eq!(page.sideways(), -x, "{path} {x}");
        }
        handle.set_offset(point(px(-300.), px(0.)));
    }
    page.close();
    assert_eq!(page.sideways(), 0.);
}
