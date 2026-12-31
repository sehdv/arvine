mod approval;
pub mod branches;
mod canvas;
mod closing;
mod code_peek;
mod code_peek_diff;
mod code_peek_view;
mod comment_messages;
pub mod commits;
pub mod cwd;
mod diff_view;
mod edits;
mod edits_diff;
mod edits_rail;
pub mod eye_mark;
pub mod feed_view;
mod file_page;
mod file_search;
mod find_bar;
mod icons;
mod image_diff_view;
mod keep_comments;
mod menu;
mod mouse;
use mouse::wire_pane_mouse;
mod overview;
mod pane_diffs;
pub mod pane_drag;
mod pane_header;
mod pane_io;
mod pane_splits;
mod panels;
mod paste_question;
pub mod poll_dirty;
mod pr_diffs;
mod pr_list;
pub mod refresh;
mod rename;
mod resize;
mod ring;
mod settings_overlay;
mod settings_rows;
mod sheen;
pub mod stage_commit;
pub mod stage_page;
pub mod start_failure;
mod startup;
mod tabs;
mod terminal_element;
mod terminal_look;
mod tooltips;
mod waiting_button;
pub mod whole_file;
mod wiring;
mod worktrees_view;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arvine_mux::approval::Approvals;
use arvine_mux::git::{inspect_git, list_pull_requests, list_worktrees, readable_git};
use arvine_mux::ipc::IpcServer;
use arvine_mux::pane_io::PaneIo;
use arvine_mux::wake::Wake;
use arvine_mux::workspace::{
    pane_env, AgentKind, PaneId, SplitAxis, SplitNode, WorkspaceId, WorkspaceManager,
};
use arvine_pty::{PtyConfig, PtySession, ScreenSnapshot};
use gpui::{
    div, prelude::*, px, size, App, Application, Bounds, ClipboardItem, Context, FocusHandle,
    IntoElement, KeyDownEvent, MouseButton, Render, TitlebarOptions, Window, WindowBounds,
    WindowOptions,
};

use crate::layout::{compute_pane_grid_sizes, FALLBACK_CELL_PX};
use crate::metrics::{format_mib, process_rss_bytes, rss_changed};
use crate::palette::{build_palette_entries, filter_palette, PaletteAction};
use crate::refresh::{git_refresh_due, may_refresh};
use crate::shortcuts::{is_leader, leader_action, leader_live, prompt_key, PromptKey};
use crate::terminal_input::{map_keystroke, tab_step, AppShortcut, InputAction};
use crate::theme::{load_ui_prefs, pane_dimmed, Radius, Space, Theme, UiPrefs};

/// Menubar height in px; matches gui/menu.rs.
const MENUBAR_PX: f32 = 36.0;
/// Bottom status bar height in px (tall enough for the full layered-glass View logo without squishing).
pub(super) const STATUS_BAR_PX: f32 = 32.0;

/// A new tab's name: the last part of its folder, else the path itself (a drive root).
pub fn tab_name(cwd: &Path) -> String {
    let name = cwd.file_name().unwrap_or(cwd.as_os_str());
    name.to_string_lossy().into_owned()
}

