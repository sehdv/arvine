use std::path::PathBuf;

use arvine_mux::workspace::{PaneId, Workspace, WorkspaceId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    NewWorkspace,
    NewWorktree,
    SplitRight,
    SplitDown,
    ClosePane,
    ToggleBarn,
    ToggleDiff,
    CodePeek,
    ToggleGlass,
    ToggleSync,
    ToggleZoom,
    ToggleZen,
    NextUnread,
    CopyBuffer,
    ScrollBottom,
    FocusWorkspace(WorkspaceId),
    FocusPane(WorkspaceId, PaneId),
    /// Shows a file of the repository at `root`, at `line` when one is given.
    OpenFile {
        root: PathBuf,
        path: String,
        line: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteEntry {
    pub title: String,
    pub subtitle: String,
    pub shortcut: Option<&'static str>,
    pub action: PaletteAction,
}

/// Build the full Command Palette catalog including static actions and live
/// tab/pane jump targets.
pub fn build_palette_entries(workspaces: &[Workspace]) -> Vec<PaletteEntry> {
    let mut items = vec![
        PaletteEntry {
            title: "New Tab".into(),
            subtitle: "Create a fresh tab in current directory".into(),
            shortcut: Some("Ctrl+Shift+N"),
            action: PaletteAction::NewWorkspace,
        },
        PaletteEntry {
            title: "New Isolated Git Worktree".into(),
            subtitle: "Allocate sibling git worktree branch + tab".into(),
            shortcut: None,
            action: PaletteAction::NewWorktree,
        },
        PaletteEntry {
            title: "Split Pane Right".into(),
            subtitle: "Split active pane horizontally".into(),
            shortcut: Some("Ctrl+Shift+D"),
            action: PaletteAction::SplitRight,
        },
        PaletteEntry {
            title: "Split Pane Down".into(),
            subtitle: "Split active pane vertically".into(),
            shortcut: Some("Ctrl+Shift+E"),
            action: PaletteAction::SplitDown,
        },
        PaletteEntry {
            title: "Toggle Barn".into(),
            subtitle: "Open in-memory shared scratchpad drawer".into(),
            shortcut: Some("Ctrl+Shift+B"),
            action: PaletteAction::ToggleBarn,
        },
        PaletteEntry {
            title: "Toggle Git Diff Drawer".into(),
            subtitle: "Inspect live staged & unstaged diff against HEAD".into(),
            shortcut: Some("Ctrl+Shift+G"),
            action: PaletteAction::ToggleDiff,
        },
        PaletteEntry {
            title: "Open Code Peek".into(),
            subtitle: "Read files whole, comment on lines, approve or deny commits".into(),
            shortcut: Some("Ctrl+Shift+R"),
            action: PaletteAction::CodePeek,
        },
        PaletteEntry {
            title: "Toggle Frosted Glass / Solid Mode".into(),
            subtitle: "Switch between translucent Acrylic/Mica glass and solid black".into(),
            shortcut: Some("Ctrl+Shift+T"),
            action: PaletteAction::ToggleGlass,
        },
        PaletteEntry {
            title: "Toggle Broadcast Sync Input".into(),
            subtitle: "Type simultaneously into every pane in the active tab".into(),
            shortcut: Some("Ctrl+Shift+S"),
            action: PaletteAction::ToggleSync,
        },
        PaletteEntry {
            title: "Toggle Pane Zoom".into(),
            subtitle: "Expand active pane to 100% canvas without losing splits".into(),
            shortcut: Some("Ctrl+Space M"),
            action: PaletteAction::ToggleZoom,
        },
        PaletteEntry {
            title: "Toggle Zen Focus Mode".into(),
            subtitle: "Hide drawers for full-bleed glass".into(),
            shortcut: Some("Ctrl+Shift+Z"),
            action: PaletteAction::ToggleZen,
        },
        PaletteEntry {
            title: "Jump to Next Unread Pane".into(),
            subtitle: "Focus next pane with unread notification".into(),
            shortcut: Some("Ctrl+Space I"),
            action: PaletteAction::NextUnread,
        },
        PaletteEntry {
            title: "Copy Active Terminal Buffer".into(),
            subtitle: "Copy visible terminal text to clipboard".into(),
            shortcut: Some("Ctrl+Shift+C"),
            action: PaletteAction::CopyBuffer,
        },
        PaletteEntry {
            title: "Jump Terminal to Bottom".into(),
            subtitle: "Exit scrollback history and return to live output".into(),
            shortcut: None,
            action: PaletteAction::ScrollBottom,
        },
        PaletteEntry {
            title: "Close Active Pane".into(),
            subtitle: "Close active pane (or tab if last pane)".into(),
            shortcut: Some("Ctrl+Shift+W"),
            action: PaletteAction::ClosePane,
        },
    ];

    for ws in workspaces {
        let branch = ws
            .git
            .as_ref()
            .and_then(|g| g.branch.as_deref())
            .or(ws.worktree_branch.as_deref())
            .unwrap_or("local");
        items.push(PaletteEntry {
            title: format!("Switch Tab: {}", ws.name),
            subtitle: format!("tab {} · {branch} · {} pane(s)", ws.id, ws.panes.len()),
            shortcut: None,
            action: PaletteAction::FocusWorkspace(ws.id),
        });
        for pane in ws.panes.values() {
            items.push(PaletteEntry {
                title: format!("Focus Pane {}: {}", pane.id, pane.title),
                subtitle: format!("tab {} ({})", ws.id, ws.name),
                shortcut: None,
                action: PaletteAction::FocusPane(ws.id, pane.id),
            });
        }
    }
    items
}

/// Case-insensitive subsequence fuzzy scorer (higher is better).
pub fn fuzzy_score(haystack: &str, query: &str) -> Option<i32> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let h = haystack.to_ascii_lowercase();
    if h == q {
        return Some(10_000);
    }
    if h.starts_with(&q) {
        return Some(5_000 - (h.len() as i32));
    }
    if let Some(pos) = h.find(&q) {
        return Some(2_500 - (pos as i32) * 4);
    }

    let mut score = 0i32;
    let mut prev_match: Option<usize> = None;
    let mut h_chars = h.char_indices().peekable();
    let h_bytes = h.as_bytes();

    for qch in q.chars() {
        let mut found = None;
        for (idx, ch) in h_chars.by_ref() {
            if ch == qch {
                found = Some(idx);
                break;
            }
        }
        let idx = found?;
        score += 20;
        if let Some(prev) = prev_match {
            if idx == prev + 1 {
                score += 15;
            }
        }
        if idx == 0 || matches!(h_bytes[idx - 1], b' ' | b'-' | b'_' | b':' | b'/') {
            score += 25;
        }
        prev_match = Some(idx);
    }
    Some(score - (h.len() as i32))
}

/// Filter and rank `entries` by fuzzy match against `title` and `subtitle`. Files are searched
/// before they get here: they keep their order, after everything else.
pub fn filter_palette<'a>(entries: &'a [PaletteEntry], query: &str) -> Vec<&'a PaletteEntry> {
    if query.trim().is_empty() {
        return entries.iter().collect();
    }
    let is_file = |entry: &PaletteEntry| matches!(entry.action, PaletteAction::OpenFile { .. });
    let mut scored: Vec<(i32, usize, &'a PaletteEntry)> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| !is_file(entry))
        .filter_map(|(idx, entry)| {
            let title_score = fuzzy_score(&entry.title, query).map(|s| s + 500);
            let sub_score = fuzzy_score(&entry.subtitle, query);
            let best = match (title_score, sub_score) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            }?;
            Some((best, idx, entry))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let files = entries.iter().filter(|entry| is_file(entry));
    scored.into_iter().map(|(_, _, e)| e).chain(files).collect()
}

#[cfg(test)]
mod tests {
    use super::{build_palette_entries, filter_palette};
    use arvine_mux::workspace::{SplitAxis, WorkspaceManager};

    const COMMANDS: [(&str, &str); 15] = [
        ("New Tab", "Create a fresh tab in current directory"),
        (
            "New Isolated Git Worktree",
            "Allocate sibling git worktree branch + tab",
        ),
        ("Split Pane Right", "Split active pane horizontally"),
        ("Split Pane Down", "Split active pane vertically"),
        ("Toggle Barn", "Open in-memory shared scratchpad drawer"),
        (
            "Toggle Git Diff Drawer",
            "Inspect live staged & unstaged diff against HEAD",
        ),
        (
            "Open Code Peek",
            "Read files whole, comment on lines, approve or deny commits",
        ),
        (
            "Toggle Frosted Glass / Solid Mode",
            "Switch between translucent Acrylic/Mica glass and solid black",
        ),
        (
            "Toggle Broadcast Sync Input",
            "Type simultaneously into every pane in the active tab",
        ),
        (
            "Toggle Pane Zoom",
            "Expand active pane to 100% canvas without losing splits",
        ),
        ("Toggle Zen Focus Mode", "Hide drawers for full-bleed glass"),
        (
            "Jump to Next Unread Pane",
            "Focus next pane with unread notification",
        ),
        (
            "Copy Active Terminal Buffer",
            "Copy visible terminal text to clipboard",
        ),
        (
            "Jump Terminal to Bottom",
            "Exit scrollback history and return to live output",
        ),
        (
            "Close Active Pane",
            "Close active pane (or tab if last pane)",
        ),
    ];

    #[test]
    fn every_entry_says_tab_and_never_workspace() {
        let mut manager = WorkspaceManager::new();
        for tabs in 0..4 {
            let open: Vec<_> = manager.workspaces().into_iter().cloned().collect();
            let mut want: Vec<(String, String)> = COMMANDS
                .iter()
                .map(|(title, sub)| (title.to_string(), sub.to_string()))
                .collect();
            for ws in &open {
                let (id, name) = (ws.id, &ws.name);
                let branch = ws
                    .git
                    .as_ref()
                    .and_then(|g| g.branch.as_deref())
                    .or(ws.worktree_branch.as_deref())
                    .unwrap_or("local");
                want.push((
                    format!("Switch Tab: {name}"),
                    format!("tab {id} · {branch} · {} pane(s)", ws.panes.len()),
                ));
                for pane in ws.panes.values() {
                    want.push((
                        format!("Focus Pane {}: {}", pane.id, pane.title),
                        format!("tab {id} ({name})"),
                    ));
                }
            }
            let entries = build_palette_entries(&open);
            let got: Vec<_> = entries
                .iter()
                .map(|e| (e.title.clone(), e.subtitle.clone()))
                .collect();
            assert_eq!(got, want, "{tabs} tabs");
            for text in got.iter().flat_map(|(title, sub)| [title, sub]) {
                let text = text.to_lowercase();
                assert!(!text.contains("workspace"), "{text}");
                assert!(
                    !text
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|w| w == "ws"),
                    "{text}"
                );
            }
            assert!(filter_palette(&entries, "workspace").is_empty());

            let (id, pane) = manager.create_workspace(format!("n{tabs}"), std::env::temp_dir());
            manager
                .split_pane(id, pane, SplitAxis::Horizontal)
                .expect("split");
        }
    }
}
