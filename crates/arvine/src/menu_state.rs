//! Pure state transitions for the `@` dropdown menu and workspace cycling.

/// Events that can change whether the dropdown is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuEvent {
    TriggerClick,
    Escape,
    OutsideClick,
    ItemActivated,
}

/// Next value of `show_menu` after `event`.
pub fn menu_after(open: bool, event: MenuEvent) -> bool {
    match event {
        MenuEvent::TriggerClick => !open,
        MenuEvent::Escape | MenuEvent::OutsideClick | MenuEvent::ItemActivated => false,
    }
}

/// Escape is swallowed (not sent to the PTY) only while the menu is open.
pub fn escape_swallowed(open: bool) -> bool {
    open
}

/// Title-bar crumb split into the bold workspace name and the plain ` / branch` tail.
pub fn crumb_parts(name: &str, branch: &str) -> (String, String) {
    (name.to_string(), format!(" / {branch}"))
}

/// What Escape closes first, topmost first: the dropdown menu, then the diff drawer (rightmost),
/// then the barn drawer. None means Escape goes to the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Menu,
    Diff,
    Barn,
}

pub fn escape_layer(menu: bool, diff: bool, barn: bool) -> Option<Layer> {
    if menu {
        Some(Layer::Menu)
    } else if diff {
        Some(Layer::Diff)
    } else if barn {
        Some(Layer::Barn)
    } else {
        None
    }
}

/// Index reached from `cur` by `delta` steps, wrapping over `len`; None below 2 entries.
pub fn wrap_index(len: usize, cur: usize, delta: isize) -> Option<usize> {
    if len < 2 {
        return None;
    }
    let n = len as isize;
    Some((cur as isize + delta).rem_euclid(n) as usize)
}
