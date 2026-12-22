//! Which custom title-bar window controls exist per platform.
use gpui::WindowControlArea;

/// Control width and height in px (the title bar is 36 px tall).
pub const CONTROL_W: f32 = 46.0;
pub const CONTROL_H: f32 = 36.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Linux
        }
    }

    /// Windows resolves control areas to native caption buttons; elsewhere clicks are ours.
    pub fn native_hit_test(self) -> bool {
        self == Os::Windows
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub area: WindowControlArea,
    pub label: &'static str,
    pub danger: bool,
}

/// The controls drawn at the right end of the title bar; macOS keeps its native traffic lights.
pub fn controls_for(os: Os) -> Vec<Control> {
    if os == Os::MacOs {
        return Vec::new();
    }
    [
        (WindowControlArea::Min, "Minimize"),
        (WindowControlArea::Max, "Maximize"),
        (WindowControlArea::Close, "Close"),
    ]
    .map(|(area, label)| Control {
        area,
        label,
        danger: area == WindowControlArea::Close,
    })
    .to_vec()
}
