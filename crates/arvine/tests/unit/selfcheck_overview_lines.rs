use super::*;
use gpui::{relative, Display, Styled, Visibility};

#[test]
fn a_section_divider_keeps_its_height_and_theme_colour() {
    for light in [false, true] {
        for frosted in [false, true] {
            let mut t = Theme::from_frosted(frosted);
            t.light = light;
            let mut line = section_divider(t);
            let style = line.style();
            let case = format!("light {light}, frosted {frosted}");
            assert_eq!(style.flex_shrink, Some(0.), "{case}");
            assert_eq!(style.size.height, Some(px(1.).into()), "{case}");
            assert_eq!(style.size.width, Some(relative(1.).into()), "{case}");
            assert_eq!(style.background, Some(t.border().into()), "{case}");
            // Nothing may hide the line, squash it or stretch it into a band.
            assert_ne!(style.display, Some(Display::None), "{case}");
            assert_ne!(style.visibility, Some(Visibility::Hidden), "{case}");
            assert_eq!(style.opacity, None, "{case}");
            assert_eq!(style.max_size.height, None, "{case}");
            assert_eq!(style.flex_grow.unwrap_or(0.), 0., "{case}");
        }
    }
}
