//! Closing the window or quitting asks first: the wiring that a unit test cannot reach.

use std::fs;
use std::path::Path;

fn gui() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui")
}

fn squash(source: &str) -> String {
    source.split_whitespace().collect()
}

fn read(name: &str) -> String {
    squash(&fs::read_to_string(gui().join(name)).expect("source is readable"))
}

/// Every source file under `dir`, squashed, as (path, text).
fn sources(dir: &Path, found: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).expect("source dir is readable") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            sources(&path, found);
        } else {
            let text = fs::read_to_string(&path).expect("source is readable");
            found.push((path.display().to_string(), squash(&text)));
        }
    }
}

#[test]
fn every_way_of_closing_goes_through_the_question() {
    for (name, call) in [
        (
            "menu.rs",
            "MenuItem::Quit => self.close_or_ask(Close::Quit, window, cx),",
        ),
        (
            "menu.rs",
            "_ => this.close_or_ask(Close::Window, window, cx),",
        ),
        ("closing.rs", "this.may_close(Close::Window, window, cx)"),
        ("closing.rs", "window.on_window_should_close(cx,"),
        (
            "closing.rs",
            "if self.may_close(how, window, cx) { close_now(how, window, cx);",
        ),
        ("mod.rs", "closing::ask_before_close(window, cx);"),
    ] {
        assert!(read(name).contains(&squash(call)), "{name}: {call}");
    }
}

#[test]
fn nothing_else_in_the_gui_closes_or_looks_at_processes() {
    let mut files = Vec::new();
    sources(&gui(), &mut files);
    assert!(files.len() > 30, "only {} files", files.len());
    let mut looks = 0;
    for (path, text) in &files {
        looks += text.matches("Running::now()").count();
        // An OS session end must stay unblockable: the one hook on the app's quit only saves.
        let hooks = usize::from(path.ends_with("startup.rs"));
        assert_eq!(text.matches("on_app_quit(").count(), hooks, "{path}");
        if !path.ends_with("closing.rs") {
            for call in [".quit()", "remove_window()", "on_window_should_close"] {
                assert!(!text.contains(call), "{path}: {call}");
            }
        }
    }
    assert_eq!(looks, 1, "one snapshot, taken only when asked");
}

#[test]
fn the_question_takes_keys_right_after_an_agent_launch() {
    let source = read("mod.rs");
    let body = &source[source.find("fnhandle_key_down(").expect("key handler")..];
    let at = |call: &str| body.find(&squash(call)).expect(call);
    let ours = at("self.closing_key(");
    assert!(at("self.approval_key(") < ours, "approval first");
    for later in [
        "self.peek_key(",
        "leader_live(",
        "self.handle_palette_key(",
        "self.rename_key(",
        "self.worktree_input_key(",
        "self.escape_closes_menu(",
        "self.settings_key(",
        "self.write_active_pty",
        "map_keystroke(",
    ] {
        assert!(ours < at(later), "{later}");
    }
}

#[test]
fn the_dialog_covers_everything_but_an_agent_launch() {
    let mod_rs = read("mod.rs");
    let at = |call: &str| mod_rs.find(&squash(call)).expect(call);
    assert!(at("self.render_context_menu(cx)") < at("self.render_closing_overlay(cx)"));
    assert!(at("self.render_closing_overlay(cx)") < at("self.render_approval_overlay()"));
    let source = read("closing.rs");
    for part in [
        ".occlude()",
        "deferred(",
        ".with_priority(",
        "if !self.approvals.pending().is_empty() { ask.shown_at = None; return None; }",
        "self.wiring.edits.closer = Some(",
        "return ev.is_held && closer == Some(ev.keystroke.key.as_str());",
    ] {
        assert!(source.contains(&squash(part)), "{part}");
    }
}

#[test]
fn closing_a_pane_or_workspace_is_moved_unchanged_and_never_asks() {
    let moved = squash(
        r#"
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
"#,
    );
    assert!(read("closing.rs").contains(&moved));
    assert!(!read("mod.rs").contains("fnclose_pane_or_workspace("));
    let lines = fs::read_to_string(gui().join("mod.rs")).expect("mod.rs");
    assert!(lines.lines().count() <= 1490, "{}", lines.lines().count());
}
