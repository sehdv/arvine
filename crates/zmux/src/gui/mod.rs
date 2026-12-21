mod approval;
pub mod cwd;
pub mod feed_view;
mod mail_view;
mod mail_wake;
mod menu;
mod mouse;
use mouse::wire_pane_mouse;
mod pane_header;
mod pane_io;
mod panels;
mod rename;
mod resize;
mod tooltips;
mod view_settings;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    div, prelude::*, px, rgba, size, App, Application, Bounds, ClipboardItem, Context, FocusHandle,
    IntoElement, KeyDownEvent, MouseButton, Render, Rgba, TitlebarOptions, Window, WindowBounds,
    WindowOptions,
};
use zmux_mux::approval::Approvals;
use zmux_mux::git::{allocate_worktree, inspect_git};
use zmux_mux::ipc::IpcServer;
use zmux_mux::osc::OscEvent;
use zmux_mux::pane_io::PaneIo;
use zmux_mux::wake::Wake;
use zmux_mux::workspace::{
    detect_agent_from_hint, pane_env, AgentKind, PaneId, SplitAxis, SplitNode, WorkspaceId,
    WorkspaceManager,
};
use zmux_pty::{CellColor, PtyConfig, PtySession, ScreenSnapshot};

use crate::layout::compute_pane_grid_sizes;
use crate::menu_state::{escape_layer, Layer};
use crate::metrics::{format_mib, process_rss_bytes, rss_changed};
use crate::palette::{
    build_palette_entries, filter_palette, PaletteAction, MAX_VISIBLE_PALETTE_ITEMS,
};
use crate::refresh::git_refresh_due;
use crate::shortcuts::{is_leader, leader_action, leader_live};
use crate::terminal_input::{insert_cursor_marker, map_keystroke, AppShortcut, InputAction};
use crate::theme::{load_ui_prefs, save_ui_prefs, Radius, Space, Theme, UiPrefs};

/// Menubar height in px; matches gui/menu.rs.
const MENUBAR_PX: f32 = 36.0;
/// Bottom status bar height in px (tall enough for the full layered-glass View logo without squishing).
pub(super) const STATUS_BAR_PX: f32 = 32.0;
/// Compact monogram rail width (px); must match gui/panels.rs.
const SIDEBAR_COMPACT_W_PX: f32 = 48.0;
/// Expanded workspace sidebar width (px); must match gui/panels.rs.
const SIDEBAR_W_PX: f32 = 236.0;
pub(super) struct ZmuxView {
    home: PathBuf,
    pub(super) manager: Arc<Mutex<WorkspaceManager>>,
    pub(super) ptys: Arc<Mutex<BTreeMap<PaneId, PtySession>>>,
    /// Panes whose process failed to start; never retried until the pane closes.
    pub(super) spawn_failures: Arc<Mutex<BTreeMap<PaneId, String>>>,
    pub(super) show_barn: bool,
    pub(super) feed_filter: Option<u64>,
    pub(super) show_diff: bool,
    pub(super) show_palette: bool,
    pub(super) show_menu: bool,
    pub(super) show_sidebar: bool,
    sidebar_hover: bool,
    pub(super) show_view_settings: bool,
    pub(super) dragging_opacity: bool,
    pub(super) sync_input: bool,
    pub(super) zen_mode: bool,
    pub(super) leader_armed: Option<Instant>,
    pub(super) zoomed_pane: Option<PaneId>,
    pub(super) rss_label: String,
    last_rss_refresh: Instant,
    last_rss_bytes: u64,
    pub(super) last_activity: BTreeMap<PaneId, Instant>,
    pub(super) cached_snapshots: BTreeMap<PaneId, (u64, Arc<ScreenSnapshot>)>,
    pub(super) palette_query: String,
    pub(super) palette_selected: usize,
    pub(super) theme: Theme,
    mouse: mouse::MouseState,
    resize: resize::ResizeState,
    rename_edit: Option<crate::rename::NameEdit>,
    selected_mail: Option<zmux_mux::mailbox::MessageId>,
    pub(super) focus_handle: FocusHandle,
    last_mux_revision: u64,
    wake: Wake,
    git_last: Option<(WorkspaceId, Instant)>,
    git_focus_gained: bool,
    git_cwd: Option<(WorkspaceId, PathBuf)>,
    last_pty_gens: BTreeMap<PaneId, u64>,
    last_pty_sizes: BTreeMap<PaneId, (u16, u16)>,
    approvals: Arc<Approvals>,
    approval_seen: Option<(u64, Instant)>,
    _ipc: Option<IpcServer>,
    _runtime: Arc<tokio::runtime::Runtime>,
}

impl ZmuxView {
    fn new(home: PathBuf, prefs: UiPrefs, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("build tokio runtime"),
        );

        let mut mgr = WorkspaceManager::new();
        let ws_name = cwd
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
            .to_string();
        let (ws_id, pane_id) = mgr.create_workspace(ws_name, cwd.clone());
        if let Ok(git) = inspect_git(&cwd) {
            mgr.set_workspace_git(ws_id, git);
        }

        let mut ptys = BTreeMap::new();
        let env = pane_env(&home, Some(&ws_id.to_string()), Some(&pane_id.to_string()));
        if let Ok(session) = PtySession::spawn(PtyConfig {
            cwd,
            cols: 110,
            rows: 32,
            env,
            wake: Some(mgr.wake()),
            ..Default::default()
        }) {
            ptys.insert(pane_id, session);
        }

