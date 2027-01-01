//! Pure model of the terminal right-click menu.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    Copy,
    Paste,
    SelectAll,
    ClearSelection,
    SplitRight,
    SplitDown,
    DetachPane,
    ClosePane,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuEntry {
    pub action: MenuAction,
    pub label: &'static str,
    pub enabled: bool,
    /// Draw a divider above this entry.
    pub divider: bool,
}

pub fn menu_entries(has_selection: bool) -> Vec<MenuEntry> {
    let e = |action, label, enabled, divider| MenuEntry {
        action,
        label,
        enabled,
        divider,
    };
    vec![
        e(MenuAction::Copy, "Copy", has_selection, false),
        e(MenuAction::Paste, "Paste", true, false),
        e(MenuAction::SelectAll, "Select All", true, false),
        e(
            MenuAction::ClearSelection,
            "Clear Selection",
            has_selection,
            false,
        ),
        e(MenuAction::SplitRight, "Split Right", true, true),
        e(MenuAction::SplitDown, "Split Down", true, false),
        // Always shown: the manager refuses the last pane and the GUI reports it.
        e(MenuAction::DetachPane, "Detach to new tab", true, false),
        e(MenuAction::ClosePane, "Close Pane", true, false),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(entries: &[MenuEntry], a: MenuAction) -> bool {
        entries
            .iter()
            .find(|e| e.action == a)
            .is_some_and(|e| e.enabled)
    }

    #[test]
    fn copy_and_clear_need_a_selection() {
        let none = menu_entries(false);
        assert!(!enabled(&none, MenuAction::Copy));
        assert!(!enabled(&none, MenuAction::ClearSelection));
        let some = menu_entries(true);
        assert!(enabled(&some, MenuAction::Copy));
        assert!(enabled(&some, MenuAction::ClearSelection));
    }

    #[test]
    fn everything_else_is_always_enabled_and_order_is_fixed() {
        for sel in [false, true] {
            let m = menu_entries(sel);
            let order: Vec<_> = m.iter().map(|e| e.action).collect();
            assert_eq!(
                order,
                [
                    MenuAction::Copy,
                    MenuAction::Paste,
                    MenuAction::SelectAll,
                    MenuAction::ClearSelection,
                    MenuAction::SplitRight,
                    MenuAction::SplitDown,
                    MenuAction::DetachPane,
                    MenuAction::ClosePane
                ]
            );
            for a in [
                MenuAction::Paste,
                MenuAction::SelectAll,
                MenuAction::SplitRight,
                MenuAction::SplitDown,
                MenuAction::DetachPane,
                MenuAction::ClosePane,
            ] {
                assert!(enabled(&m, a));
            }
        }
    }

    #[test]
    fn labels_are_exact_and_say_tab_not_workspace() {
        for sel in [false, true] {
            let labels: Vec<_> = menu_entries(sel).iter().map(|e| e.label).collect();
            assert_eq!(
                labels,
                [
                    "Copy",
                    "Paste",
                    "Select All",
                    "Clear Selection",
                    "Split Right",
                    "Split Down",
                    "Detach to new tab",
                    "Close Pane"
                ]
            );
            assert!(labels
                .iter()
                .all(|l| !l.to_lowercase().contains("workspace")));
        }
    }

    #[test]
    fn pane_actions_are_separated_from_text_actions() {
        let m = menu_entries(true);
        assert_eq!(m.iter().filter(|e| e.divider).count(), 1);
        assert!(m
            .iter()
            .find(|e| e.action == MenuAction::SplitRight)
            .is_some_and(|e| e.divider));
    }
}
