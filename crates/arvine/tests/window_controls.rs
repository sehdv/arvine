use arvine::window_controls::{controls_for, Os, CONTROL_H, CONTROL_W};
use gpui::WindowControlArea;

#[test]
fn windows_has_min_max_close_in_order() {
    let c = controls_for(Os::Windows);
    let areas: Vec<_> = c.iter().map(|c| c.area).collect();
    assert_eq!(
        areas,
        [
            WindowControlArea::Min,
            WindowControlArea::Max,
            WindowControlArea::Close
        ]
    );
    let labels: Vec<_> = c.iter().map(|c| c.label).collect();
    assert_eq!(labels, ["Minimize", "Maximize", "Close"]);
}

#[test]
fn linux_matches_windows_and_macos_draws_none() {
    assert_eq!(controls_for(Os::Linux), controls_for(Os::Windows));
    assert!(controls_for(Os::MacOs).is_empty());
}

#[test]
fn only_close_is_destructive_and_size_is_titlebar_sized() {
    for c in controls_for(Os::Windows) {
        assert_eq!(c.area == WindowControlArea::Close, c.danger);
    }
    assert_eq!((CONTROL_W, CONTROL_H), (46.0, 36.0));
}

#[test]
fn only_windows_gets_native_hit_testing() {
    assert!(Os::Windows.native_hit_test());
    assert!(!Os::Linux.native_hit_test());
    assert!(!Os::MacOs.native_hit_test());
}