pub(super) struct ArvineView {
    home: PathBuf,
    pub(super) manager: Arc<Mutex<WorkspaceManager>>,
    pub(super) ptys: Arc<Mutex<BTreeMap<PaneId, PtySession>>>,
    /// Panes whose process failed to start; never retried until the pane closes.
    pub(super) spawn_failures: Arc<Mutex<BTreeMap<PaneId, String>>>,
    pub(super) overview_mode: overview::OverviewMode,
    pub(super) overview_hover: bool,
    /// Opened by key, menu or palette: stays open until the mouse has been inside it.
    pub(super) overview_pinned: bool,
    pub(super) overview_page: overview::OverviewPage,
    pub(super) overview_expanded: HashSet<overview::Section>,
    pr_diffs: pr_diffs::PrDiffs,
    commits: commits::Commits,
    branches: branches::Branches,
    image_diffs: image_diff_view::ImageDiffs,
    pub(super) feed_filter: Option<u64>,
    pub(super) selected_diff_file: Option<String>,
    pub(super) diff_tab: diff_view::DiffTab,
    /// The staging page behind the switch above the diff page.
    stage: gpui::Entity<stage_page::StagePage>,
    pub(super) worktree_input: Option<worktrees_view::WorktreeInput>,
    pub(super) worktree_status: Option<String>,
    pub(super) worktree_creating: bool,
    pub(super) show_palette: bool,
    pub(super) show_menu: bool,
    waiting_list: std::cell::RefCell<Option<waiting_button::Open>>,
    menu_at_press: bool,
    show_review_flyout: bool,
    pub(super) show_view_settings: bool,
    settings_page: settings_rows::Page,
    terminal_settings: terminal_look::TerminalSettings,
    settings_query: String,
    pub(super) dragging_opacity: bool,
    pub(super) sync_input: bool,
    /// A paste of several lines that waits for an answer.
    paste_ask: Option<paste_question::Ask>,
    pub(super) zen_mode: bool,
    pub(super) leader_armed: Option<Instant>,
    pub(super) zoomed_pane: Option<PaneId>,
    pub(super) rss_label: String,
    last_rss_refresh: Instant,
    last_rss_bytes: u64,
    pub(super) last_activity: BTreeMap<PaneId, Instant>,
    pane_diffs: pane_diffs::PaneDiffs,
    pub(super) cached_snapshots: BTreeMap<PaneId, (u64, Arc<ScreenSnapshot>)>,
    pub(super) palette_query: String,
    pub(super) palette_selected: usize,
    pub(super) palette_scroll: gpui::ScrollHandle,
    file_page: file_page::FilePage,
    file_search: file_search::FileSearch,
    pub(super) theme: Theme,
    mouse: mouse::MouseState,
    canvas_scroll: canvas::CanvasScroll,
    pub(super) overview_scroll: gpui::ScrollHandle,
    resize: resize::ResizeState,
    pane_drag: pane_drag::DragState,
    rename_edit: Option<crate::rename::NameEdit>,
    find_bar: Option<find_bar::FindBar>,
    pub(super) focus_handle: FocusHandle,
    last_mux_revision: u64,
    wake: Wake,
    git_last: Option<(WorkspaceId, Instant)>,
    git_focus_gained: bool,
    /// False while the window is minimised: no timed work runs then.
    shown: bool,
    git_cwd: Option<(WorkspaceId, PathBuf)>,
    /// Bumped by every newer git write, so a late background result is dropped.
    pub(super) git_gen: Arc<AtomicU64>,
    last_pty_gens: BTreeMap<PaneId, u64>,
    last_pty_sizes: BTreeMap<PaneId, (u16, u16)>,
    launches_seen: std::collections::BTreeSet<PaneId>,
    approvals: Arc<Approvals>,
    approval_seen: Option<(u64, Instant)>,
    wiring: wiring::Wiring,
    keeper: keep_comments::Keeper,
    tab_row: tabs::TabRow,
    eye: eye_mark::EyeMark,
    _ipc: Option<IpcServer>,
    _runtime: Arc<tokio::runtime::Runtime>,
}

impl ArvineView {
    fn new(home: PathBuf, prefs: UiPrefs, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("build tokio runtime"),
        );

        let (mut mgr, ptys) = startup::start(&home);
        mgr.set_review_mode(prefs.review_mode);
        let wake = mgr.wake();
        let git_last = mgr.active_workspace_id().map(|id| (id, Instant::now()));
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
        let mut theme = Theme::from_prefs(prefs);
        settings_overlay::apply_appearance(&mut theme, cx);
        window.set_background_appearance(theme.window_background());
        cx.observe_window_appearance(window, |this, window, cx| {
            this.theme.resolve(window.appearance());
            cx.notify();
        })
        .detach();

        // Sleep until a PTY or the mux signals; the 16ms pause coalesces bursts to <= 60 redraws/s.
        let loop_wake = wake.clone();
        cx.spawn(async move |view, cx| loop {
            loop_wake.notified().await;
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let keep_going = view
                .update(cx, |this, cx| {
                    this.poll_edits(cx);
                    this.show_requested_file(cx);
                    if this.poll_dirty_events() | this.approval_changed() | this.poll_wiring() {
                        cx.notify();
                    }
                })
                .is_ok();
            if !keep_going {
                break;
            }
        })
        .detach();