        let wake = mgr.wake();
        let git_last = Some((ws_id, Instant::now()));
        let manager = Arc::new(Mutex::new(mgr));
        let ptys = Arc::new(Mutex::new(ptys));

        let spawn_failures = Arc::new(Mutex::new(BTreeMap::new()));
        let io: Arc<dyn PaneIo> = Arc::new(pane_io::GuiPaneIo {
            ptys: Arc::clone(&ptys),
            failures: Arc::clone(&spawn_failures),
        });
        let approvals = Approvals::new();
        let approval_wake = wake.clone();
        approvals.set_notify(Arc::new(move || approval_wake.notify()));
        let ipc = runtime
            .block_on(IpcServer::start_with_approvals(
                &home,
                Arc::clone(&manager),
                Some(io),
                Some(Arc::clone(&approvals)),
            ))
            .ok();

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let theme = Theme::from_prefs(prefs);
        window.set_background_appearance(theme.window_background());

        // Sleep until a PTY or the mux signals; the 16ms pause coalesces bursts to <= 60 redraws/s.
        let loop_wake = wake.clone();
        cx.spawn(async move |view, cx| loop {
            loop_wake.notified().await;
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let keep_going = view
                .update(cx, |this, cx| {
                    if this.poll_dirty_events() | this.approval_changed() {
                        cx.notify();
                    }
                })
                .is_ok();
            if !keep_going {
                break;
            }
        })
        .detach();

