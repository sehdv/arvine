#![allow(warnings, clippy::all)]
//! Every value the settings window can set, saved and read back as a restart does. The window
//! itself is private and needs a GPU; this guards the file it writes.

use arvine::theme::{load_ui_prefs, save_ui_prefs, Appearance, GlassStyle, Theme, UiPrefs};
use arvine_mux::review::ReviewMode;

#[test]
fn keeps_every_setting_after_a_restart() {
    // The slider's steps from end to end, and the one preset between two steps.
    let mut wanted: Vec<UiPrefs> = (0..=50)
        .map(|step| step * 2)
        .chain([85])
        .map(|opacity_pct| UiPrefs {
            opacity_pct,
            ..UiPrefs::default()
        })
        .collect();
    for appearance in [Appearance::Dark, Appearance::Light, Appearance::Auto] {
        // Solid keeps the glass style it had.
        for (frosted, glass_style) in [
            (true, GlassStyle::FrostedLiquid),
            (true, GlassStyle::Liquid),
            (false, GlassStyle::FrostedLiquid),
            (false, GlassStyle::Liquid),
        ] {
            for review_mode in [ReviewMode::No, ReviewMode::Light, ReviewMode::Heavy] {
                for (auto_advance, keep_history) in
                    [(true, true), (true, false), (false, true), (false, false)]
                {
                    wanted.push(UiPrefs {
                        frosted,
                        opacity_pct: 85,
                        glass_style,
                        review_mode,
                        appearance,
                        auto_advance,
                        keep_history,
                    });
                }
            }
        }
    }
    assert_eq!(wanted.len(), 52 + 3 * 4 * 3 * 4);

    let dir = tempfile::tempdir().expect("tempdir");
    for want in wanted {
        let theme = Theme::from_prefs(want);
        save_ui_prefs(dir.path(), &theme.to_prefs()).expect("save");
        assert_eq!(load_ui_prefs(dir.path()), want, "{want:?}");
    }
}
