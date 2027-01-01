//! The pages and rows of the settings window, and the search over them.

use super::icons;
use crate::shortcuts::{leader_long_label, long_label};
use crate::terminal_input::AppShortcut;

/// A page in the settings window's side list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Appearance,
    Review,
    EditHistory,
    Keyboard,
}

impl Page {
    pub const ALL: [Page; 4] = [
        Page::Appearance,
        Page::Review,
        Page::EditHistory,
        Page::Keyboard,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Appearance => "Appearance",
            Page::Review => "Review",
            Page::EditHistory => "Edit history",
            Page::Keyboard => "Keyboard",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::Appearance => icons::GLASS,
            Page::Review => icons::CHECK,
            Page::EditHistory => icons::FILE_TEXT,
            Page::Keyboard => icons::SETTINGS,
        }
    }
}

/// What a row draws beside its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Control {
    Theme,
    Surface,
    Opacity,
    TerminalFont,
    TerminalSize,
    ReviewMode,
    AutoAdvance,
    KeepHistory,
    Keys(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub page: Page,
    pub title: &'static str,
    pub detail: &'static str,
    pub control: Control,
}

/// Every settings row, in the order it is shown.
pub fn rows() -> Vec<Row> {
    use AppShortcut as S;
    use Page::{Appearance, EditHistory, Keyboard, Review};

    let row = |page, title, detail, control| Row {
        page,
        title,
        detail,
        control,
    };
    let keys = |title, label: String| row(Keyboard, title, "", Control::Keys(label));
    // The tables in `shortcuts` hold every action asked for here; a test checks the labels.
    let chord = |title, s| keys(title, long_label(s).unwrap_or_default());
    let leader = |s| leader_long_label(s).unwrap_or_default();
    let resize = format!(
        "{} / {}",
        leader(S::ResizeShrink),
        leader(S::ResizeGrow).trim_start_matches("Ctrl+Space ")
    );

    vec![
        row(
            Appearance,
            "Theme",
            "Auto follows the system.",
            Control::Theme,
        ),
        row(
            Appearance,
            "Surface",
            "Frosted and Liquid let the desktop show through.",
            Control::Surface,
        ),
        row(
            Appearance,
            "Opacity",
            "How solid glass surfaces are. Text stays readable at every value.",
            Control::Opacity,
        ),
        row(
            Appearance,
            "Terminal font",
            "Only installed fonts are offered.",
            Control::TerminalFont,
        ),
        row(
            Appearance,
            "Terminal text size",
            "How large the terminal font is.",
            Control::TerminalSize,
        ),
        row(
            Review,
            "Commit and merge review",
            "Hold agent commits and merges until each file is approved.",
            Control::ReviewMode,
        ),
        row(
            Review,
            "Open the next file automatically",
            "After accept or reject, move to the next pending file.",
            Control::AutoAdvance,
        ),
        row(
            EditHistory,
            "Keep history",
            "Archive the review log when a session is cleared.",
            Control::KeepHistory,
        ),
        chord("New tab", S::NewWorkspace),
        chord("Reopen closed tab", S::ReopenTab),
        keys(
            "Next or previous tab",
            format!(
                "{} / {}",
                long_label(S::NextTab).unwrap_or_default(),
                long_label(S::PreviousTab).unwrap_or_default()
            ),
        ),
        chord("Split right", S::SplitRight),
        chord("Split down", S::SplitDown),
        chord("Close pane", S::ClosePane),
        chord("Command palette", S::TogglePalette),
        chord("Code Peek", S::CodePeek),
        chord("Git diff", S::ToggleDiff),
        chord("Barn", S::ToggleBarn),
        chord("Broadcast sync input", S::ToggleSync),
        chord("Zen focus mode", S::ToggleZen),
        chord("Frosted glass", S::ToggleFrost),
        chord("Find in terminal", S::Find),
        keys(
            "Previous or next prompt",
            format!(
                "{} / {}",
                long_label(S::PreviousPrompt).unwrap_or_default(),
                long_label(S::NextPrompt).unwrap_or_default()
            ),
        ),
        keys("Zoom pane", leader(S::ToggleZoom)),
        keys("Next unread pane", leader(S::NextUnread)),
        keys("Shrink or grow pane", resize),
        keys("Accept file in Code Peek", "Ctrl+Enter".into()),
        keys("Reject file in Code Peek", "Ctrl+Backspace".into()),
    ]
}

/// The rows to show: the page's own, or with a search every matching row of every page.
pub fn visible<'a>(rows: &'a [Row], page: Page, query: &str) -> Vec<&'a Row> {
    let query = query.trim().to_lowercase();
    rows.iter()
        .filter(|row| {
            if query.is_empty() {
                return row.page == page;
            }
            [row.title, row.detail, row.page.label()]
                .iter()
                .any(|text| text.to_lowercase().contains(&query))
        })
        .collect()
}

