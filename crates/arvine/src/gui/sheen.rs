//! A soft highlight that follows the pointer over UI surfaces.

use std::sync::{Arc, LazyLock};

use gpui::{
    canvas, point, prelude::*, px, size, Bounds, Canvas, Corners, DispatchPhase, Hitbox,
    HitboxBehavior, Image, ImageFormat, MouseExitEvent, MouseMoveEvent, Pixels, Point, Window,
};

use super::icons::{SHEEN_LIGHT_PNG_BYTES, SHEEN_PNG_BYTES};

/// Side of both sprites in physical pixels (assets/icons/sheen*.png).
const SPRITE_PX: f32 = 392.0;

static DARK_SPRITE: LazyLock<Arc<Image>> = LazyLock::new(|| png_image(SHEEN_PNG_BYTES));
static LIGHT_SPRITE: LazyLock<Arc<Image>> = LazyLock::new(|| png_image(SHEEN_LIGHT_PNG_BYTES));

fn png_image(bytes: &[u8]) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::PNG, bytes.to_vec()))
}

fn sprite_for(light: bool) -> &'static Arc<Image> {
    if light {
        &LIGHT_SPRITE
    } else {
        &DARK_SPRITE
    }
}

/// The highlight layer of a surface: add it as the first child, so content paints above it.
/// `radius` is the surface's inner corner radius (its outer radius less the border).
pub(super) fn sheen(radius: Pixels, light: bool) -> Canvas<Hitbox> {
    layer(false, radius, light)
}

/// `sheen` for a surface that scrolls, where the layer's own bounds move with the content.
pub(super) fn scroll_sheen(radius: Pixels, light: bool) -> Canvas<Hitbox> {
    layer(true, radius, light)
}

/// Where the sprite lands, in logical pixels, to be centred on the pointer at 1:1 physical size.
fn sprite_bounds(pointer: Point<Pixels>, scale: f32) -> Bounds<Pixels> {
    let side = px(SPRITE_PX / scale);
    Bounds::new(
        point(pointer.x - side / 2., pointer.y - side / 2.),
        size(side, side),
    )
}

/// A pointer event matters only when the highlight must appear, move or go away.
fn needs_repaint(over: bool, lit: bool) -> bool {
    over || lit
}

fn layer(scrolls: bool, radius: Pixels, light: bool) -> Canvas<Hitbox> {
    canvas(
        move |bounds, window: &mut Window, _| {
            // A scroll container's content mask is the surface itself.
            let surface = if scrolls {
                window.content_mask().bounds
            } else {
                bounds
            };
            window.insert_hitbox(surface, HitboxBehavior::Normal)
        },
        move |_, hitbox, window, cx| {
            let lit = window.is_window_hovered() && hitbox.is_hovered(window);
            if lit {
                if let Some(sprite) = sprite_for(light).clone().use_render_image(window, cx) {
                    let area = sprite_bounds(window.mouse_position(), window.scale_factor());
                    // A failed upload only loses the decoration.
                    let _ = window.paint_image(
                        hitbox.bounds,
                        area,
                        Corners::all(radius),
                        sprite,
                        0,
                        false,
                    );
                }
            }
            let view = window.current_view();
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && needs_repaint(hitbox.is_hovered(window), lit)
                {
                    cx.notify(view);
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && needs_repaint(false, lit) {
                    cx.notify(view);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use gpui::Rgba;

    #[test]
    fn sprite_is_centred_on_the_pointer_at_physical_size() {
        for scale in [1.0, 1.5] {
            let area = sprite_bounds(point(px(300.), px(200.)), scale);
            assert_eq!(area.size.width, px(SPRITE_PX / scale));
            assert_eq!(area.size.height, area.size.width);
            assert_eq!(area.center(), point(px(300.), px(200.)));
        }
    }

    #[test]
    fn repaints_on_enter_move_and_leave_only() {
        assert!(needs_repaint(true, false), "enter");
        assert!(needs_repaint(true, true), "move");
        assert!(needs_repaint(false, true), "leave");
        assert!(!needs_repaint(false, false), "over a terminal");
    }

    #[test]
    fn each_theme_gets_its_own_sprite() {
        assert_eq!(sprite_for(false).bytes(), SHEEN_PNG_BYTES);
        assert_eq!(sprite_for(true).bytes(), SHEEN_LIGHT_PNG_BYTES);
    }

    /// RGBA pixels of a sprite, after checking its size.
    fn pixels(bytes: &[u8]) -> Vec<u8> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().expect("header");
        let mut data = vec![0; reader.output_buffer_size().expect("size")];
        let info = reader.next_frame(&mut data).expect("pixels");
        let side = SPRITE_PX as usize;
        assert_eq!((info.width as usize, info.height as usize), (side, side));
        assert_eq!(data.len(), side * side * 4, "RGBA");
        data
    }

    #[test]
    fn light_sprite_is_charcoal_in_every_pixel() {
        for pixel in pixels(SHEEN_LIGHT_PNG_BYTES).as_chunks::<4>().0 {
            assert_eq!(pixel[..3], [0x37, 0x37, 0x34]);
        }
    }

    /// WCAG contrast ratio; theme.rs keeps its own copy private.
    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let luminance = |c: Rgba| {
            let lin = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn muted_text_stays_readable_under_the_light_highlight() {
        let mut theme = Theme::from_frosted(false);
        theme.light = true;
        let side = SPRITE_PX as usize;
        let data = pixels(SHEEN_LIGHT_PNG_BYTES);
        let at = (side / 2 * side + side / 2) * 4;
        let [r, g, b, a] = [0, 1, 2, 3].map(|i| f32::from(data[at + i]) / 255.0);
        for under in [theme.bg_dropdown(), theme.bg_header()] {
            let mix = |top: f32, bottom: f32| top * a + bottom * (1.0 - a);
            let lit = Rgba {
                r: mix(r, under.r),
                g: mix(g, under.g),
                b: mix(b, under.b),
                a: 1.0,
            };
            let ratio = contrast(theme.text_muted(), lit);
            assert!(ratio >= 4.5, "{ratio} on {under:?}");
        }
    }

    #[test]
    fn sprite_alpha_follows_the_falloff_without_a_square_edge() {
        check_falloff(SHEEN_PNG_BYTES, 0.038);
        check_falloff(SHEEN_LIGHT_PNG_BYTES, 0.05);
    }

    fn check_falloff(bytes: &[u8], peak: f32) {
        let data = pixels(bytes);
        let side = SPRITE_PX as usize;
        let alpha = |x: usize, y: usize| data[(y * side + x) * 4 + 3];
        let mid = side / 2;
        let near = |got: u8, want: f32| (f32::from(got) - want).abs() <= 1.0;
        assert!(near(alpha(mid, mid), peak * 255.0), "peak is {peak}");
        let at_130 = peak * 255.0 / std::f32::consts::E;
        assert!(near(alpha(mid + 130, mid), at_130), "peak / e");
        for i in 0..side {
            for (x, y) in [(i, 0), (i, side - 1), (0, i), (side - 1, i)] {
                assert!(alpha(x, y) <= 1, "edge at {x},{y}");
            }
        }
        assert_eq!(alpha(0, 0), 0);
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (x as f32 + 0.5 - mid as f32, y as f32 + 0.5 - mid as f32);
                let want = peak * 255.0 * (-(dx * dx + dy * dy) / (130.0 * 130.0)).exp();
                let want = if want < 1.0 { 0.0 } else { want };
                assert!((f32::from(alpha(x, y)) - want).abs() <= 1.0, "{x},{y}");
            }
        }
    }
}
