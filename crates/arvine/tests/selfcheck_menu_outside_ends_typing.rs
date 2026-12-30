//! Every way the app menu closes also ends typing a worktree name. Source checks; the pointer
//! needs the app.
//!
//! A name left behind would never take a key: `worktree_input_key` drops it while the menu is
//! closed. But the Edits view's keys run first and see it as typing, so the first Ctrl+Enter or
//! Ctrl+Backspace after the close would fall through.

/// `file` of src/gui without its unit tests and without any whitespace.
fn code(file: &str) -> String {
    let path = format!("{}/src/gui/{file}", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    let code = src.split("#[cfg(test)]\nmod tests").next().unwrap_or(&src);
    code.split_whitespace().collect()
}

/// The part of `file` after `from`, up to `to`.
fn block(file: &str, from: &str, to: &str) -> String {
    let src = code(file);
    let (_, rest) = src.split_once(from).expect(from);
    rest.split_once(to).expect(to).0.to_string()
}

#[test]
fn every_way_of_closing_the_app_menu_drops_the_name() {
    let ways = [
        (
            "a press outside",
            "menu.rs",
            "letclose=",
            "div().absolute()",
        ),
        (
            "a chosen row",
            "menu.rs",
            "MenuItem::Quit=>self.close_or_ask(Close::Quit,window,cx),}",
            "fnmenu_item_live(",
        ),
        (
            "the logo",
            "menu.rs",
            "menu_after(this.menu_at_press,MenuEvent::TriggerClick);",
            "cx.notify();",
        ),
        (
            "a created worktree",
            "worktrees_view.rs",
            "i.finished_by(&slug)){",
            "this.poll_dirty_events();",
        ),
    ];
    for (way, file, from, to) in ways {
        let block = block(file, from, to);
        assert!(block.contains("worktree_input=None;"), "{way}: {block}");
    }
}

/// Every `.rs` file of src/gui, by its path below it.
fn gui_files(below: &str) -> Vec<String> {
    let dir = format!("{}/src/gui/{below}", env!("CARGO_MANIFEST_DIR"));
    let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("cannot read {dir}: {e}"));
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.expect("entry");
        let name = format!("{below}{}", entry.file_name().to_string_lossy());
        if entry.path().is_dir() {
            files.extend(gui_files(&format!("{name}/")));
        } else if name.ends_with(".rs") {
            files.push(name);
        }
    }
    files.sort();
    files
}

#[test]
fn escape_reaches_the_menu_only_once_the_name_is_gone() {
    let keys = block("mod.rs", "fnhandle_key_down(", "self.show_menu=false;");
    assert!(keys.contains("ifself.worktree_input_key(event,window,cx){return;}"));
    let taken = block(
        "worktrees_view.rs",
        "letSome(input)=self.worktree_input.as_mut()else{returnfalse;};",
        "fncreate_worktree_async(",
    );
    assert!(!taken.contains("returnfalse"), "{taken}");
    assert!(taken.ends_with("}true}"), "{taken}");
    assert!(taken.contains("WorktreeInputOutcome::Cancel=>{self.worktree_input=None;"));
    assert!(code("worktrees_view.rs").contains(r#""escape"=>returnWorktreeInputOutcome::Cancel,"#));
}

#[test]
fn the_review_flyout_is_never_up_beside_the_name() {
    let all: String = gui_files("").iter().map(|file| code(file)).collect();
    let shown = all.matches("show_review_flyout=true;").count();
    let dropped = all
        .matches("show_review_flyout=true;self.worktree_input=None;")
        .count()
        + all
            .matches("show_review_flyout=true;this.worktree_input=None;")
            .count();
    assert!(shown > 0);
    assert_eq!(shown, dropped);
    let opened = all.matches("worktree_input=Some(").count();
    let paired = all
        .matches("self.show_review_flyout=false;self.worktree_input=Some(")
        .count();
    assert!(opened > 0);
    assert_eq!(opened, paired);
}

#[test]
fn the_name_stays_while_the_menu_is_open() {
    let arm = block(
        "menu.rs",
        "MenuItem::NewWorktree=>{",
        "MenuItem::SplitRight=>",
    );
    assert!(
        arm.contains("self.spawn_worktree_workspace(window,cx);return;"),
        "the worktree row reaches the close: {arm}"
    );
    assert!(!arm.contains("worktree_input"), "{arm}");
    // Only this row and the review row, which drops the name itself, leave before the close.
    let run = block("menu.rs", "fnrun_menu_item(", "fnmenu_item_live(");
    assert_eq!(run.matches("return").count(), 2, "{run}");

    let stop = ".on_mouse_down(MouseButton::Left,|_,_,cx|cx.stop_propagation())";
    let panel = block("menu.rs", r#".id("app-menu-dropdown")"#, ".child(");
    assert!(
        panel.contains(stop),
        "a press in the panel reaches the layer"
    );
    let flyout = block(
        "worktrees_view.rs",
        r#".id("menu-worktree-flyout")"#,
        ".child(",
    );
    assert!(flyout.starts_with(".occlude()"), "{flyout}");
    assert!(flyout.contains("cx.stop_propagation()"), "{flyout}");
}
