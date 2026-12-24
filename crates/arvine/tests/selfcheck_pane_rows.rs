//! The sidebar's wiring: what a click, the close button and both widths of the list do.

/// `panels.rs` without its tests, comments and whitespace (so CRLF does not matter).
fn panels() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gui/panels.rs");
    let src = std::fs::read_to_string(path).expect("panels.rs");
    src.split("#[cfg(test)]")
        .next()
        .unwrap_or_default()
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .flat_map(str::split_whitespace)
        .collect()
}

fn between<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
    let (_, rest) = src.split_once(from).expect(from);
    rest.split_once(to).expect(to).0
}

#[test]
fn a_click_focuses_the_pane_leaves_the_tab_reveals_it_and_takes_the_keyboard() {
    let src = panels();
    let click = between(&src, "fnshow_pane(", "fnrender_sidebar(");
    let steps = [
        "focus_pane(ws,pane)",
        "drop(mgr)",
        "self.wiring.tab.leave()",
        "self.reveal_again()",
        "window.focus(&self.focus_handle,cx)",
        "cx.notify()",
    ];
    let at: Vec<_> = steps
        .iter()
        .map(|step| click.find(step).unwrap_or_else(|| panic!("no {step}")))
        .collect();
    assert!(at.is_sorted(), "{at:?}");
}

#[test]
fn both_widths_list_the_same_panes_and_click_the_same_way() {
    let src = panels();
    let open = between(&src, "fnrender_sidebar(", "fnrender_compact_sidebar(");
    let (_, compact) = src
        .split_once("fnrender_compact_sidebar(")
        .expect("compact");
    for list in [open, compact] {
        assert!(list.contains("self.sidebar_rows(workspaces,active_ws_id)"));
        assert!(list.contains("this.show_pane(ws_id,pane_id,window,cx)"));
        assert_eq!(list.matches("show_pane(").count(), 1);
    }
    assert!(compact.contains(".size(px(32.))"));
    assert!(compact.contains("tip(t,row.tooltip())"));
}

#[test]
fn close_shuts_that_pane_as_its_header_does_without_selecting_the_row() {
    let src = panels();
    let close = between(&src, "(\"row-close\",pane_id)", "icons::CLOSE");
    assert!(close
        .contains("cx.stop_propagation();this.close_pane_or_workspace(ws_id,pane_id,window,cx);"));
    assert!(close.contains(".invisible().group_hover(\"pane-row\",|s|s.visible())"));
    assert!(!src.contains("close_workspace_by_id"));
    assert!(!src.contains("click_count") && !src.contains("begin_rename"));
}

#[test]
fn the_rows_are_built_from_each_panes_status_and_folder_with_one_lock() {
    let src = panels();
    let build = between(&src, "fnsidebar_rows(", "fnshow_pane(");
    for part in [
        "self.pane_status_of(pane,&in_review)",
        "self.folder_git(dir)",
        "self.panes_in_review()",
    ] {
        assert_eq!(build.matches(part).count(), 1, "{part}");
    }
    assert!(!build.contains(".lock()"), "a second manager lock");
    let (_, lists) = src.split_once("fnrender_sidebar(").expect("lists");
    assert!(!lists.contains(".lock()"), "the lists lock for themselves");
    assert_eq!(lists.matches("row.status,").count(), 2, "both rings");
    assert_eq!(lists.matches("row.marked").count(), 2, "both marks");
}

#[test]
fn a_reveal_can_be_asked_for_again() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gui/canvas.rs");
    let src = std::fs::read_to_string(path).expect("canvas.rs");
    let src: String = src.split_whitespace().collect();
    assert!(src.contains(
        "fnreveal_again(&mutself){self.canvas_scroll.seen=None;self.canvas_scroll.hovered=None;}"
    ));
}
