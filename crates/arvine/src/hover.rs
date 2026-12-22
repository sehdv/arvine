//! Rule for focus-follows-mouse: when a pane under the pointer should become active.
use arvine_mux::workspace::PaneId;

/// True when moving the pointer over `hovered` should focus it.
/// Never while a divider is being dragged or text is being selected, and never for the pane that is already active.
pub fn should_hover_focus(
    active: PaneId,
    hovered: PaneId,
    divider_drag: bool,
    selecting: bool,
) -> bool {
    hovered != active && !divider_drag && !selecting
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_pane_focuses() {
        assert!(should_hover_focus(1, 2, false, false));
    }

    #[test]
    fn same_pane_does_not() {
        assert!(!should_hover_focus(1, 1, false, false));
    }

    #[test]
    fn divider_drag_blocks() {
        assert!(!should_hover_focus(1, 2, true, false));
    }

    #[test]
    fn selection_blocks() {
        assert!(!should_hover_focus(1, 2, false, true));
    }

    #[test]
    fn both_flags_block() {
        assert!(!should_hover_focus(1, 2, true, true));
    }
}
