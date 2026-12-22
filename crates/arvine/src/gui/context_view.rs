//! Context page: the instruction, memory, skill, rule, hook and MCP files an agent loads.
//! Only names and paths are shown; file contents are never read here.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use arvine_mux::agent_context::{ContextEntry, ContextKind, ContextScope};
use gpui::{div, prelude::*, px, App, MouseButton, SharedString, Window};

use super::tooltips::tip;
use crate::opener::open_in_ide;
use crate::theme::{warm_orange, EditorChoice, Radius, Space, Theme};

const SCOPES: [(ContextScope, &str); 2] = [
    (ContextScope::Project, "Project"),
    (ContextScope::Global, "Global"),
];

const KINDS: [(ContextKind, &str); 6] = [
    (ContextKind::Instruction, "Instructions"),
    (ContextKind::Memory, "Memory"),
    (ContextKind::Skill, "Skills"),
    (ContextKind::Rule, "Rules"),
    (ContextKind::Hook, "Hooks"),
    (ContextKind::McpServer, "MCP servers"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ContextAction {
    Refresh,
    Open(PathBuf),
}

#[derive(Debug, Default)]
pub(super) struct ContextState {
    /// Workspace root the entries belong to.
    pub root: Option<PathBuf>,
    pub entries: Vec<ContextEntry>,
    pub loading: bool,
    /// Why the last open failed.
    pub error: Option<String>,
}

impl ContextState {
    /// Call before running `discover_context` for `root` in the background.
    pub fn begin(&mut self, root: PathBuf) {
        if self.root.as_ref() != Some(&root) {
            self.entries.clear();
            self.root = Some(root);
        }
        self.loading = true;
        self.error = None;
    }

    /// Takes a scan result, unless the workspace changed while it ran.
    pub fn finish(&mut self, root: &Path, entries: Vec<ContextEntry>) {
        if self.root.as_deref() == Some(root) {
            self.entries = entries;
            self.loading = false;
        }
    }
}

/// Opens an entry's file if it really lies under the workspace root or home.
/// Blocking: run it off the UI thread.
pub(super) fn open_entry(
    editor: EditorChoice,
    root: &Path,
    home: &Path,
    path: &Path,
) -> Result<(), String> {
    let (base, rel) = [root, home]
        .into_iter()
        .find_map(|base| Some((base, path.strip_prefix(base).ok()?.to_str()?)))
        .ok_or_else(|| format!("outside the workspace and home: {}", path.display()))?;
    open_in_ide(editor, base, rel, 1, 1)
}

/// Non-empty (heading, entries) groups, project scope first.
fn groups(entries: &[ContextEntry]) -> Vec<(String, Vec<&ContextEntry>)> {
    let mut out = Vec::new();
    for (scope, scope_label) in SCOPES {
        for (kind, kind_label) in KINDS {
            let group: Vec<_> = entries
                .iter()
                .filter(|e| e.scope == scope && e.kind == kind)
                .collect();
            if !group.is_empty() {
                out.push((format!("{scope_label} · {kind_label}"), group));
            }
        }
    }
    out
}

pub(super) fn render_context_drawer(
    t: Theme,
    state: &ContextState,
    on_action: impl Fn(&ContextAction, &mut Window, &mut App) + 'static,
) -> gpui::AnyElement {
    let on_action = Rc::new(on_action);
    let button = |id: SharedString, label: &'static str, hint: &str, action: ContextAction| {
        let on_action = Rc::clone(&on_action);
        div()
            .id(id)
            .px(px(7.))
            .py(px(2.))
            .rounded(Radius::sm())
            .text_color(t.text_secondary())
            .cursor_pointer()
            .hover(|s| s.bg(t.bg_card_active()))
            .tooltip(tip(t, hint.to_string()))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                on_action(&action, window, cx);
            })
            .child(label)
    };
    let note = |text: &'static str| div().text_color(t.text_muted()).child(text);
    let mut row = 0;

    div()
        .id("context-scroll")
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .p(Space::md())
        .flex()
        .flex_col()
        .gap(Space::sm())
        .text_xs()
        .child(
            div()
                .pb(Space::xs())
                .border_b_1()
                .border_color(t.border())
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .text_color(t.text_primary())
                        .child("Agent Context"),
                )
                .child(button(
                    "ctx-refresh".into(),
                    "Refresh",
                    "Scan again",
                    ContextAction::Refresh,
                )),
        )
        .when_some(state.error.as_ref(), |el, error| {
            el.child(div().text_color(warm_orange(0xff)).child(error.clone()))
        })
        .when(state.loading, |el| el.child(note("Scanning...")))
        .when(!state.loading && state.entries.is_empty(), |el| {
            el.child(note("No agent context found for this workspace."))
        })
        .children(groups(&state.entries).into_iter().map(|(heading, group)| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_color(t.text_muted()).child(heading))
                .children(group.into_iter().map(|entry| {
                    row += 1;
                    div()
                        .p(Space::sm())
                        .rounded(Radius::md())
                        .bg(t.bg_card())
                        .border_1()
                        .border_color(t.border())
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(Space::xs())
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(div().text_color(t.text_primary()).child(entry.name.clone()))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(t.text_muted())
                                        .child(entry.path.display().to_string()),
                                ),
                        )
                        .child(button(
                            format!("ctx-open-{row}").into(),
                            "↗",
                            "Open in editor",
                            ContextAction::Open(entry.path.clone()),
                        ))
                }))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: ContextKind, scope: ContextScope, name: &str) -> ContextEntry {
        ContextEntry {
            kind,
            scope,
            name: name.to_string(),
            path: PathBuf::from(name),
        }
    }

    #[test]
    fn groups_by_scope_then_kind_and_skips_empty_ones() {
        let entries = [
            entry(ContextKind::Skill, ContextScope::Global, "g"),
            entry(ContextKind::McpServer, ContextScope::Project, "m"),
            entry(ContextKind::Instruction, ContextScope::Project, "a"),
            entry(ContextKind::Instruction, ContextScope::Project, "b"),
        ];
        let got: Vec<(String, Vec<&str>)> = groups(&entries)
            .into_iter()
            .map(|(h, g)| (h, g.iter().map(|e| e.name.as_str()).collect()))
            .collect();
        assert_eq!(
            got,
            [
                ("Project · Instructions".to_string(), vec!["a", "b"]),
                ("Project · MCP servers".to_string(), vec!["m"]),
                ("Global · Skills".to_string(), vec!["g"]),
            ]
        );
    }

    #[test]
    fn stale_scan_results_are_dropped() {
        let found = vec![entry(ContextKind::Rule, ContextScope::Project, "r")];
        let mut state = ContextState::default();
        state.begin(PathBuf::from("one"));
        state.begin(PathBuf::from("two"));
        state.finish(Path::new("one"), found.clone());
        assert!(state.loading && state.entries.is_empty());
        state.finish(Path::new("two"), found.clone());
        assert!(!state.loading);
        // A rescan of the same workspace keeps the list on screen.
        state.begin(PathBuf::from("two"));
        assert_eq!(state.entries, found);
        state.begin(PathBuf::from("three"));
        assert!(state.entries.is_empty());
    }

    #[test]
    fn open_entry_refuses_paths_outside_root_and_home() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (root, home) = (tmp.path().join("ws"), tmp.path().join("home"));
        std::fs::create_dir_all(&root).expect("ws");
        std::fs::create_dir_all(&home).expect("home");
        let outside = tmp.path().join("secret");
        std::fs::write(&outside, "x").expect("write");
        let open = |path: &Path| open_entry(EditorChoice::Zed, &root, &home, path);

        assert!(open(&outside).is_err_and(|e| e.starts_with("outside")));
        for path in [root.join("../secret"), home.join("missing"), root.clone()] {
            assert!(open(&path).is_err_and(|e| e.starts_with("not a file")));
        }
    }
}
