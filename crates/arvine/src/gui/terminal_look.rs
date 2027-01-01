//! The terminal's font and text size on screen: the two settings controls and the pane body.

use std::cell::OnceCell;
use std::path::Path;

use gpui::{prelude::*, px, Context, MouseButton};

use super::settings_overlay::{segment, segmented};
use super::terminal_element::Grids;
use crate::gui::ArvineView;
use crate::terminal_font::{choices, TerminalFont, TerminalLook, TerminalSize};

/// The saved look and, once something needed them, the installed font names.
pub(super) struct TerminalSettings {
    look: TerminalLook,
    installed: OnceCell<Vec<String>>,
}

impl TerminalSettings {
    pub(super) fn load(home: &Path, list: impl FnOnce() -> Vec<String>) -> Self {
        Self::load_from(TerminalLook::load(home), list)
    }

    /// Listing the fonts is not free, and Consolas needs no list.
    fn load_from(look: TerminalLook, list: impl FnOnce() -> Vec<String>) -> Self {
        let installed = OnceCell::new();
        if look.font != TerminalFont::Consolas {
            installed.get_or_init(list);
        }
        Self { look, installed }
    }

    fn installed(&self, list: impl FnOnce() -> Vec<String>) -> &[String] {
        self.installed.get_or_init(list)
    }

    fn family(&self) -> &'static str {
        self.look
            .family(self.installed.get().map_or(&[], Vec::as_slice))
    }

    /// PTY sizes follow any painted grid, also one of a pane that is off screen or closed and
    /// will not be painted again: forget every grid when the pane text changes.
    fn change(&mut self, look: TerminalLook, painted: &Grids) {
        let before = (self.family(), self.look.size);
        self.look = look;
        if (self.family(), look.size) != before {
            painted.borrow_mut().clear();
        }
    }

    /// Gives a pane body the terminal's family and size.
    pub(super) fn dress<E: Styled>(&self, body: E) -> E {
        body.font_family(self.family())
            .text_size(px(self.look.size.px()))
    }
}

/// One segment: what it says, whether it is on, and the look a click gives.
struct Choice {
    label: &'static str,
    active: bool,
    look: TerminalLook,
}

fn font_choices(look: TerminalLook, installed: &[String]) -> Vec<Choice> {
    let shown = look.family(installed);
    choices(installed)
        .into_iter()
        .map(|font| Choice {
            label: font.family(),
            active: font.family() == shown,
            look: TerminalLook { font, ..look },
        })
        .collect()
}

fn size_choices(look: TerminalLook) -> Vec<Choice> {
    TerminalSize::ALL
        .into_iter()
        .map(|size| Choice {
            label: size.label(),
            active: size == look.size,
            look: TerminalLook { size, ..look },
        })
        .collect()
}

impl ArvineView {
    fn set_terminal_look(&mut self, look: TerminalLook, cx: &mut Context<Self>) {
        self.terminal_settings.change(look, &self.mouse.bounds);
        let _ = look.save(&self.home);
        cx.notify();
    }

    pub(super) fn terminal_font_control(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let settings = &self.terminal_settings;
        let installed = settings.installed(|| cx.text_system().all_font_names());
        self.look_control(font_choices(settings.look, installed), cx)
    }

    pub(super) fn terminal_size_control(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.look_control(size_choices(self.terminal_settings.look), cx)
    }

    fn look_control(&self, choices: Vec<Choice>, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let segments = choices.into_iter().map(|choice| {
            let look = choice.look;
            segment(t, choice.label, choice.label, choice.active).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| this.set_terminal_look(look, cx)),
            )
        });
        segmented(t, segments).into_any_element()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/selfcheck_terminal_look.rs"]
