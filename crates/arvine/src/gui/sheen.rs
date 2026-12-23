//! A soft highlight that follows the pointer over UI surfaces.

use std::sync::{Arc, LazyLock};

use gpui::{
    canvas, point, prelude::*, px, size, Bounds, Canvas, Corners, DispatchPhase, Hitbox,
    HitboxBehavior, Image, ImageFormat, MouseExitEvent, MouseMoveEvent, Pixels, Point, Window,
};

use super::icons::SHEEN_PNG_BYTES;

/// Side of the sprite in physical pixels (assets/icons/sheen.png).
const SPRITE_PX: f32 = 392.0;

static SPRITE: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::PNG,
        SHEEN_PNG_BYTES.to_vec(),
    ))
});

/// The highlight layer of a surface: add it as the first child, so content paints above it.
/// `radius` is the surface's inner corner radius (its outer radius less the border).
pub(super) fn sheen(radius: Pixels) -> Canvas<Hitbox> {
    layer(false, radius)
}

/// `sheen` for a surface that scrolls, where the layer's own bounds move with the content.
pub(super) fn scroll_sheen(radius: Pixels) -> Canvas<Hitbox> {
    layer(true, radius)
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

fn layer(scrolls: bool, radius: Pixels) -> Canvas<Hitbox> {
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
                if let Some(sprite) = SPRITE.clone().use_render_image(window, cx) {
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
    fn sprite_alpha_follows_the_falloff_without_a_square_edge() {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(SHEEN_PNG_BYTES));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().expect("header");
        let mut data = vec![0; reader.output_buffer_size().expect("size")];
        let info = reader.next_frame(&mut data).expect("pixels");
        let side = SPRITE_PX as usize;
        assert_eq!((info.width as usize, info.height as usize), (side, side));
        let alpha = |x: usize, y: usize| data[(y * side + x) * 4 + 3];
        let mid = side / 2;
        assert!((9..=10).contains(&alpha(mid, mid)), "peak is 0.038");
        assert!((3..=4).contains(&alpha(mid + 130, mid)), "peak / e");
        for i in 0..side {
            for (x, y) in [(i, 0), (i, side - 1), (0, i), (side - 1, i)] {
                assert!(alpha(x, y) <= 1, "edge at {x},{y}");
            }
        }
        assert_eq!(alpha(0, 0), 0);
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (x as f32 + 0.5 - mid as f32, y as f32 + 0.5 - mid as f32);
                let want = 0.038 * 255.0 * (-(dx * dx + dy * dy) / (130.0 * 130.0)).exp();
                let want = if want < 1.0 { 0.0 } else { want };
                assert!((f32::from(alpha(x, y)) - want).abs() <= 1.0, "{x},{y}");
            }
        }
    }
}