        // Coarse 2s tick, only for what has no event source: the RSS label and the 30s git refresh.
        let tick_wake = wake.clone();
        cx.spawn(async move |view, cx| loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            if view.update(cx, |_, _| tick_wake.notify()).is_err() {
                break;
            }
        })
        .detach();

        cx.observe_window_activation(window, |this, window, _cx| {
            if window.is_window_active() {
                this.git_focus_gained = true;
                this.wake.notify();
            }
        })
        .detach();

        Self {
            home,
            manager,
            ptys,
            spawn_failures,
            show_barn: false,
            feed_filter: None,
            show_diff: false,
            show_palette: false,
            show_menu: false,
            show_sidebar: false,
            sidebar_hover: false,
            show_view_settings: false,
            dragging_opacity: false,
            sync_input: false,
            zen_mode: false,
            leader_armed: None,
            zoomed_pane: None,
            rss_label: process_rss_bytes()
                .map(format_mib)
                .unwrap_or_else(|| "n/a".to_string()),
            last_rss_refresh: Instant::now(),
            last_rss_bytes: process_rss_bytes().unwrap_or(0),
            last_activity: BTreeMap::new(),
            cached_snapshots: BTreeMap::new(),
            mouse: mouse::MouseState::default(),
            resize: Default::default(),
            rename_edit: None,
            selected_mail: None,
            palette_query: String::new(),
            palette_selected: 0,
            theme,
            focus_handle,
            last_mux_revision: 0,
            wake,
            git_last,
            git_focus_gained: false,
            git_cwd: None,
            last_pty_gens: BTreeMap::new(),
            last_pty_sizes: BTreeMap::new(),
            approvals,
            approval_seen: None,
            _ipc: ipc,
            _runtime: runtime,
        }
    }

    fn poll_dirty_events(&mut self) -> bool {
        let mut dirty = false;
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let mut ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());

        let cur_rev = mgr.revision();
        if cur_rev != self.last_mux_revision {
            self.last_mux_revision = cur_rev;
            dirty = true;
        }

        // a non-keep-open launch that has exited falls back to a plain shell
        let exited: Vec<(WorkspaceId, PaneId)> = mgr
            .workspaces()
            .iter()
            .flat_map(|ws| ws.panes.keys().map(move |&pid| (ws.id, pid)))
            .filter(|&(ws, pid)| {
                mgr.pane_launch(ws, pid).is_some_and(|l| !l.keep_open)
                    && ptys.get(&pid).is_some_and(|s| s.exit_code().is_some())
            })
            .collect();
        for (ws, pid) in exited {
            ptys.remove(&pid);
            self.last_pty_gens.remove(&pid);
            self.cached_snapshots.remove(&pid);
            let _ = mgr.clear_pane_launch(ws, pid);
            dirty = true;
        }

        let mut failures = self
            .spawn_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut missing = Vec::new();
        let mut live_ids = std::collections::HashSet::new();
        for ws in mgr.workspaces() {
            for (&pid, pane) in &ws.panes {
                live_ids.insert(pid);
                if !ptys.contains_key(&pid) && !failures.contains_key(&pid) {
                    missing.push((
                        ws.id,
                        pid,
                        cwd::spawn_dir(&pane.cwd, &pane.start_cwd),
                        mgr.pane_launch(ws.id, pid).cloned(),
                    ));
                }
            }
        }

        let closed_pids: Vec<PaneId> = ptys
            .keys()
            .copied()
            .filter(|pid| !live_ids.contains(pid))
            .collect();
        for pid in closed_pids {
            ptys.remove(&pid);
            self.last_pty_gens.remove(&pid);
            self.last_pty_sizes.remove(&pid);
            self.last_activity.remove(&pid);
            self.cached_snapshots.remove(&pid);
            failures.remove(&pid);
            if self.zoomed_pane == Some(pid) {
                self.zoomed_pane = None;
            }
            dirty = true;
        }

        for (ws_id, pid, cwd, launch) in missing {
            let env = pane_env(&self.home, Some(&ws_id.to_string()), Some(&pid.to_string()));
            let mut cfg = PtyConfig {
                cwd,
                cols: 100,
                rows: 30,
                env,
                wake: Some(self.wake.clone()),
                ..Default::default()
            };
            pane_io::apply_launch(&mut cfg, launch.as_ref());
            let program = launch
                .as_ref()
                .map_or("shell", |l| l.program.as_str())
                .to_string();
            match PtySession::spawn(cfg) {
                Ok(session) => {
                    self.last_pty_gens.insert(pid, session.generation());
                    ptys.insert(pid, session);
                }
                Err(err) => {
                    let msg = format!("could not start {program}: {err}");
                    failures.insert(pid, msg.clone());
                    let _ = mgr.notify_pane(ws_id, pid, Some("could not start".into()), msg);
                }
            }
            dirty = true;
        }

        let mut cwd_reports = Vec::new();
        let ws_ids: Vec<WorkspaceId> = mgr.workspaces().iter().map(|w| w.id).collect();
        for ws_id in &ws_ids {
            let pane_ids: Vec<PaneId> = mgr
                .workspace(*ws_id)
                .map(|w| w.panes.keys().copied().collect())
                .unwrap_or_default();
            for pid in pane_ids {
                if let Some(session) = ptys.get(&pid) {
                    let g = session.generation();
                    if self.last_pty_gens.get(&pid) != Some(&g) {
                        self.last_pty_gens.insert(pid, g);
                        self.last_activity.insert(pid, Instant::now());
                        dirty = true;
                    }
                    let alive = session.is_alive();
                    let events = session.drain_events();
                    if !events.is_empty() {
                        dirty = true;
                    }
                    if let Some(ws) = mgr.workspace_mut(*ws_id) {
                        if let Some(pane) = ws.panes.get_mut(&pid) {
                            if pane.alive != alive {
                                pane.alive = alive;
                                dirty = true;
                            }
                            for ev in events {
                                match ev {
                                    OscEvent::Title(title) => {
                                        if let Some(agent) = detect_agent_from_hint(&title) {
                                            pane.agent = Some(agent);
                                        }
                                        pane.title = title;
                                    }
                                    OscEvent::Cwd(path) => cwd_reports.push((*ws_id, pid, path)),
                                    OscEvent::Notification { title, body } => {
                                        pane.notification =
                                            Some(zmux_mux::workspace::Notification { title, body });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if !cwd_reports.is_empty() {
            cwd::apply_reports(&mut mgr, cwd_reports);
        }
        mail_wake::fire(&mut mgr, &ptys, &self.last_activity, Instant::now());
        if self.last_rss_refresh.elapsed() >= Duration::from_secs(2) {
            self.last_rss_refresh = Instant::now();
            if let Some(bytes) = process_rss_bytes() {
                if rss_changed(self.last_rss_bytes, bytes) {
                    self.last_rss_bytes = bytes;
                    self.rss_label = format_mib(bytes);
                    dirty = true;
                }
            }
        }
        let active = mgr.active_workspace_id();
        let now = Instant::now();
        let active_cwd = active.and_then(|id| mgr.workspace(id).map(|w| (id, w.cwd.as_path())));
        if cwd::cwd_changed(&mut self.git_cwd, active_cwd) {
            self.git_last = None;
        }
        if git_refresh_due(self.git_last, active, self.git_focus_gained, now) {
            let target = active.and_then(|id| mgr.workspace(id).map(|w| (id, w.cwd.clone())));
            if let Some((id, cwd)) = target {
                self.git_last = Some((id, now));
                self.git_focus_gained = false;
                let bg_mgr = Arc::clone(&self.manager);
                // inspect_git spawns git children: keep it off the GPUI thread.
                self._runtime.spawn(async move {
                    if let Ok(Ok(git)) =
                        tokio::task::spawn_blocking(move || inspect_git(&cwd)).await
                    {
                        let mut m = bg_mgr.lock().unwrap_or_else(|e| e.into_inner());
                        m.set_workspace_git(id, git);
                    }
                });
            }
        }
        dirty
    }

    fn refresh_active_snapshots(&mut self, active_pane_ids: &[PaneId]) {
        self.cached_snapshots
            .retain(|pid, _| active_pane_ids.contains(pid));
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        for &pid in active_pane_ids {
            if let Some(session) = ptys.get(&pid) {
                let g = session.generation();
                let up_to_date = self
                    .cached_snapshots
                    .get(&pid)
                    .is_some_and(|(cached_g, _)| *cached_g == g);
                if !up_to_date {
                    self.cached_snapshots
                        .insert(pid, (g, Arc::new(session.snapshot())));
                }
            }
        }
    }

    pub(super) fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        if self.zoomed_pane.is_some() {
            self.zoomed_pane = None;
        } else {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            self.zoomed_pane = mgr
                .active_workspace_id()
                .and_then(|id| mgr.workspace(id))
                .map(|w| w.active_pane);
        }
        cx.notify();
    }

    pub(super) fn cycle_workspace(&mut self, delta: isize) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ids: Vec<WorkspaceId> = mgr.workspaces().iter().map(|w| w.id).collect();
        let cur = mgr
            .active_workspace_id()
            .and_then(|a| ids.iter().position(|id| *id == a))
            .unwrap_or(0);
        if let Some(next) = crate::menu_state::wrap_index(ids.len(), cur, delta) {
            let _ = mgr.select_workspace(ids[next]);
        }
    }

    pub(super) fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        self.show_palette = !self.show_palette;
        self.palette_query.clear();
        self.palette_selected = 0;
        cx.notify();
    }

    pub(super) fn toggle_frosted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme.frosted = !self.theme.frosted;
        window.set_background_appearance(self.theme.window_background());
        let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
        cx.notify();
    }

    pub(super) fn spawn_new_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let cwd = cwd::active_pane_cwd(&mgr)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let idx = mgr.workspaces().len() + 1;
        let (ws_id, _) = mgr.create_workspace(format!("workspace-{idx}"), cwd.clone());
        if let Ok(git) = inspect_git(&cwd) {
            mgr.set_workspace_git(ws_id, git);
        }
        drop(mgr);
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn spawn_worktree_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (idx, live) = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            (mgr.workspaces().len() + 1, cwd::active_pane_cwd(&mgr))
        };
        let base_cwd = live
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let wt_name = format!("wt-{idx}");
        let (cwd, wt_branch) = match allocate_worktree(&base_cwd, &wt_name) {
            Ok(wt) => (wt.path, wt.branch),
            Err(_) => (base_cwd, None),
        };
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let (ws_id, _) = mgr.create_workspace(wt_name, cwd.clone());
        if let Some(ws) = mgr.workspace_mut(ws_id) {
            ws.worktree_branch = wt_branch;
        }
        if let Ok(git) = inspect_git(&cwd) {
            mgr.set_workspace_git(ws_id, git);
        }
        drop(mgr);
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn split_active(
        &mut self,
        axis: SplitAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
                .and_then(|ws_id| mgr.workspace(ws_id).map(|w| (ws_id, w.active_pane)))
        };
        if let Some((ws_id, pane_id)) = target {
            self.split_pane_by_id(ws_id, pane_id, axis, window, cx);
        }
    }

    pub(super) fn split_pane_by_id(
        &mut self,
        ws_id: WorkspaceId,
        pane_id: PaneId,
        axis: SplitAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let _ = mgr.split_pane(ws_id, pane_id, axis);
        drop(mgr);
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn adjust_root_ratio(&mut self, delta: f32, cx: &mut Context<Self>) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ws_id) = mgr.active_workspace_id() {
            if let Some(cur) = mgr.workspace(ws_id).and_then(|w| w.layout.ratio()) {
                let _ = mgr.resize_root(ws_id, (cur + delta).clamp(0.15, 0.85));
            }
        }
        drop(mgr);
        cx.notify();
    }

    fn scroll_active_pty(&mut self, up: bool, lines: usize, cx: &mut Context<Self>) {
        let active_pane = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
                .and_then(|id| mgr.workspace(id))
                .map(|w| w.active_pane)
        };
        if let Some(pid) = active_pane {
            let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(session) = ptys.get(&pid) {
                if up {
                    session.scroll_up(lines);
                } else {
                    session.scroll_down(lines);
                }
            }
        }
        cx.notify();
    }

    fn copy_active_buffer(&self, cx: &mut Context<Self>) {
        let active_pane = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
                .and_then(|id| mgr.workspace(id))
                .map(|w| w.active_pane)
        };
        if let Some(pid) = active_pane {
            let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(session) = ptys.get(&pid) {
                let text = session.snapshot().lines.join("\n");
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
    }

    pub(super) fn ack_all_pane_mail(
        &mut self,
        ws_id: WorkspaceId,
        pid: PaneId,
        cx: &mut Context<Self>,
    ) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(unread) = mgr.inbox(ws_id, pid, true) {
            for msg in unread {
                let _ = mgr.ack_mail(ws_id, pid, msg.id);
            }
        }
        if let Some(ws) = mgr.workspace_mut(ws_id) {
            if let Some(pane) = ws.panes.get_mut(&pid) {
                pane.notification = None;
            }
        }
        drop(mgr);
        cx.notify();
    }

    pub(super) fn close_workspace_by_id(
        &mut self,
        ws_id: WorkspaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let _ = mgr.close_workspace(ws_id);
        drop(mgr);
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn close_pane_or_workspace(
        &mut self,
        ws_id: WorkspaceId,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let is_last = mgr
            .workspace(ws_id)
            .map(|w| w.panes.len() <= 1)
            .unwrap_or(false);
        if is_last {
            let _ = mgr.close_workspace(ws_id);
        } else {
            let _ = mgr.close_pane(ws_id, pane_id);
        }
        drop(mgr);
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn jump_next_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((ws_id, pane_id)) = mgr.next_unread_pane() {
            let _ = mgr.focus_pane(ws_id, pane_id);
        }
        drop(mgr);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_palette = false;
        self.palette_query.clear();
        self.palette_selected = 0;
        match action {
            PaletteAction::NewWorkspace => self.spawn_new_workspace(window, cx),
            PaletteAction::NewWorktree => self.spawn_worktree_workspace(window, cx),
            PaletteAction::SplitRight => self.split_active(SplitAxis::Horizontal, window, cx),
            PaletteAction::SplitDown => self.split_active(SplitAxis::Vertical, window, cx),
            PaletteAction::ClosePane => {
                let target = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.active_workspace_id()
                        .and_then(|ws| mgr.workspace(ws).map(|w| (ws, w.active_pane)))
                };
                if let Some((ws_id, pane_id)) = target {
                    self.close_pane_or_workspace(ws_id, pane_id, window, cx);
                }
            }
            PaletteAction::ToggleBarn => {
                self.show_barn = !self.show_barn;
                cx.notify();
            }
            PaletteAction::ToggleDiff => {
                self.show_diff = !self.show_diff;
                cx.notify();
            }
            PaletteAction::ToggleGlass => self.toggle_frosted(window, cx),
            PaletteAction::ToggleSync => {
                self.sync_input = !self.sync_input;
                cx.notify();
            }
            PaletteAction::ToggleZoom => self.toggle_zoom(cx),
            PaletteAction::ToggleZen => {
                self.zen_mode = !self.zen_mode;
                cx.notify();
            }
            PaletteAction::NextUnread => self.jump_next_unread(window, cx),
            PaletteAction::CopyBuffer => self.copy_active_buffer(cx),
            PaletteAction::ScrollBottom => {
                let active_pane = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.active_workspace_id()
                        .and_then(|id| mgr.workspace(id))
                        .map(|w| w.active_pane)
                };
                if let Some(pid) = active_pane {
                    let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(session) = ptys.get(&pid) {
                        session.scroll_to_bottom();
                    }
                }
                cx.notify();
            }
            PaletteAction::FocusWorkspace(ws_id) => {
                let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                let _ = mgr.select_workspace(ws_id);
                drop(mgr);
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            PaletteAction::FocusPane(ws_id, pane_id) => {
                let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                let _ = mgr.focus_pane(ws_id, pane_id);
                drop(mgr);
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
        }
    }

    fn write_active_pty(&self, data: &[u8]) {
        self.write_active_pty_each(|_| data.to_vec());
    }

    pub(super) fn write_active_pty_each(&self, make: impl Fn(&PtySession) -> Vec<u8>) {
        let targets: Vec<PaneId> = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            mgr.active_workspace_id()
                .and_then(|id| mgr.workspace(id))
                .map(|w| {
                    if self.sync_input {
                        w.panes.keys().copied().collect()
                    } else {
                        vec![w.active_pane]
                    }
                })
                .unwrap_or_default()
        };

        if !targets.is_empty() {
            let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
            for pane_id in targets {
                if let Some(session) = ptys.get(&pane_id) {
                    session.scroll_to_bottom();
                    let _ = session.write_input(&make(session));
                }
            }
        }
    }

    fn handle_palette_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let lower = ks.key.to_ascii_lowercase();
        match lower.as_str() {
            "escape" => {
                self.show_palette = false;
                self.palette_query.clear();
                cx.notify();
            }
            "up" => {
                self.palette_selected = self.palette_selected.saturating_sub(1);
                cx.notify();
            }
            "down" => {
                let workspaces: Vec<_> = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.workspaces().into_iter().cloned().collect()
                };
                let all = build_palette_entries(&workspaces);
                let visible_len = filter_palette(&all, &self.palette_query)
                    .len()
                    .min(MAX_VISIBLE_PALETTE_ITEMS);
                let max_idx = visible_len.saturating_sub(1);
                self.palette_selected = self.palette_selected.saturating_add(1).min(max_idx);
                cx.notify();
            }
            "backspace" => {
                self.palette_query.pop();
                self.palette_selected = 0;
                cx.notify();
            }
            "enter" => {
                let workspaces: Vec<_> = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.workspaces().into_iter().cloned().collect()
                };
                let all = build_palette_entries(&workspaces);
                let matches: Vec<_> = filter_palette(&all, &self.palette_query)
                    .into_iter()
                    .take(MAX_VISIBLE_PALETTE_ITEMS)
                    .collect();
                let idx = self.palette_selected.min(matches.len().saturating_sub(1));
                if let Some(entry) = matches.get(idx) {
                    let act = entry.action.clone();
                    self.execute_palette_action(act, window, cx);
                }
            }
            _ => {
                if !ks.modifiers.control && !ks.modifiers.alt {
                    if let Some(ch) = ks.key_char.as_deref() {
                        if !ch.is_empty() {
                            self.palette_query.push_str(ch);
                            self.palette_selected = 0;
                            cx.notify();
                        }
                    } else if lower == "space" {
                        self.palette_query.push(' ');
                        self.palette_selected = 0;
                        cx.notify();
                    }
                }
            }
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.approval_key(event, window, cx) {
            return; // a pending agent launch captures every key
        }
        let armed = leader_live(self.leader_armed, Instant::now());
        if !armed {
            self.leader_armed = None; // a stale arm must never swallow a key
        }
        if armed && (event.keystroke.key.eq_ignore_ascii_case("escape") || self.show_palette) {
            self.leader_armed = None;
            cx.notify();
            if !self.show_palette {
                return; // Esc only cancels the leader
            }
        }
        if self.show_palette {
            self.handle_palette_key(event, window, cx);
            return;
        }
        if self.rename_key(event, window, cx) {
            return;
        }
        if self.escape_closes_menu(event, cx) {
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            if self.show_menu {
                self.show_menu = false;
                cx.notify();
                return;
            }
            if self.show_view_settings {
                self.show_view_settings = false;
                if self.dragging_opacity {
                    self.dragging_opacity = false;
                    let _ = save_ui_prefs(&self.home, &self.theme.to_prefs());
                }
                cx.notify();
                return;
            }
            let drawers = !self.zen_mode;
            let layer = escape_layer(
                self.show_menu,
                self.show_diff && drawers,
                self.show_barn && drawers,
            );
            match layer {
                Some(Layer::Menu) => self.show_menu = false,
                Some(Layer::Diff) => self.show_diff = false,
                Some(Layer::Barn) => self.show_barn = false,
                None => {}
            }
            if layer.is_some() {
                cx.notify();
                return;
            }
        }

        let ks = &event.keystroke;
        let m = ks.modifiers;
        let leader = is_leader(&ks.key, m.control, m.shift, m.alt);
        if armed && self.leader_armed.is_some() {
            self.leader_armed = None;
            if leader {
                self.mouse.selection = None;
                self.write_active_pty(&[0x00]);
            } else if let (false, Some(a)) = (m.control || m.alt || m.shift, leader_action(&ks.key))
            {
                self.run_shortcut(a, window, cx);
            }
            cx.notify();
            return;
        }
        if leader {
            self.leader_armed = Some(Instant::now());
            cx.notify();
            return;
        }
        let action = map_keystroke(
            &ks.key,
            ks.key_char.as_deref(),
            ks.modifiers.control,
            ks.modifiers.shift,
            ks.modifiers.alt,
        );

        match action {
            InputAction::WritePty(bytes) => {
                self.mouse.selection = None;
                self.write_active_pty(&bytes);
                cx.notify();
            }
            InputAction::Shortcut(shortcut) => self.run_shortcut(shortcut, window, cx),
            InputAction::Ignore => {}
        }
    }

    fn run_shortcut(&mut self, shortcut: AppShortcut, window: &mut Window, cx: &mut Context<Self>) {
        match shortcut {
            AppShortcut::NewWorkspace => self.spawn_new_workspace(window, cx),
            AppShortcut::SplitRight => self.split_active(SplitAxis::Horizontal, window, cx),
            AppShortcut::SplitDown => self.split_active(SplitAxis::Vertical, window, cx),
            AppShortcut::ClosePane => {
                let target = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.active_workspace_id()
                        .and_then(|ws| mgr.workspace(ws).map(|w| (ws, w.active_pane)))
                };
                if let Some((ws_id, pane_id)) = target {
                    self.close_pane_or_workspace(ws_id, pane_id, window, cx);
                }
            }
            AppShortcut::ToggleDiff => {
                self.show_diff = !self.show_diff;
                cx.notify();
            }
            AppShortcut::ToggleBarn => {
                self.show_barn = !self.show_barn;
                cx.notify();
            }
            AppShortcut::TogglePalette => self.toggle_palette(cx),
            AppShortcut::ToggleFrost => self.toggle_frosted(window, cx),
            AppShortcut::ToggleSync => {
                self.sync_input = !self.sync_input;
                cx.notify();
            }
            AppShortcut::ToggleZoom => self.toggle_zoom(cx),
            AppShortcut::ToggleZen => {
                self.zen_mode = !self.zen_mode;
                cx.notify();
            }
            AppShortcut::ResizeShrink => self.adjust_root_ratio(-0.05, cx),
            AppShortcut::ResizeGrow => self.adjust_root_ratio(0.05, cx),
            AppShortcut::ScrollUp => self.scroll_active_pty(true, 10, cx),
            AppShortcut::ScrollDown => self.scroll_active_pty(false, 10, cx),
            AppShortcut::NextUnread => self.jump_next_unread(window, cx),
            AppShortcut::CopyBuffer => self.copy_selection_or_buffer(cx),
            AppShortcut::PasteClipboard => self.paste_clipboard(cx),
        }
    }

    fn sync_pty_sizes(&mut self, window: &Window, layout: &SplitNode) {
        let vp = window.viewport_size();
        let mut canvas_w = f32::from(vp.width);
        if !self.zen_mode {
            canvas_w -= if self.show_sidebar || self.sidebar_hover {
                SIDEBAR_W_PX
            } else {
                SIDEBAR_COMPACT_W_PX
            };
            if self.show_barn {
                canvas_w -= 340.0;
            }
            if self.show_diff {
                canvas_w -= 380.0;
            }
        }
        let canvas_h = f32::from(vp.height) - MENUBAR_PX - STATUS_BAR_PX;
        let desired = compute_pane_grid_sizes(layout, canvas_w, canvas_h);
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        for (pid, (cols, rows)) in desired {
            if self.last_pty_sizes.get(&pid) != Some(&(cols, rows)) {
                if let Some(session) = ptys.get(&pid) {
                    if session.resize(cols, rows).is_ok() {
                        self.last_pty_sizes.insert(pid, (cols, rows));
                    }
                }
            }
        }
    }

    fn render_split(
        &self,
        ws_id: WorkspaceId,
        active_pane: PaneId,
        node: &SplitNode,
        path: Vec<bool>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme;
        match node {
            SplitNode::Leaf(pane_id) => {
                let pid = *pane_id;
                let (title, agent_label, has_notif, unread_mail, alive) = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    let mail_count = mgr.unread_mail_count(ws_id, pid);
                    mgr.workspace(ws_id)
                        .and_then(|w| w.panes.get(&pid))
                        .map(|p| {
                            let agent = match p.agent {
                                Some(AgentKind::Claude) => "claude",
                                Some(AgentKind::Codex) => "codex",
                                Some(AgentKind::Agy) => "agy",
                                None => "shell",
                            };
                            (
                                p.title.clone(),
                                agent.to_string(),
                                p.notification.is_some(),
                                mail_count,
                                p.alive,
                            )
                        })
                        .unwrap_or_else(|| {
                            (
                                format!("pane-{pid}"),
                                "shell".to_string(),
                                false,
                                mail_count,
                                false,
                            )
                        })
                };

                let snap = self.cached_snapshots.get(&pid).map(|(_, s)| s.as_ref());
                let scrollback = snap.map_or(0, |s| s.scrollback_offset);
                let cursor_row = snap.map_or(0, |s| s.cursor_row as usize);
                let cursor_col = snap.map_or(0, |s| s.cursor_col as usize);
                let is_focused = pid == active_pane;
                let is_zoomed = self.zoomed_pane == Some(pid);
                let is_pulsing = self
                    .last_activity
                    .get(&pid)
                    .is_some_and(|at| at.elapsed() < Duration::from_millis(1500));

                let border_color = if has_notif {
                    t.notify()
                } else if self.sync_input {
                    crate::theme::warm_orange(0x99)
                } else if is_focused {
                    t.border_focus()
                } else {
                    t.border()
                };

                let dot_color = if has_notif {
                    t.notify()
                } else if is_pulsing {
                    crate::theme::warm_yellow(0xff)
                } else if alive {
                    t.diff_add()
                } else {
                    t.text_muted()
                };

                let rendered_rows: Vec<gpui::AnyElement> = match snap {
                    Some(s) => s
                        .styled_lines
                        .iter()
                        .enumerate()
                        .map(|(row_idx, spans)| {
                            if let Some(el) = s
                                .lines
                                .get(row_idx)
                                .and_then(|l| self.mouse.row_override(pid, row_idx, l, &t))
                            {
                                return el;
                            }
                            if is_focused && scrollback == 0 && row_idx == cursor_row {
                                let plain =
                                    s.lines.get(row_idx).map(String::as_str).unwrap_or_default();
                                return div()
                                    .whitespace_nowrap()
                                    .text_color(t.text_primary())
                                    .child(insert_cursor_marker(plain, cursor_col))
                                    .into_any_element();
                            }
                            if spans.is_empty() {
                                return div().h(px(15.)).into_any_element();
                            }
                            div()
                                .flex()
                                .flex_row()
                                .whitespace_nowrap()
                                .children(spans.iter().map(|sp| {
                                    let default_fg = t.text_primary();
                                    let default_bg = rgba(0x00000000);
                                    let mut fg = cell_color_to_rgba(sp.fg, default_fg);
                                    let mut bg = cell_color_to_rgba(sp.bg, default_bg);
                                    if sp.inverse {
                                        let next_bg = fg;
                                        let next_fg =
                                            if bg == default_bg { t.bg_base() } else { bg };
                                        fg = next_fg;
                                        bg = next_bg;
                                    }
                                    if sp.dim {
                                        fg = t.text_muted();
                                    }
                                    let mut el = div().whitespace_nowrap().text_color(fg);
                                    if bg != default_bg {
                                        el = el.bg(bg);
                                    }
                                    if sp.bold {
                                        el = el.font_weight(gpui::FontWeight::BOLD);
                                    }
                                    if sp.italic {
                                        el = el.italic();
                                    }
                                    if sp.underline {
                                        el = el.underline();
                                    }
                                    el.child(sp.text.clone())
                                }))
                                .into_any_element()
                        })
                        .collect(),
                    None => Vec::new(),
                };

                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .min_w(px(380.))
                    .min_h(px(crate::resize::MIN_H_PX))
                    .bg(t.bg_pane())
                    .border_1()
                    .border_color(border_color)
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.rename_edit = None;
                            let mut mgr = this.manager.lock().unwrap_or_else(|e| e.into_inner());
                            let _ = mgr.focus_pane(ws_id, pid);
                            drop(mgr);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }),
                    )
                    .child(self.render_pane_header(
                        ws_id,
                        pid,
                        pane_header::HeaderInfo {
                            title,
                            agent_label,
                            dot_color,
                            scrollback,
                            unread_mail,
                            is_zoomed,
                        },
                        cx,
                    ))
                    .child(
                        wire_pane_mouse(
                            div().id(("pane-scroll", pid)),
                            pid,
                            &self.mouse.bounds,
                            cx,
                        )
                        .flex_1()
                        .overflow_scroll()
                        .scrollbar_width(px(0.))
                        .p(Space::sm())
                        .flex()
                        .flex_col()
                        .font_family("Consolas")
                        .text_xs()
                        .text_color(t.text_primary())
                        .children(rendered_rows),
                    )
                    .into_any_element()
            }
            SplitNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let child_path = |side: bool| [path.as_slice(), &[side]].concat();
                let first_el = self.render_split(ws_id, active_pane, first, child_path(false), cx);
                let second_el = self.render_split(ws_id, active_pane, second, child_path(true), cx);
                self.render_divided(
                    ws_id,
                    path,
                    (*axis, *ratio),
                    (first, second),
                    (first_el, second_el),
                    cx,
                )
            }
        }
    }
}

