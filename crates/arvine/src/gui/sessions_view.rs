//! Overview Sessions page: past agent CLI sessions, resumable in the matching worktree.
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use arvine_mux::agent_adapter::{adapter, AgentKind, AgentSession, TokenTotals};
use arvine_mux::workspace::{LaunchSpec, PaneId, SplitAxis, WorkspaceManager};
use gpui::{div, prelude::*, px, Context, MouseButton, Window};

use super::ArvineView;
use crate::theme::{warm_orange, Radius, Space, Theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SessionAction {
    Refresh,
    /// Total the tokens of `sessions[i]`.
    Totals(usize),
    Resume(usize),
}

/// View state; fill `sessions` from `discover_sessions` off the UI thread.
#[derive(Debug, Default)]
pub(super) struct SessionsState {
    pub sessions: Vec<AgentSession>,
    /// Keyed by transcript path; `None` means the log records no usage.
    pub totals: HashMap<PathBuf, Option<TokenTotals>>,
    pub loading: bool,
    pub status: Option<String>,
}

/// Where the agent CLIs keep their data (not arvine's own home).
pub(super) fn user_home() -> Option<PathBuf> {
    home_from(std::env::var_os("HOME"), std::env::var_os("USERPROFILE"))
}

fn home_from(home: Option<OsString>, profile: Option<OsString>) -> Option<PathBuf> {
    home.into_iter()
        .chain(profile)
        .find(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Blocking; run off the UI thread.
pub(super) fn session_totals(home: &Path, session: &AgentSession) -> Option<TokenTotals> {
    adapter(session.agent).token_totals(home, session)
}

fn canon(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Opens a pane running the session's resume command: a split in the workspace at its cwd,
/// else a new workspace there. A session without a cwd resumes in `fallback`.
fn resume_in(
    mgr: &mut WorkspaceManager,
    session: &AgentSession,
    fallback: &Path,
) -> Result<PaneId, String> {
    let mut argv = adapter(session.agent)
        .resume_argv(&session.id)
        .ok_or("This session id cannot be resumed")?
        .into_iter();
    let spec = LaunchSpec {
        program: argv.next().ok_or("This agent has no resume command")?,
        args: argv.collect(),
        env: Default::default(),
        keep_open: false,
    };
    let cwd = session.cwd.as_deref().unwrap_or(fallback);
    if !cwd.is_dir() {
        return Err(format!("{} no longer exists", cwd.display()));
    }
    let target = canon(cwd);
    let existing = mgr
        .workspaces()
        .iter()
        .find(|w| canon(&w.cwd) == target)
        .map(|w| (w.id, w.active_pane));
    let (ws_id, pane_id) = match existing {
        Some((ws_id, active)) => {
            mgr.select_workspace(ws_id)?;
            let pane = mgr.split_pane(ws_id, active, SplitAxis::Horizontal)?;
            (ws_id, pane)
        }
        None => {
            let name = cwd.file_name().and_then(|n| n.to_str());
            let (ws_id, pane) = mgr.create_workspace(name.unwrap_or("session"), cwd.to_path_buf());
            mgr.select_workspace(ws_id)?;
            (ws_id, pane)
        }
    };
    // A split inherits the active pane's directory, which may differ from the workspace's.
    if let Some(pane) = mgr
        .workspace_mut(ws_id)
        .and_then(|w| w.panes.get_mut(&pane_id))
    {
        pane.cwd = cwd.to_path_buf();
        pane.start_cwd = cwd.to_path_buf();
    }
    mgr.set_pane_launch(ws_id, pane_id, spec)?;
    Ok(pane_id)
}

impl ArvineView {
    pub(super) fn resume_session(
        &mut self,
        session: &AgentSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        {
            let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            let fallback = super::cwd::active_pane_cwd(&mgr)
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            resume_in(&mut mgr, session, &fallback)?;
        }
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
        Ok(())
    }
}

fn agent_label(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "Claude",
        AgentKind::Codex => "Codex",
        AgentKind::Antigravity => "Antigravity",
        AgentKind::OpenCode => "OpenCode",
    }
}

fn age(updated: SystemTime, now: SystemTime) -> String {
    let secs = now.duration_since(updated).map_or(0, |d| d.as_secs());
    match secs {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

fn totals_label(totals: Option<TokenTotals>) -> String {
    totals.map_or_else(
        || "no usage recorded".to_string(),
        |t| format!("{} in · {} cached · {} out", t.input, t.cached, t.output),
    )
}

pub(super) fn render_sessions_page<V: 'static>(
    state: &SessionsState,
    t: Theme,
    cx: &mut Context<V>,
    on_action: fn(&mut V, SessionAction, &mut Window, &mut Context<V>),
) -> gpui::AnyElement {
    let button = |id: (&'static str, usize),
                  label: &'static str,
                  action: SessionAction,
                  cx: &mut Context<V>| {
        div()
            .id(id)
            .px(px(7.))
            .py(px(2.))
            .rounded(Radius::sm())
            .bg(t.bg_card_active())
            .border_1()
            .border_color(t.border())
            .text_color(t.text_primary())
            .cursor_pointer()
            .hover(|s| s.border_color(t.border_focus()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| on_action(this, action, window, cx)),
            )
            .child(label)
    };
    let note = |text: &'static str| div().p(Space::md()).text_color(t.text_muted()).child(text);
    let now = SystemTime::now();
    let rows: Vec<_> = state
        .sessions
        .iter()
        .enumerate()
        .map(|(idx, s)| {
            let title = if s.title.is_empty() { &s.id } else { &s.title };
            let dir = s.cwd.as_ref().map_or_else(
                || "unknown directory (resumes in the active one)".to_string(),
                |c| c.display().to_string(),
            );
            let meta = format!("{} · {} · {dir}", agent_label(s.agent), age(s.updated, now));
            let totals = state.totals.get(&s.path).copied();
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
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(div().text_color(t.text_primary()).child(title.clone()))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(t.text_muted())
                                .child(meta),
                        )
                        .when_some(totals, |el, totals| {
                            el.child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(t.text_secondary())
                                    .child(totals_label(totals)),
                            )
                        }),
                )
                .when(totals.is_none(), |el| {
                    let action = SessionAction::Totals(idx);
                    el.child(button(("session-totals", idx), "Tokens", action, cx))
                })
                .child(button(
                    ("session-resume", idx),
                    "Resume",
                    SessionAction::Resume(idx),
                    cx,
                ))
        })
        .collect();

    div()
        .id("sessions-scroll")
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
                        .child("Agent Sessions"),
                )
                .child(button(
                    ("sessions-refresh", 0),
                    "Refresh",
                    SessionAction::Refresh,
                    cx,
                )),
        )
        .when_some(state.status.clone(), |el, status| {
            el.child(div().text_color(warm_orange(0xff)).child(status))
        })
        .when(state.loading, |el| el.child(note("Scanning sessions...")))
        .when(!state.loading && state.sessions.is_empty(), |el| {
            el.child(note("No agent sessions found."))
        })
        .children(rows)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn session(id: &str, cwd: Option<&Path>) -> AgentSession {
        AgentSession {
            agent: AgentKind::Claude,
            id: id.to_string(),
            cwd: cwd.map(Path::to_path_buf),
            title: String::new(),
            updated: UNIX_EPOCH,
            path: PathBuf::new(),
        }
    }

    fn dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().expect("tempdir");
        let (a, b) = (root.path().join("a"), root.path().join("b"));
        std::fs::create_dir(&a).expect("a");
        std::fs::create_dir(&b).expect("b");
        (root, a, b)
    }

    #[test]
    fn resume_splits_the_matching_workspace_or_opens_one() {
        let (_root, a, b) = dirs();
        let mut mgr = WorkspaceManager::default();
        let (ws_a, first) = mgr.create_workspace("a", a.clone());
        mgr.create_workspace("other", b.clone());

        let pane = resume_in(&mut mgr, &session("abc", Some(&a)), &b).expect("resume");
        assert_ne!(pane, first);
        assert_eq!(mgr.active_workspace_id(), Some(ws_a));
        let spec = mgr.pane_launch(ws_a, pane).expect("launch");
        assert_eq!(spec.program, "claude");
        assert_eq!(spec.args, ["--resume", "abc"]);

        let mut mgr = WorkspaceManager::default();
        mgr.create_workspace("other", b.clone());
        let pane = resume_in(&mut mgr, &session("abc", Some(&a)), &b).expect("resume");
        let ws = mgr.active_workspace_id().expect("active");
        assert_eq!(mgr.workspaces().len(), 2);
        assert_eq!(mgr.workspace(ws).expect("ws").cwd, a);
        assert!(mgr.pane_launch(ws, pane).is_some());
    }

    #[test]
    fn resume_without_cwd_uses_the_fallback() {
        let (_root, a, _) = dirs();
        let mut mgr = WorkspaceManager::default();
        let pane = resume_in(&mut mgr, &session("abc", None), &a).expect("resume");
        let ws = mgr.active_workspace_id().expect("active");
        assert_eq!(mgr.workspace(ws).expect("ws").panes[&pane].cwd, a);
    }

    #[test]
    fn resume_rejects_bad_ids_and_missing_directories() {
        let (_root, a, _) = dirs();
        let mut mgr = WorkspaceManager::default();
        assert!(resume_in(&mut mgr, &session("-x", Some(&a)), &a).is_err());
        let gone = a.join("gone");
        assert!(resume_in(&mut mgr, &session("abc", Some(&gone)), &a).is_err());
        assert!(mgr.workspaces().is_empty());
    }

    #[test]
    fn labels_and_home_lookup() {
        let now = UNIX_EPOCH + Duration::from_secs(200_000);
        let ago = |s| age(now - Duration::from_secs(s), now);
        assert_eq!(
            [ago(5), ago(120), ago(7200), ago(172_800)],
            ["just now", "2m ago", "2h ago", "2d ago"]
        );
        assert_eq!(totals_label(None), "no usage recorded");
        let totals = TokenTotals {
            input: 1,
            cached: 2,
            output: 3,
        };
        assert_eq!(totals_label(Some(totals)), "1 in · 2 cached · 3 out");
        assert_eq!(
            home_from(Some("".into()), Some("p".into())),
            Some("p".into())
        );
        assert_eq!(home_from(None, None), None);
    }
}