        // Coarse 2s tick for what has no event source; a minimised window has no use for it.
        let tick_wake = wake.clone();
        cx.spawn(async move |view, cx| loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let ticked = view.update(cx, |this, cx| {
                // Redraw once more so a finished stream drops its status ring.
                let recent = |at: &Instant| at.elapsed() < canvas::STREAMING * 3;
                if this.last_activity.values().any(recent) {
                    cx.notify();
                }
                this.save_layout();
                this.keep_comments(cx);
                if this.shown || this.launch_exited() {
                    tick_wake.notify();
                }
            });
            if ticked.is_err() {
                break;
            }
        })
        .detach();

        Self::watch_window(window, cx);

        let mut view = Self {
            wiring: wiring::Wiring::new(&home, prefs),
            keeper: Default::default(),
            tab_row: Default::default(),
            terminal_settings: terminal_look::TerminalSettings::load(&home, || {
                cx.text_system().all_font_names()
            }),
            home,
            manager,
            ptys,
            spawn_failures,
            overview_mode: overview::OverviewMode::Hidden,
            overview_hover: false,
            overview_pinned: false,
            overview_page: overview::OverviewPage::Home,
            overview_expanded: HashSet::new(),
            pr_diffs: Default::default(),
            commits: Default::default(),
            branches: Default::default(),
            image_diffs: Default::default(),
            feed_filter: None,
            selected_diff_file: None,
            diff_tab: diff_view::DiffTab::default(),
            stage: cx.new(|_| stage_page::StagePage::new(theme)),
            worktree_input: None,
            worktree_status: None,
            worktree_creating: false,
            show_palette: false,
            show_menu: false,
            waiting_list: Default::default(),
            menu_at_press: false,
            show_review_flyout: false,
            show_view_settings: false,
            settings_page: settings_rows::Page::Appearance,
            settings_query: String::new(),
            dragging_opacity: false,
            sync_input: false,
            paste_ask: None,
            zen_mode: false,
            leader_armed: None,
            zoomed_pane: None,
            rss_label: process_rss_bytes()
                .map(format_mib)
                .unwrap_or_else(|| "n/a".to_string()),
            last_rss_refresh: Instant::now(),
            last_rss_bytes: process_rss_bytes().unwrap_or(0),
            last_activity: BTreeMap::new(),
            pane_diffs: Default::default(),
            canvas_scroll: Default::default(),
            overview_scroll: gpui::ScrollHandle::new(),
            cached_snapshots: BTreeMap::new(),
            mouse: mouse::MouseState::default(),
            resize: Default::default(),
            pane_drag: Default::default(),
            rename_edit: None,
            find_bar: None,
            palette_query: String::new(),
            palette_selected: 0,
            palette_scroll: gpui::ScrollHandle::new(),
            file_page: Default::default(),
            file_search: Default::default(),
            theme,
            focus_handle,
            last_mux_revision: 0,
            wake,
            git_last,
            git_gen: Arc::default(),
            git_focus_gained: false,
            shown: window.is_visible(),
            git_cwd: None,
            last_pty_gens: BTreeMap::new(),
            last_pty_sizes: BTreeMap::new(),
            launches_seen: Default::default(),
            approvals,
            approval_seen: None,
            eye: Default::default(),
            _ipc: ipc,
            _runtime: runtime,
        };
        view.poll_dirty_events();
        startup::save_on_quit(view.home.clone(), Arc::clone(&view.manager), cx);
        view.eye_look_around(cx);
        view.start_keeping_comments(cx);
        closing::ask_before_close(window, cx);
        view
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
        let (exited, raised) = refresh::sweep_launches(&mut mgr, &ptys, &mut self.launches_seen);
        dirty |= raised;
        for (ws, pid) in exited {
            ptys.remove(&pid);
            self.last_pty_gens.remove(&pid);
            self.last_pty_sizes.remove(&pid);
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

        // Asked before the spawns below, which give an ended launch's pane a new shell.
        dirty |= (self.wiring.edits.messages)
            .program_ended(|pane| ptys.get(&pane).is_none_or(|s| s.exit_code().is_some()));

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
                    refresh::could_not_start(&mut mgr, ws_id, pid, launch.as_ref(), msg);
                }
            }
            dirty = true;
        }

        // After the spawns, so a pane that got its new shell is never seen as ended.
        dirty |= refresh::sync_alive(&mut mgr, &ptys);

        let mut cwd_reports = Vec::new();
        let drawn = poll_dirty::drawn_panes(&mgr, self.zoomed_pane, self.wiring.tab.shown());
        let ws_ids: Vec<WorkspaceId> = mgr.workspaces().iter().map(|w| w.id).collect();
        for ws_id in &ws_ids {
            let pane_ids: Vec<PaneId> = mgr
                .workspace(*ws_id)
                .map(|w| w.panes.keys().copied().collect())
                .unwrap_or_default();
            for pid in pane_ids {
                if let Some(session) = ptys.get(&pid) {
                    let g = session.generation();
                    let output = self.last_pty_gens.get(&pid) != Some(&g);
                    let mut changed = false;
                    if output {
                        self.last_pty_gens.insert(pid, g);
                        let last = self.last_activity.insert(pid, Instant::now());
                        // output after a pause lights the workspace's ring
                        changed = last.is_none_or(|at| at.elapsed() >= canvas::STREAMING);
                    }
                    let events = session.drain_events();
                    if let Some(ws) = mgr.workspace_mut(*ws_id) {
                        if let Some(pane) = ws.panes.get_mut(&pid) {
                            changed |=
                                poll_dirty::apply_events(*ws_id, pane, events, &mut cwd_reports);
                        }
                    }
                    dirty |= poll_dirty::redraws(drawn.contains(&pid), output, changed);
                }
            }
        }
        if !cwd_reports.is_empty() {
            cwd::apply_reports(&mut mgr, cwd_reports);
        }
        if self.shown && self.last_rss_refresh.elapsed() >= Duration::from_secs(2) {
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
        dirty |= self.pane_diffs.take_changed();
        if git_refresh_due(self.git_last, active, self.git_focus_gained, now)
            && may_refresh(self.shown, self.git_last, active)
        {
            let target = active.and_then(|id| mgr.workspace(id).map(|w| (id, w.cwd.clone())));
            if let Some((id, cwd)) = target {
                self.git_last = Some((id, now));
                self.git_focus_gained = false;
                dirty |= self.pr_diffs.retry_failed();
                dirty |= overview::overview_visible(self.overview_mode, self.overview_hover);
                self.refresh_pane_diffs(mgr.workspace(id));
                let bg_mgr = Arc::clone(&self.manager);
                let git_gen = Arc::clone(&self.git_gen);
                let gen = git_gen.fetch_add(1, Ordering::SeqCst) + 1;
                // These spawn children: keep off the GPUI thread. Local results land before gh.
                self._runtime.spawn_blocking(move || {
                    let git = inspect_git(&cwd);
                    let wts = list_worktrees(&cwd);
                    {
                        let mut m = bg_mgr.lock().unwrap_or_else(|e| e.into_inner());
                        if git_gen.load(Ordering::SeqCst) != gen {
                            return;
                        }
                        if let Some(git) = readable_git(&mut m, id, &cwd, git) {
                            m.set_workspace_git(id, &cwd, git);
                        }
                        m.set_workspace_worktrees(id, &cwd, wts.unwrap_or_default());
                    }
                    let prs = list_pull_requests(&cwd);
                    let mut m = bg_mgr.lock().unwrap_or_else(|e| e.into_inner());
                    // A failed listing keeps the last one; an empty answer empties it.
                    if git_gen.load(Ordering::SeqCst) == gen {
                        m.set_workspace_prs(
                            id,
                            &cwd,
                            prs.map_err(|e| arvine_feed::redact_output(&e)),
                        );
                    }
                });
            }
        }
        dirty
    }

    fn refresh_active_snapshots(&mut self, active_pane_ids: &[PaneId]) {
        self.cached_snapshots
            .retain(|pid, _| active_pane_ids.contains(pid));
        let held = self.mouse.held(
            active_pane_ids,
            &self.cached_snapshots,
            &self.last_pty_sizes,
        );
        let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
        for &pid in active_pane_ids.iter().filter(|p| held != Some(**p)) {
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
        if self.wiring.tab.shown() {
            return; // the hidden layout stays as it is
        }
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

    pub(super) fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        self.show_palette = !self.show_palette;
        self.palette_query.clear();
        self.select_palette(0);
        if self.show_palette {
            self.open_file_search(cx);
        } else {
            self.file_search.close();
        }
        cx.notify();
    }

    fn select_palette(&mut self, row: usize) {
        self.palette_selected = row;
        self.palette_scroll.scroll_to_item(row);
    }

    pub(super) fn spawn_new_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wiring.tab.leave();
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let cwd = cwd::active_pane_cwd(&mgr)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let (ws_id, _) = mgr.create_workspace(tab_name(&cwd), cwd.clone());
        if let Ok(git) = inspect_git(&cwd) {
            mgr.set_workspace_git(ws_id, &cwd, git);
        }
        drop(mgr);
        self.poll_dirty_events();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn spawn_worktree_workspace(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_new_worktree(cx);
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
        self.mouse.selection = None;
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

    pub(super) fn jump_next_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wiring.tab.leave();
        let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((ws_id, pane_id)) = mgr.next_unread_pane() {
            let _ = mgr.focus_pane(ws_id, pane_id);
        }
        drop(mgr);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(super) fn toggle_zen_mode(&mut self) {
        self.zen_mode = !self.zen_mode;
        self.overview_mode = overview::mode_on_zen_change(self.zen_mode);
        self.overview_hover = false;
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
        self.file_search.close();
        match action {
            PaletteAction::NewWorkspace => self.spawn_new_workspace(window, cx),
            PaletteAction::NewWorktree => self.spawn_worktree_workspace(window, cx),
            PaletteAction::SplitRight => self.split_active(SplitAxis::Horizontal, window, cx),
            PaletteAction::SplitDown => self.split_active(SplitAxis::Vertical, window, cx),
            PaletteAction::ClosePane => self.run_shortcut(AppShortcut::ClosePane, window, cx),
            PaletteAction::CodePeek => self.open_peek(cx),
            PaletteAction::ToggleBarn => {
                self.open_overview_section(overview::Section::Barn, cx);
            }
            PaletteAction::ToggleDiff => {
                self.open_overview_page(overview::OverviewPage::Diff, cx);
            }
            PaletteAction::ToggleGlass => self.toggle_frosted(window, cx),
            PaletteAction::ToggleSync => {
                self.sync_input = !self.sync_input;
                cx.notify();
            }
            PaletteAction::ToggleZoom => self.toggle_zoom(cx),
            PaletteAction::ToggleZen => {
                self.toggle_zen_mode();
                cx.notify();
            }
            PaletteAction::NextUnread => self.jump_next_unread(window, cx),
            PaletteAction::CopyBuffer => self.run_shortcut(AppShortcut::CopyBuffer, window, cx),
            PaletteAction::ScrollBottom => self.scroll_active_pty(false, usize::MAX, cx),
            PaletteAction::FocusWorkspace(ws_id) => {
                self.wiring.tab.leave();
                let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                let _ = mgr.select_workspace(ws_id);
                drop(mgr);
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            PaletteAction::OpenFile { root, path, line } => {
                self.open_file_page(root, path, line, cx);
            }
            PaletteAction::FocusPane(ws_id, pane_id) => {
                self.wiring.tab.leave();
                let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                let _ = mgr.focus_pane(ws_id, pane_id);
                drop(mgr);
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
        }
    }

    fn write_active_pty(&mut self, data: &[u8]) {
        self.write_active_pty_each(|_| data.to_vec());
    }

    pub(super) fn write_active_pty_each(&mut self, make: impl Fn(&PtySession) -> Vec<u8>) {
        if let Some((ws, targets)) = self.input_targets() {
            self.write_panes_each(ws, &targets, make);
        }
    }

    /// The panes that input reaches now.
    pub(super) fn input_targets(&self) -> Option<(WorkspaceId, Vec<PaneId>)> {
        if self.wiring.tab.shown() {
            return None; // keys, pastes and drops never reach a hidden terminal
        }
        let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let ws = mgr.active_workspace_id()?;
        let w = mgr.workspace(ws)?;
        let targets = if self.sync_input {
            w.panes.keys().copied().collect()
        } else {
            vec![w.active_pane]
        };
        Some((ws, targets))
    }

    /// Writes to these panes of one workspace; a pane that is gone gets nothing.
    pub(super) fn write_panes_each(
        &mut self,
        ws: WorkspaceId,
        targets: &[PaneId],
        make: impl Fn(&PtySession) -> Vec<u8>,
    ) {
        {
            let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
            targets.iter().for_each(|&p| mgr.clear_notice(ws, p));
        }
        if !targets.is_empty() {
            let messages = &mut self.wiring.edits.messages;
            let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
            messages.program_ended(|pane| ptys.get(&pane).is_none_or(|s| s.exit_code().is_some()));
            for pane_id in targets.iter().copied() {
                if let Some(session) = ptys.get(&pane_id) {
                    session.scroll_to_bottom();
                    messages.write(pane_id, &make(session), |b| session.write_input(b));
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
                self.file_search.close();
                cx.notify();
            }
            "tab" => self.tab_palette_group(ks.modifiers, cx),
            "up" => {
                self.select_palette(self.palette_row().saturating_sub(1));
                cx.notify();
            }
            "down" => {
                let workspaces: Vec<_> = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.workspaces().into_iter().cloned().collect()
                };
                let all = self
                    .file_search
                    .with_files(build_palette_entries(&workspaces), &self.palette_query);
                let visible_len = filter_palette(&all, &self.palette_query).len();
                let max_idx = visible_len.saturating_sub(1);
                self.select_palette(self.palette_selected.saturating_add(1).min(max_idx));
                cx.notify();
            }
            "backspace" => {
                self.palette_query.pop();
                self.select_palette(0);
                self.search_files(cx);
                cx.notify();
            }
            "enter" => {
                let workspaces: Vec<_> = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.workspaces().into_iter().cloned().collect()
                };
                let all = self
                    .file_search
                    .with_files(build_palette_entries(&workspaces), &self.palette_query);
                let matches = filter_palette(&all, &self.palette_query);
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
                            self.select_palette(0);
                            self.search_files(cx);
                            cx.notify();
                        }
                    } else if lower == "space" {
                        self.palette_query.push(' ');
                        self.select_palette(0);
                        self.search_files(cx);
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
        if self.closing_key(event, window, cx) {
            return; // so does the question before closing
        }
        if self.paste_question_key(event, window, cx) {
            return; // and the question before a paste
        }
        if self.file_page_key(event, cx) {
            return; // the open file page keeps the key from the pane
        }
        if self.waiting_key(event, cx) {
            return;
        }
        if self.search_key(event, cx) {
            return; // the typed text never reaches the pane
        }
        // Behind the settings window a half-typed reason or name waits, and gets no keys.
        if !self.show_view_settings && self.peek_key(event, window, cx) {
            return; // the deny reason never reaches the terminal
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
        if !self.show_view_settings && self.rename_key(event, window, cx) {
            return;
        }
        if self.worktree_input_key(event, window, cx) {
            return;
        }
        if self.escape_closes_menu(event, cx) {
            return;
        }
        if self.find_bar_key(event, cx) {
            return; // typing goes to the find field, never to a pane
        }
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            if self.show_menu {
                self.show_menu = false;
                cx.notify();
                return;
            }

            if self.show_view_settings {
                self.show_view_settings = false;
                self.end_dragging_opacity();
                cx.notify();
                return;
            }
            if self.pr_diffs.close_peek() {
                cx.notify();
                return;
            }
            if overview::overview_visible(self.overview_mode, self.overview_hover) {
                self.overview_hover = false;
                self.overview_page = overview::OverviewPage::Home;
                cx.notify();
                return;
            }
        }

        let ks = &event.keystroke;
        let m = ks.modifiers;
        let leader = is_leader(&ks.key, m.control, m.shift, m.alt);
        let armed = armed && self.leader_armed.is_some();
        if self.show_view_settings && self.settings_key(ks, armed, cx) {
            return; // typing goes to the search, never to a pane
        }
        if armed {
            self.leader_armed = None;
            if leader {
                if !self.message_has_keys(cx) {
                    self.mouse.selection = None;
                    self.write_active_pty(&[0x00]);
                }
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
        if self.wiring.tab.shown() {
            match code_peek::route(shortcut) {
                code_peek::Route::Run => {}
                code_peek::Route::Close => return self.close_peek_tab(cx),
                code_peek::Route::Drop => return,
            }
        }
        match shortcut {
            AppShortcut::NewWorkspace => self.spawn_new_workspace(window, cx),
            AppShortcut::ReopenTab => self.reopen_closed_tab(window, cx),
            AppShortcut::SplitRight => self.split_active(SplitAxis::Horizontal, window, cx),
            AppShortcut::SplitDown => self.split_active(SplitAxis::Vertical, window, cx),
            AppShortcut::ClosePane => {
                let target = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    mgr.active_workspace_id()
                        .and_then(|ws| mgr.workspace(ws).map(|w| (ws, w.active_pane)))
                };
                if let Some((ws_id, pane_id)) = target {
                    self.ask_or_close_pane(ws_id, pane_id, window, cx);
                }
            }
            AppShortcut::ToggleDiff => {
                self.open_overview_page(overview::OverviewPage::Diff, cx);
            }
            AppShortcut::ToggleBarn => {
                self.open_overview_section(overview::Section::Barn, cx);
            }
            AppShortcut::CodePeek => self.open_peek(cx),
            AppShortcut::TogglePalette => self.toggle_palette(cx),
            AppShortcut::ToggleFrost => self.toggle_frosted(window, cx),
            AppShortcut::ToggleSync => {
                self.sync_input = !self.sync_input;
                cx.notify();
            }
            AppShortcut::ToggleZoom => self.toggle_zoom(cx),
            AppShortcut::ToggleZen => {
                self.toggle_zen_mode();
                cx.notify();
            }
            AppShortcut::ResizeShrink => self.adjust_root_ratio(-0.05, cx),
            AppShortcut::ResizeGrow => self.adjust_root_ratio(0.05, cx),
            AppShortcut::ScrollUp => self.scroll_active_pty(true, 10, cx),
            AppShortcut::ScrollDown => self.scroll_active_pty(false, 10, cx),
            AppShortcut::NextUnread => self.jump_next_unread(window, cx),
            AppShortcut::CopyBuffer => self.copy_selection_or_buffer(cx),
            AppShortcut::PasteClipboard if self.paste_message(cx) => {}
            AppShortcut::PasteClipboard => self.paste_clipboard(cx),
            AppShortcut::Find => self.open_find(cx),
            AppShortcut::PreviousPrompt | AppShortcut::NextPrompt => {
                // The find bar closes when focus leaves its pane.
                let elsewhere = self.wiring.tab.shown()
                    || self.show_menu
                    || self.show_view_settings
                    || self.find_bar.is_some()
                    || self.context_menu_open();
                let pane = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    let ws = mgr.active_workspace_id().and_then(|id| mgr.workspace(id));
                    ws.map(|w| w.active_pane)
                };
                let key = {
                    let ptys = self.ptys.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(session) = pane.and_then(|p| ptys.get(&p)) else {
                        return;
                    };
                    let key = prompt_key(shortcut, session.in_alternate_screen(), elsewhere);
                    let before = session.scrollback_offset();
                    match key {
                        PromptKey::Older => _ = session.previous_prompt(),
                        PromptKey::Newer => _ = session.next_prompt(),
                        PromptKey::Send(_) | PromptKey::Nothing => {}
                    }
                    if session.scrollback_offset() != before {
                        self.mouse.selection = None;
                        cx.notify();
                    }
                    key
                };
                if let PromptKey::Send(bytes) = key {
                    self.mouse.selection = None;
                    self.write_active_pty(bytes);
                    cx.notify();
                }
            }
            AppShortcut::NextTab | AppShortcut::PreviousTab => {
                let shown = self.wiring.tab.shown();
                let edits = &self.wiring.edits;
                let asked = edits.view == edits::PeekView::Edits
                    && (edits.review.ask.is_some() || edits.review.compare.is_some());
                // Stay rather than drop a typed tab name or deny reason.
                let reason = self.wiring.code_peek.reason.as_ref();
                let typed = reason.is_some_and(|(_, text)| !text.is_empty());
                if self.rename_edit.is_some() || shown && (asked || typed) {
                    return;
                }
                let listed = self.wiring.tab.listed;
                let forward = shortcut == AppShortcut::NextTab;
                let to = {
                    let mut mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
                    let ids: Vec<WorkspaceId> = mgr.workspaces().iter().map(|w| w.id).collect();
                    let active = mgr.active_workspace_id();
                    let to = tab_step(&ids, active, listed, shown, forward);
                    if let Some(Some(id)) = to {
                        let _ = mgr.select_workspace(id);
                    }
                    to
                };
                match to {
                    Some(Some(_)) => {
                        self.wiring.tab.leave();
                        cx.notify();
                    }
                    Some(None) => self.open_peek(cx),
                    None => {}
                }
            }
        }
    }

    fn sync_pty_sizes(&mut self, window: &Window, layout: &SplitNode) {
        let vp = window.viewport_size();
        let canvas_w = f32::from(vp.width);
        let canvas_h = f32::from(vp.height) - MENUBAR_PX - STATUS_BAR_PX;
        // One font for all panes, so any painted grid gives the cell size.
        let cell = self
            .mouse
            .bounds
            .borrow()
            .values()
            .next()
            .map_or(FALLBACK_CELL_PX, |g| {
                (f32::from(g.cell_w), f32::from(g.line_h))
            });
        let desired = compute_pane_grid_sizes(layout, canvas_w, canvas_h, cell);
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
                let (title, agent_label, has_notif, alive) = {
                    let mgr = self.manager.lock().unwrap_or_else(|e| e.into_inner());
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
                                p.alive,
                            )
                        })
                        .unwrap_or_else(|| {
                            (format!("pane-{pid}"), "shell".to_string(), false, false)
                        })
                };

                let snap = self.cached_snapshots.get(&pid).map(|(_, s)| s.as_ref());
                let scrollback = snap.map_or(0, |s| s.scrollback_offset);
                let is_focused = pid == active_pane;
                let is_zoomed = self.zoomed_pane == Some(pid);
                let is_pulsing = self
                    .last_activity
                    .get(&pid)
                    .is_some_and(|at| at.elapsed() < canvas::STREAMING);

                let border_color = if has_notif {
                    t.notify()
                } else if self.sync_input {
                    t.warm_orange(0x99)
                } else if is_focused {
                    t.border_focus()
                } else {
                    t.border()
                };

                let dot_color = if has_notif {
                    t.notify()
                } else if is_pulsing {
                    t.warm_yellow(0xff)
                } else if alive {
                    t.diff_add()
                } else {
                    t.text_muted()
                };

                let terminal = self.terminal_element(pid, snap, is_focused);

                resize::node_box(node)
                    .flex_grow(1.)
                    .flex()
                    .flex_col()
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
                    .child(
                        self.drag_handle(ws_id, pid, cx)
                            .child(self.render_pane_header(
                                ws_id,
                                pid,
                                pane_header::HeaderInfo {
                                    title,
                                    agent_label,
                                    dot_color,
                                    scrollback,
                                    is_zoomed,
                                    diff: self.pane_diff(ws_id, pid),
                                },
                                cx,
                            )),
                    )
                    .child(
                        wire_pane_mouse(div().id(("pane-scroll", pid)), pid, cx)
                            .flex_1()
                            .overflow_scroll()
                            .scrollbar_width(px(0.))
                            .p(Space::sm())
                            .flex()
                            .flex_col()
                            .map(|body| self.terminal_settings.dress(body))
                            .text_color(t.text_primary())
                            .when(pane_dimmed(is_focused, self.sync_input, has_notif), |el| {
                                el.opacity(t.idle_opacity())
                            })
                            .child(terminal)
                            .children(self.start_notice(pid, snap.is_some())),
                    )
                    .children(self.render_find_bar(pid, cx))
                    .map(|pane| self.drag_probe(pid, pane))
                    .map(|pane| self.measured(pid, is_focused, pane))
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
                    (node, *axis, *ratio),
                    (first, second),
                    (first_el, second_el),
                    cx,
                )
            }
        }
    }
}