fn cell_color_to_rgba(color: CellColor, fallback: Rgba) -> Rgba {
    match color {
        CellColor::Default => fallback,
        CellColor::Rgb(r, g, b) => {
            rgba(((u32::from(r)) << 24) | ((u32::from(g)) << 16) | ((u32::from(b)) << 8) | 0xff)
        }
    }
}

impl Render for ZmuxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let (workspaces, active_ws_id) = {
            let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            let list: Vec<_> = mgr.workspaces().into_iter().cloned().collect();
            (list, mgr.active_workspace_id())
        };

        let active_ws = active_ws_id
            .and_then(|id| workspaces.iter().find(|w| w.id == id))
            .cloned();

        if let Some(ws) = &active_ws {
            if let Some(zpid) = self.zoomed_pane {
                if !ws.panes.contains_key(&zpid) || zpid != ws.active_pane {
                    self.zoomed_pane = None;
                }
            }
            let active_pids: Vec<PaneId> = ws.panes.keys().copied().collect();
            self.refresh_active_snapshots(&active_pids);
            let zoomed_node = self.zoomed_pane.map(SplitNode::Leaf);
            let effective_layout = zoomed_node.as_ref().unwrap_or(&ws.layout);
            self.sync_pty_sizes(window, effective_layout);
        } else {
            self.zoomed_pane = None;
            self.cached_snapshots.clear();
        }

        let menubar = self.render_menubar(active_ws.as_ref(), window, cx);
        let sidebar = if self.show_sidebar || self.sidebar_hover {
            self.render_sidebar(&workspaces, active_ws_id, cx)
        } else {
            self.render_compact_sidebar(&workspaces, active_ws_id, cx)
        };

        let canvas = match &active_ws {
            Some(ws) => {
                let zoomed_node = self.zoomed_pane.map(SplitNode::Leaf);
                let layout = zoomed_node.as_ref().unwrap_or(&ws.layout);
                self.render_split(ws.id, ws.active_pane, layout, Vec::new(), cx)
            }
            None => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(Space::md())
                .text_color(t.text_muted())
                .child("No active workspace.")
                .child(
                    div()
                        .px(Space::md())
                        .py(Space::sm())
                        .rounded(Radius::md())
                        .bg(t.bg_card_active())
                        .text_color(t.text_primary())
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| this.spawn_new_workspace(window, cx)),
                        )
                        .child("+ New workspace"),
                )
                .child(format!(
                    "or press {}",
                    crate::shortcuts::long_label(AppShortcut::NewWorkspace).unwrap_or_default()
                ))
                .into_any_element(),
        };

        let active_pane_count = active_ws.as_ref().map_or(0, |w| w.panes.len());
        let mut status_parts = vec![
            format!("{active_pane_count} pane(s)"),
            self.rss_label.clone(),
            "60fps truecolor".to_string(),
        ];
        if self.sync_input {
            status_parts.push("SYNC".to_string());
        }
        if self.zoomed_pane.is_some() {
            status_parts.push("ZOOM".to_string());
        }
        if self.zen_mode {
            status_parts.push("ZEN".to_string());
        }
        let status_left = status_parts.join(" · ");

        let mut body = div().flex_1().min_h(px(0.)).w_full().flex().flex_row();
        if !self.zen_mode {
            body = body.child(sidebar);
        }
        body = body.child(
            div()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("canvas-scroll")
                        .flex_1()
                        .min_h(px(0.))
                        .scrollbar_width(px(0.))
                        .overflow_x_scroll()
                        .overflow_y_hidden()
                        .flex()
                        .child(canvas),
                ),
        );

        if !self.zen_mode && self.show_barn {
            body = body.child(self.render_barn_drawer(active_ws.as_ref(), cx));
        }
        if !self.zen_mode && self.show_diff {
            body = body.child(self.render_diff_drawer(active_ws.as_ref(), cx));
        }

        let status_bar = self.render_status_bar(status_left, cx);

        let mut root = div()
            .relative()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                let overlay_open = this.show_view_settings
                    || this.show_menu
                    || this.show_palette
                    || this.dragging_opacity;
                if !this.zen_mode && !this.show_sidebar && !overlay_open {
                    let x = f32::from(ev.position.x);
                    let y = f32::from(ev.position.y);
                    let bottom_edge = f32::from(window.viewport_size().height) - STATUS_BAR_PX;
                    let in_band = y >= MENUBAR_PX && y <= bottom_edge;
                    let next_hover = if this.sidebar_hover {
                        in_band && (0.0..=SIDEBAR_W_PX).contains(&x)
                    } else {
                        in_band && (0.0..=SIDEBAR_COMPACT_W_PX).contains(&x)
                    };
                    if next_hover != this.sidebar_hover {
                        this.sidebar_hover = next_hover;
                        cx.notify();
                    }
                } else if this.sidebar_hover {
                    this.sidebar_hover = false;
                    cx.notify();
                }
                this.drag_divider(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if this.dragging_opacity {
                        this.dragging_opacity = false;
                        let _ = save_ui_prefs(&this.home, &this.theme.to_prefs());
                    }
                    this.end_divider_drag();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if this.dragging_opacity {
                        this.dragging_opacity = false;
                        let _ = save_ui_prefs(&this.home, &this.theme.to_prefs());
                    }
                    this.end_divider_drag();
                }),
            )
            .size_full()
            .bg(t.bg_base())
            .flex()
            .flex_col()
            .child(menubar)
            .child(body)
            .child(status_bar);

        if self.show_view_settings {
            root = root.child(self.render_view_settings_popover(cx));
        }

        if self.show_palette {
            root = root.child(self.render_palette_overlay(&workspaces, cx));
        }
        if self.show_menu {
            root = root.child(self.render_menu_dropdown(cx));
        }
        if let Some(menu) = self.render_context_menu(cx) {
            root = root.child(menu);
        }
        if let Some(overlay) = self.render_approval_overlay() {
            root = root.child(overlay);
        }

        root
    }
}

pub fn launch_gui(home: PathBuf) -> Result<(), String> {
    let prefs = load_ui_prefs(&home);
    let initial_bg = Theme::from_prefs(prefs).window_background();
    Application::with_platform(gpui_platform::current_platform(false)).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1400.), px(880.)), cx);
        let h = home.clone();
        cx.spawn(async move |cx| {
            let _ = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        window_background: initial_bg,
                        titlebar: Some(TitlebarOptions {
                            appears_transparent: true,
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    move |window, cx| cx.new(|cx| ZmuxView::new(h, prefs, window, cx)),
                )
                .await;
        })
        .detach();
    });
    Ok(())
}
