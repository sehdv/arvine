use std::path::Path;

use arvine_mux::workspace::{clean_workspace_name, PaneId, Workspace, WorkspaceId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    NewPane,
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
/// pane jump targets.
pub fn build_palette_entries(workspaces: &[Workspace]) -> Vec<PaletteEntry> {
    let mut items = vec![
        PaletteEntry {
            title: "New Pane".into(),
            subtitle: "Open a pane in the focused pane's folder".into(),
            shortcut: Some("Ctrl+Shift+N"),
            action: PaletteAction::NewPane,
        },
        PaletteEntry {
            title: "New Isolated Git Worktree".into(),
            subtitle: "Open a pane on a new git worktree branch".into(),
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
            subtitle: "Show or hide the shared notes".into(),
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
            subtitle: "Type into every pane of this split at once".into(),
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
            subtitle: "Close the focused pane".into(),
            shortcut: Some("Ctrl+Shift+W"),
            action: PaletteAction::ClosePane,
        },
    ];

    for ws in workspaces {
        for pane in ws.panes.values() {
            // The git facts are those of the holder's folder: a pane elsewhere has none.
            let branch = ws
                .git
                .as_ref()
                .map_or(ws.worktree_branch.as_deref(), |g| g.branch.as_deref());
            let branch = branch.filter(|_| pane.cwd == ws.cwd);
            items.push(PaletteEntry {
                title: format!("Focus Pane {}: {}", pane.id, pane.label()),
                subtitle: pane_subtitle(ws, &pane.cwd, branch),
                shortcut: None,
                action: PaletteAction::FocusPane(ws.id, pane.id),
            });
        }
    }
    items
}

/// Name the branch of every pane whose folder `branch_of` knows; a known folder without
/// one (detached) names none, an unknown folder keeps its subtitle.
pub fn name_branches(
    mut entries: Vec<PaletteEntry>,
    workspaces: &[Workspace],
    branch_of: impl Fn(&Path) -> Option<Option<String>>,
) -> Vec<PaletteEntry> {
    for entry in &mut entries {
        let PaletteAction::FocusPane(ws_id, pane_id) = entry.action else {
            continue;
        };
        let Some(ws) = workspaces.iter().find(|ws| ws.id == ws_id) else {
            continue;
        };
        let Some(pane) = ws.panes.get(&pane_id) else {
            continue;
        };
        if let Some(branch) = branch_of(&pane.cwd) {
            entry.subtitle = pane_subtitle(ws, &pane.cwd, branch.as_deref());
        }
    }
    entries
}

/// "folder · branch · other name" of a pane in `cwd`, held by `ws`.
fn pane_subtitle(ws: &Workspace, cwd: &Path, branch: Option<&str>) -> String {
    let folder = cwd.file_name().unwrap_or(cwd.as_os_str());
    let folder = folder.to_string_lossy();
    let mut subtitle = folder.to_string();
    if let Some(branch) = branch {
        subtitle = format!("{subtitle} · {branch}");
    }
    // A name the folder does not show, such as one set from the command line.
    // "workspace" is the stand-in for a missing name.
    if ws.name != "workspace" && clean_workspace_name(&folder).as_ref() != Some(&ws.name) {
        subtitle = format!("{subtitle} · {}", ws.name);
    }
    subtitle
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
