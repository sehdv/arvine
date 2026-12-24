//! A double click on a pane's row renames that pane. Source checks of the wiring; the
//! outcome of a key is tested beside it in `gui/rename.rs`.

/// A gui source without its whitespace and without its tests.
fn source(name: &str) -> String {
    let path = format!("{}/src/gui/{name}", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(path).expect(name);
    let code = src.split("#[cfg(test)]").next().unwrap_or_default();
    code.split_whitespace().collect()
}

fn between<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
    let (_, rest) = src.split_once(from).expect(from);
    rest.split_once(to).expect(to).0
}

#[test]
fn a_double_click_on_an_open_row_edits_that_panes_name() {
    let src = source("panels.rs");
    let open = between(&src, "fnrender_sidebar(", "fnrender_compact_sidebar(");
    assert!(open.contains(
        "this.show_pane(ws_id,pane_id,window,cx);ifev.click_count>=2{this.begin_rename(pane_id,&name);}"
    ));
    assert!(open.contains("letlabel=self.sidebar_label(pane_id,&row.name);"));
    assert!(open.contains("letname=row.name.clone();"));
    assert_eq!(
        src.matches("begin_rename(").count(),
        1,
        "compact tiles do not rename"
    );
}

#[test]
fn only_the_edited_panes_row_shows_the_field() {
    let src = source("rename.rs");
    assert!(src.contains("Some((e,_))ife.ws==pane=>"));
    assert!(src.contains("self.rename_edit=Some((NameEdit::new(pane,name),name.to_string()));"));
}

#[test]
fn the_window_renames_panes_and_no_longer_workspaces() {
    let src = source("rename.rs");
    assert!(src.contains("mgr.rename_pane(pane,&name)"));
    assert!(!src.contains("rename_workspace"));
}

#[test]
fn a_closed_pane_ends_the_edit_and_lets_the_key_through() {
    let src = source("rename.rs");
    let key = between(&src, "fnrename_key(", "press(");
    assert!(key.contains("w.panes.contains_key(&pane)){self.rename_edit=None;returnfalse;}"));
}

#[test]
fn the_open_field_takes_keys_before_the_terminal() {
    let src = source("mod.rs");
    let keys = between(&src, "fnhandle_key_down(", "fnrender(");
    let field = keys.find("ifself.rename_key(event,window,cx){return;}");
    let typed = keys.find("self.worktree_input_key(");
    assert!(field.expect("rename_key") < typed.expect("worktree input"));
}