impl Render for ArvineView {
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
        let open: Vec<WorkspaceId> = workspaces.iter().map(|w| w.id).collect();
        cx.default_global::<diff_view::reviewed::Reviewed>()
            .keep_tabs(&open);

        self.sync_pages();
        self.message_has_keys(cx);
        self.reveal_focus(active_ws.as_ref(), window);
        self.sync_pr_diffs(active_ws.as_ref(), cx);
        self.sync_find_bar(cx);
        self.sync_commits(active_ws.as_ref(), cx);
        self.sync_branches(active_ws.as_ref(), cx);
        self.sync_image_diff(active_ws.as_ref(), window, cx);
        let peek = self.wiring.tab.shown();
        let lit = active_ws_id.filter(|_| !peek);
        self.eye_settle(cx);
        let menubar = self.render_menubar(&workspaces, lit, window, cx);
        let canvas = match &active_ws {
            _ if peek => self.render_code_peek(cx),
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
                .child("No open tab.")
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
                        .flex()
                        .items_center()
                        .gap(Space::xs())
                        .child(icons::icon(icons::PLUS, 14., t.icon()))
                        .child("New tab"),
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

        let body = div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_row()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .flex_col()
                    .relative()
                    .child(
                        div()
                            .id("canvas-scroll")
                            .track_scroll(&self.canvas_scroll.handle)
                            .flex_1()
                            .min_h(px(0.))
                            .scrollbar_width(px(0.))
                            .overflow_x_scroll()
                            .overflow_y_hidden()
                            .flex()
                            .child(canvas),
                    )
                    .children(self.render_pagination(cx)),
            );

