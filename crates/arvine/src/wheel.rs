/// Wheel or trackpad movement as the platform reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WheelDelta {
    /// Lines (already scaled by the OS lines-per-notch setting, 3 by default on Windows).
    Lines(f32),
    /// Exact pixels, as sent by trackpads.
    Pixels(f32),
}

const PIXELS_PER_LINE: f32 = 16.0;

/// True when a wheel step is mostly vertical, ties included: it belongs to the terminal under
/// the pointer. Any other step is left to what scrolls sideways around it.
pub fn vertical_step(delta_x: f32, delta_y: f32) -> bool {
    delta_y != 0.0 && delta_y.abs() >= delta_x.abs()
}

/// Scrollback lines to move for one wheel event. Positive scrolls up into history,
/// negative back toward live output. Full-screen apps (alternate screen) own the wheel,
/// so nothing moves.
pub fn wheel_to_lines(delta_y: WheelDelta, alt_screen: bool) -> i32 {
    if alt_screen {
        return 0;
    }
    let (raw, unit) = match delta_y {
        WheelDelta::Lines(y) => (y, 1.0),
        WheelDelta::Pixels(y) => (y, PIXELS_PER_LINE),
    };
    if !raw.is_finite() || raw == 0.0 {
        return 0;
    }
    let lines = (raw / unit).round() as i32;
    if lines == 0 {
        raw.signum() as i32
    } else {
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_notch_is_three_lines_each_way() {
        assert_eq!(wheel_to_lines(WheelDelta::Lines(3.0), false), 3);
        assert_eq!(wheel_to_lines(WheelDelta::Lines(-3.0), false), -3);
    }

    #[test]
    fn alternate_screen_gets_nothing() {
        assert_eq!(wheel_to_lines(WheelDelta::Lines(3.0), true), 0);
        assert_eq!(wheel_to_lines(WheelDelta::Pixels(80.0), true), 0);
    }

    #[test]
    fn pixels_convert_and_tiny_moves_still_step_one_line() {
        assert_eq!(wheel_to_lines(WheelDelta::Pixels(48.0), false), 3);
        assert_eq!(wheel_to_lines(WheelDelta::Pixels(-2.0), false), -1);
    }

    #[test]
    fn zero_and_non_finite_are_ignored() {
        assert_eq!(wheel_to_lines(WheelDelta::Lines(0.0), false), 0);
        assert_eq!(wheel_to_lines(WheelDelta::Pixels(f32::NAN), false), 0);
        assert_eq!(wheel_to_lines(WheelDelta::Lines(f32::INFINITY), false), 0);
    }
}