mod selfcheck;

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{div, rems, AbsoluteLength};
    use std::cell::Cell;

    use super::super::settings_rows::{rows, visible, Control, Page};

    /// Every subset of the fonts, with a lookalike name that must count for nothing.
    fn subsets() -> Vec<(Vec<TerminalFont>, Vec<String>)> {
        (0..1 << TerminalFont::ALL.len())
            .map(|mask: u32| {
                let there: Vec<_> = TerminalFont::ALL
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .map(|(_, font)| font)
                    .collect();
                let mut names = vec!["Fira Code Retina".to_string(), "Cascadia".to_string()];
                names.extend(there.iter().map(|f| f.family().to_uppercase()));
                (there, names)
            })
            .collect()
    }

    fn looks() -> impl Iterator<Item = TerminalLook> {
        TerminalFont::ALL.into_iter().flat_map(|font| {
            TerminalSize::ALL
                .into_iter()
                .map(move |size| TerminalLook { font, size })
        })
    }

    #[test]
    fn only_installed_fonts_are_offered_and_one_choice_is_active() {
        for (there, names) in subsets() {
            let want: Vec<_> = TerminalFont::ALL
                .into_iter()
                .filter(|f| *f == TerminalFont::Consolas || there.contains(f))
                .collect();
            for look in looks() {
                let fonts = font_choices(look, &names);
                let shown = if there.contains(&look.font) {
                    look.font
                } else {
                    TerminalFont::Consolas
                };
                let got: Vec<_> = fonts.iter().map(|c| (c.label, c.active)).collect();
                let expect: Vec<_> = want.iter().map(|f| (f.family(), *f == shown)).collect();
                assert_eq!(got, expect, "{look:?} with {there:?}");
                // A pick changes the font alone.
                for (choice, font) in fonts.iter().zip(&want) {
                    assert_eq!(
                        choice.look,
                        TerminalLook {
                            font: *font,
                            ..look
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn every_size_is_offered_and_a_pick_keeps_the_font() {
        for look in looks() {
            let sizes = size_choices(look);
            assert_eq!(sizes.len(), TerminalSize::ALL.len());
            for (choice, size) in sizes.iter().zip(TerminalSize::ALL) {
                assert_eq!(
                    (choice.label, choice.active),
                    (size.label(), size == look.size)
                );
                // Also while the saved font is not installed.
                assert_eq!(choice.look, TerminalLook { size, ..look });
            }
        }
    }

    #[test]
    fn a_pane_gets_the_family_and_size_of_the_look() {
        for (_, names) in subsets() {
            for look in looks() {
                let settings = TerminalSettings::load_from(look, || names.clone());
                let mut pane = settings.dress(div());
                let text = &Styled::style(&mut pane).text;
                assert_eq!(text.font_family.as_deref(), Some(look.family(&names)));
                let size: AbsoluteLength = px(look.size.px()).into();
                assert_eq!(text.font_size, Some(size), "{look:?}");
            }
        }
    }

    #[test]
    fn an_untouched_setup_looks_as_before() {
        let settings = TerminalSettings::load_from(TerminalLook::default(), Vec::new);
        assert_eq!(settings.family(), "Consolas");
        assert_eq!(px(settings.look.size.px()), rems(0.75).to_pixels(px(16.)));
    }

    #[test]
    fn fonts_are_listed_at_start_only_for_another_font_and_then_kept() {
        for look in looks() {
            let asked = Cell::new(0);
            let list = || {
                asked.set(asked.get() + 1);
                vec![look.font.family().to_string()]
            };
            let settings = TerminalSettings::load_from(look, list);
            let at_start = usize::from(look.font != TerminalFont::Consolas);
            assert_eq!(asked.get(), at_start, "{look:?}");
            // A pane never asks.
            assert_eq!(settings.family(), look.font.family());
            settings.dress(div());
            assert_eq!(asked.get(), at_start);
            // The settings window does, once in all.
            for _ in 0..3 {
                settings.installed(list);
            }
            assert_eq!(asked.get(), 1, "{look:?}");
        }
    }

    #[test]
    fn the_saved_look_is_loaded_and_ui_json_is_not_written() {
        let home = tempfile::tempdir().expect("temp dir");
        for look in looks() {
            look.save(home.path()).expect("save");
            let names = || vec![look.font.family().to_string()];
            assert_eq!(TerminalSettings::load(home.path(), names).look, look);
        }
        assert!(!home.path().join("ui.json").exists());
    }

    #[test]
    fn a_search_for_font_finds_the_two_rows_from_every_page() {
        let all = rows();
        for query in ["font", "FONT", "  Font "] {
            for page in Page::ALL {
                let got: Vec<_> = visible(&all, page, query)
                    .iter()
                    .map(|r| (r.page, r.control.clone()))
                    .collect();
                assert_eq!(
                    got,
                    [
                        (Page::Appearance, Control::TerminalFont),
                        (Page::Appearance, Control::TerminalSize),
                    ],
                    "{query:?} on {page:?}"
                );
            }
        }
    }
}