#[cfg(test)]
#[path = "selfcheck_settings_rows.rs"]
mod selfcheck;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::{CHORDS, LEADER};

    fn titles(page: Page, query: &str) -> Vec<&'static str> {
        visible(&rows(), page, query)
            .iter()
            .map(|r| r.title)
            .collect()
    }

    #[test]
    fn pages_have_their_labels_icons_and_rows() {
        let want = [
            ("Appearance", icons::GLASS, 5),
            ("Review", icons::CHECK, 2),
            ("Edit history", icons::FILE_TEXT, 1),
            ("Keyboard", icons::SETTINGS, 20),
        ];
        for (page, (label, icon, count)) in Page::ALL.into_iter().zip(want) {
            assert_eq!((page.label(), page.icon()), (label, icon));
            assert_eq!(titles(page, "").len(), count, "{label}");
        }
        assert_eq!(rows().len(), 28);
    }

    #[test]
    fn rows_come_in_order_with_their_controls() {
        let all = rows();
        let got: Vec<_> = all[..8]
            .iter()
            .map(|r| (r.title, r.control.clone()))
            .collect();
        assert_eq!(
            got,
            [
                ("Theme", Control::Theme),
                ("Surface", Control::Surface),
                ("Opacity", Control::Opacity),
                ("Terminal font", Control::TerminalFont),
                ("Terminal text size", Control::TerminalSize),
                ("Commit and merge review", Control::ReviewMode),
                ("Open the next file automatically", Control::AutoAdvance),
                ("Keep history", Control::KeepHistory),
            ]
        );
    }

    #[test]
    fn keyboard_rows_show_the_real_keys() {
        let got: Vec<_> = rows()
            .into_iter()
            .filter_map(|r| match r.control {
                Control::Keys(k) => Some((r.title, k)),
                _ => None,
            })
            .collect();
        let got: Vec<_> = got.iter().map(|(t, k)| (*t, k.as_str())).collect();
        assert_eq!(
            got,
            [
                ("New tab", "Ctrl+Shift+N"),
                ("Reopen closed tab", "Ctrl+Shift+O"),
                ("Next or previous tab", "Ctrl+Tab / Ctrl+Shift+Tab"),
                ("Split right", "Ctrl+Shift+D"),
                ("Split down", "Ctrl+Shift+E"),
                ("Close pane", "Ctrl+Shift+W"),
                ("Command palette", "Ctrl+Shift+P"),
                ("Code Peek", "Ctrl+Shift+R"),
                ("Git diff", "Ctrl+Shift+G"),
                ("Barn", "Ctrl+Shift+B"),
                ("Broadcast sync input", "Ctrl+Shift+S"),
                ("Zen focus mode", "Ctrl+Shift+Z"),
                ("Frosted glass", "Ctrl+Shift+T"),
                ("Find in terminal", "Ctrl+Shift+F"),
                ("Previous or next prompt", "Ctrl+Shift+Up / Ctrl+Shift+Down"),
                ("Zoom pane", "Ctrl+Space M"),
                ("Next unread pane", "Ctrl+Space I"),
                ("Shrink or grow pane", "Ctrl+Space H / L"),
                ("Accept file in Code Peek", "Ctrl+Enter"),
                ("Reject file in Code Peek", "Ctrl+Backspace"),
            ]
        );
    }

    /// Copy and paste are left out: the prototype does not list them.
    #[test]
    fn every_listed_shortcut_has_a_keyboard_row() {
        let text = format!("{:?}", rows());
        let unlisted = [AppShortcut::CopyBuffer, AppShortcut::PasteClipboard];
        for (s, _) in CHORDS.into_iter().filter(|(s, _)| !unlisted.contains(s)) {
            assert!(text.contains(&long_label(s).unwrap()), "{s:?}");
        }
        for (s, k) in LEADER.into_iter().filter(|(s, _)| !unlisted.contains(s)) {
            let k = k.to_ascii_uppercase();
            let shown =
                text.contains(&leader_long_label(s).unwrap()) || text.contains(&format!("/ {k}"));
            assert!(shown, "{s:?}");
        }
    }

    #[test]
    fn search_covers_title_detail_and_page_in_any_case() {
        let table: [(&str, &[&str]); 8] = [
            ("opacity", &["Opacity"]),
            ("  OPACITY  ", &["Opacity"]),
            ("desktop show", &["Surface"]),
            ("edit HISTORY", &["Keep history"]),
            (
                "review",
                &[
                    "Commit and merge review",
                    "Open the next file automatically",
                    "Keep history",
                ],
            ),
            ("split", &["Split right", "Split down"]),
            (
                "in code peek",
                &["Accept file in Code Peek", "Reject file in Code Peek"],
            ),
            ("zzzz", &[]),
        ];
        for (query, want) in table {
            // The page shown when the search starts must not matter.
            for page in Page::ALL {
                assert_eq!(titles(page, query), want, "{query:?} on {page:?}");
            }
        }
        assert_eq!(titles(Page::Review, "keyboard").len(), 20);
    }

    #[test]
    fn no_text_of_any_row_says_workspace() {
        for r in rows() {
            let keys = match &r.control {
                Control::Keys(k) => k.as_str(),
                _ => "",
            };
            for text in [r.title, r.detail, r.page.label(), keys] {
                assert!(!text.to_lowercase().contains("workspace"), "{text}");
            }
        }
        for page in Page::ALL {
            assert!(titles(page, "WorkSpace").is_empty(), "{page:?}");
            let tabs = ["New tab", "Reopen closed tab", "Next or previous tab"];
            assert_eq!(titles(page, "tab"), tabs, "{page:?}");
            assert_eq!(titles(page, "new tab"), ["New tab"], "{page:?}");
            assert_eq!(titles(page, "barn"), ["Barn"], "{page:?}");
        }
    }

    #[test]
    fn a_blank_query_is_not_a_search() {
        for page in Page::ALL {
            for query in ["", "   ", "\t\n"] {
                let all = rows();
                let want: Vec<_> = all.iter().filter(|r| r.page == page).collect();
                assert_eq!(visible(&all, page, query), want, "{query:?} on {page:?}");
            }
        }
        assert!(visible(&[], Page::Review, "").is_empty());
    }
}