        let status_bar = self.render_status_bar(status_left, cx);

        let mut root = div()
            .relative()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                let overlay_open = this.show_view_settings
                    || this.show_menu
                    || this.show_palette
                    || this.waiting_list.borrow().is_some()
                    || this.dragging_opacity
                    || this.pane_drag.is_moving()
                    || this.file_page.is_open();
                let x = f32::from(ev.position.x);
                let y = f32::from(ev.position.y);
                let vp = window.viewport_size();
                let bottom_edge = f32::from(vp.height) - STATUS_BAR_PX;
                let in_band = y >= MENUBAR_PX && y <= bottom_edge;
                if this.message_has_keys(cx)
                    || this
                        .commits
                        .keeps_panel(this.wiring.code_peek.reason.is_some())
                {
                    // Typing a deny reason, a commit message or a search: the panel stays.
                } else if this.overview_mode == overview::OverviewMode::Hidden && !overlay_open {
                    let vp_w = f32::from(vp.width);
                    let mut panel_w = overview::overview_panel_width(this.overview_page) + 20.0;
                    if this.pr_diffs.peek_open() {
                        panel_w += pr_diffs::peek_reach(vp_w);
                    }
                    let next_ov_hover = overview::hover_after_move(
                        this.overview_hover,
                        &mut this.overview_pinned,
                        overview::opening_distance(
                            this.overview_hover,
                            ev.pressed_button.is_some(),
                            in_band.then_some(vp_w - x),
                        ),
                        panel_w,
                    );
                    if next_ov_hover != this.overview_hover {
                        this.overview_hover = next_ov_hover;
                        cx.notify();
                    }
                    this.peek_outside_move(in_band.then_some(vp_w - x), cx);
                } else if this.overview_hover {
                    this.overview_hover = false;
                    cx.notify();
                }
                this.drag_divider(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.end_dragging_opacity();
                    this.end_divider_drag();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.end_dragging_opacity();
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

        root = root.children(self.render_pane_drag(window, cx));

        if overview::overview_visible(self.overview_mode, self.overview_hover) {
            root = root.child(self.render_floating_overview(active_ws.as_ref(), cx));
            let width = f32::from(window.viewport_size().width);
            root = root.children(self.render_pr_peek(active_ws.as_ref(), width, cx));
        } else if self.overview_mode == overview::OverviewMode::Hidden {
            root = root.child(self.render_overview_edge_hint());
        }

        if self.show_view_settings {
            root = root.child(self.render_view_settings_popover(cx));
        }

        root = root.children(self.render_file_page(window, cx));
        if self.show_palette {
            root = root.child(self.render_palette_overlay(&workspaces, cx));
        }
        if self.show_menu {
            root = root.child(self.render_menu_dropdown(window, cx));
        }
        if let Some(menu) = self.render_context_menu(cx) {
            root = root.child(menu);
        }
        root = root.children(self.render_paste_question(cx));
        root = root.children(self.render_closing_overlay(cx));
        if let Some(overlay) = self.render_approval_overlay() {
            root = root.child(overlay);
        }

        root
    }
}

pub fn launch_gui(home: PathBuf) -> Result<(), String> {
    let prefs = load_ui_prefs(&home);
    let initial_bg = Theme::from_prefs(prefs).window_background();
    Application::with_platform(gpui_platform::current_platform(false))
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            icons::add_type_font(cx);
            let bounds = Bounds::centered(None, size(px(1400.), px(880.)), cx);
            let h = home.clone();
            cx.spawn(async move |cx| {
                let _ = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(bounds)),
                            window_background: initial_bg,
                            titlebar: Some(TitlebarOptions {
                                title: Some("Arvine".into()),
                                appears_transparent: true,
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                        move |window, cx| cx.new(|cx| ArvineView::new(h, prefs, window, cx)),
                    )
                    .await;
            })
            .detach();
        });
    Ok(())
}
