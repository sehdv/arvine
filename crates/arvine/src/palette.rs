use arvine_mux::workspace::{PaneId, Workspace, WorkspaceId};

/// Maximum number of matches rendered and selectable via keyboard in the Command Palette.
pub const MAX_VISIBLE_PALETTE_ITEMS: usize = 12;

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteEntry {
    pub title: String,
    pub subtitle: String,
    pub shortcut: Option<&'static str>,
    pub action: PaletteAction,
}

/// Build the full Command Palette catalog including static actions and live
/// workspace/pane jump targets.
pub fn build_palette_entries(workspaces: &[Workspace]) -> Vec<PaletteEntry> {
    let mut items = vec![
        PaletteEntry {
            title: "New Workspace".into(),
            subtitle: "Create a fresh workspace in current directory".into(),
            shortcut: Some("Ctrl+Shift+N"),
            action: PaletteAction::NewWorkspace,
        },
        PaletteEntry {
            title: "New Isolated Git Worktree".into(),
            subtitle: "Allocate sibling git worktree branch + workspace".into(),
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
            title: "Toggle Workspace Barn".into(),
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
            subtitle: "Review held commits and merges side by side".into(),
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
            subtitle: "Type simultaneously into every pane in the active workspace".into(),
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
            subtitle: "Hide sidebar and drawers for full-bleed glass".into(),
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
            subtitle: "Close active pane (or workspace if last pane)".into(),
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
            title: format!("Switch Workspace: {}", ws.name),
            subtitle: format!("ws {} · {branch} · {} pane(s)", ws.id, ws.panes.len()),
            shortcut: None,
            action: PaletteAction::FocusWorkspace(ws.id),
        });
        for pane in ws.panes.values() {
            items.push(PaletteEntry {
                title: format!("Focus Pane {}: {}", pane.id, pane.title),
                subtitle: format!("workspace {} ({})", ws.id, ws.name),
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

/// Filter and rank `entries` by fuzzy match against `title` and `subtitle`.
pub fn filter_palette<'a>(entries: &'a [PaletteEntry], query: &str) -> Vec<&'a PaletteEntry> {
    if query.trim().is_empty() {
        return entries.iter().collect();
    }
    let mut scored: Vec<(i32, usize, &'a PaletteEntry)> = entries
        .iter()
        .enumerate()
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
    scored.into_iter().map(|(_, _, e)| e).collect()
}
