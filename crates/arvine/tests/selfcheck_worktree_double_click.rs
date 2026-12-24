//! A repeated click on a worktree row or its remove button does nothing: the first click of a
//! remove moves the rows, so the second one lands on another row. Source checks; real clicks need
//! the running app.

/// The drawer without comments and whitespace.
fn drawer() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/gui/worktrees_view.rs");
    let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    let code: String = src
        .split("#[cfg(test)]")
        .next()
        .unwrap_or_default()
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect::<String>()
        .split_whitespace()
        .collect();
    let (_, body) = code
        .split_once("fnrender_worktrees_drawer(")
        .expect("drawer");
    body.to_string()
}

#[test]
fn both_listeners_act_on_a_first_click_only() {
    let d = drawer();
    for (action, guarded) in [
        (
            "this.open_or_switch_worktree(",
            "|this,e:&MouseDownEvent,window,cx|{ifis_first_click(e.click_count){this.open_or_switch_worktree(",
        ),
        // The button stops the click before the guard, so a repeated one never reaches the row.
        (
            "this.remove_worktree_entry(",
            "|this,e:&MouseDownEvent,window,cx|{cx.stop_propagation();ifis_first_click(e.click_count){this.remove_worktree_entry(",
        ),
    ] {
        assert_eq!(d.matches(action).count(), 1, "{action}");
        assert!(d.contains(guarded), "{action} also runs on a repeated click");
    }
}

#[test]
fn no_click_path_skips_the_guard_and_the_folder_button_is_unchanged() {
    let d = drawer();
    // A row, its folder button and its remove button: no other way to react to a click.
    assert_eq!(d.matches(".on_mouse_down(").count(), 3);
    for other in [".on_click(", ".on_mouse_up(", ".on_any_mouse_down("] {
        assert!(!d.contains(other), "{other}");
    }
    assert_eq!(d.matches("ifis_first_click(").count(), 2);
    assert!(d.contains(
        "cx.listener(move|_,_,_,cx|{cx.stop_propagation();crate::opener::show_folder(cx,&reveal);})"
    ));
}

#[test]
fn nothing_outside_this_file_opens_or_removes_a_worktree() {
    let mut dirs = vec![std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src"
    ))];
    let mut read = 0;
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("source folder") {
            let path = entry.expect("source entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if !path.ends_with("worktrees_view.rs") {
                let src = std::fs::read_to_string(&path).unwrap_or_default();
                read += 1;
                for action in ["open_or_switch_worktree(", "remove_worktree_entry("] {
                    assert!(!src.contains(action), "{action} in {}", path.display());
                }
            }
        }
    }
    assert!(read > 20, "read only {read} files");
}
