use std::path::PathBuf;

use gpui::{relative, Overflow, Styled};
use image::RgbaImage;

use super::*;
use crate::theme::UiPrefs;

fn theme() -> Theme {
    Theme::from_prefs(UiPrefs::default())
}

fn key(path: &str) -> Key {
    Key {
        cwd: PathBuf::from("r"),
        path: path.to_string(),
        text: "1".to_string(),
    }
}

fn picture() -> Side {
    Side::Picture(Picture {
        width: 3,
        height: 2,
        bytes: 10,
        shown: RgbaImage::new(3, 2),
    })
}

fn gone() -> Side {
    Side::Absent
}

fn unread() -> Side {
    Side::Unreadable("why".to_string())
}

#[test]
fn nothing_is_drawn_unless_a_picture_is_wanted() {
    let mut state = ImageDiffs::default();
    assert!(state.strip(theme()).is_none());
    let a = key("a.png");
    state.want(Some(a.clone()));
    state.finish(
        &a,
        ImageDiff {
            before: picture(),
            after: picture(),
        },
    );
    assert!(state.strip(theme()).is_some());
    state.want(None);
    assert!(state.strip(theme()).is_none());
}

#[test]
fn the_strip_is_there_while_loading_and_for_every_pair_with_a_side() {
    type Sides = fn() -> Side;
    let sides: [Sides; 3] = [picture, gone, unread];
    let mut drawn = 0;
    for before in sides {
        for after in sides {
            let mut state = ImageDiffs::default();
            let a = key("dir/a.png");
            state.want(Some(a.clone()));
            assert!(state.strip(theme()).is_some(), "loading");
            let diff = ImageDiff {
                before: before(),
                after: after(),
            };
            let neither = matches!((&diff.before, &diff.after), (Side::Absent, Side::Absent));
            state.finish(&a, diff);
            assert_eq!(state.strip(theme()).is_none(), neither);
            drawn += usize::from(!neither);
            state.want(Some(key("b.png")));
            assert!(state.strip(theme()).is_some(), "loading the next");
        }
    }
    assert_eq!(drawn, 8);
}

#[test]
fn the_strip_takes_half_the_panel_at_most_and_scrolls_on_its_own() {
    let t = theme();
    let mut strip = strip_box(t);
    let style = strip.style();
    assert_eq!(style.max_size.height, Some(relative(0.5).into()));
    assert_eq!(style.overflow.y, Some(Overflow::Scroll));
    assert_eq!(style.flex_shrink, Some(0.0));
    assert!(style.border_widths.top.is_some());
    assert_eq!(style.border_color, Some(t.border().into()));
}
