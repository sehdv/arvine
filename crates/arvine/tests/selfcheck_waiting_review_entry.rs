//! A held review has a Code Peek entry in both sidebar widths, whatever became of its pane.

/// A source file of the GUI without its tests, comments and whitespace.
fn source(name: &str) -> String {
    let path = format!("{}/src/gui/{name}", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(path).expect(name);
    src.split("#[cfg(test)]")
        .next()
        .unwrap_or_default()
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .flat_map(str::split_whitespace)
        .collect()
}

fn entry() -> String {
    let src = source("panels.rs");
    let (_, entry) = src.split_once("fnrender_sidebar_entry(").expect("entry");
    entry.to_string()
}

#[test]
fn whether_a_review_waits_comes_from_the_reviews_not_from_the_rows() {
    let src = source("panels.rs");
    assert!(src.contains("(rows,!in_review.is_empty())"));
    for width in ["false", "true"] {
        let call = format!(".children(self.render_sidebar_entry({width},waiting,cx))");
        assert_eq!(src.matches(&call).count(), 1, "{call}");
    }
    let waiting = "let(rows,waiting)=self.sidebar_rows(workspaces,active_ws_id);";
    assert_eq!(src.matches(waiting).count(), 2);
    assert_eq!(src.matches("render_peek_entry(").count(), 1);
}

#[test]
fn without_a_review_the_entry_is_as_before_and_with_one_the_tab_list_does_not_matter() {
    let entry = entry();
    assert!(entry.contains("if!waiting{returnself.render_peek_entry(compact,cx);}"));
    assert!(!entry.contains("listed"));
    assert!(entry.contains("self.ring(WsStatus::Review,entry)"));
}

#[test]
fn a_click_on_either_width_goes_to_the_held_review() {
    let entry = entry();
    let click = "this.wiring.pr_list.deselect();this.open_held(cx);";
    assert_eq!(entry.matches(click).count(), 1);
    assert_eq!(entry.matches("on_mouse_down(").count(), 1);
    assert!(!entry.contains("open_peek"), "that shows the agents' edits");
}

#[test]
fn the_entry_reads_nothing_of_its_own() {
    let entry = entry();
    for costly in [".lock()", "panes_in_review", "pending_number", "folder_git"] {
        assert!(!entry.contains(costly), "{costly}");
    }
}
