//! Up in command search moves one row up from the row that is highlighted, also after the
//! list got shorter. Source checks: the window code has no headless harness here.

use std::path::Path;

fn between(file: &str, from: &str, to: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    let src = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {file}: {e}"))
        .replace("\r\n", "\n");
    let start = src
        .find(from)
        .unwrap_or_else(|| panic!("{file}: no {from}"));
    let len = src[start..]
        .find(to)
        .unwrap_or_else(|| panic!("{file}: no {to} after {from}"));
    // Without whitespace, so how rustfmt wraps a line does not matter.
    src[start..start + len].split_whitespace().collect()
}

#[test]
fn up_moves_from_the_highlighted_row() {
    let up = between("src/gui/mod.rs", "\"up\" =>", "\"down\" =>");
    assert!(
        up.contains("self.select_palette(self.palette_row().saturating_sub(1));"),
        "{up}"
    );
}

#[test]
fn the_highlighted_row_is_limited_to_the_filtered_list_of_the_current_workspaces() {
    let body = between("src/gui/panels.rs", "fn palette_row(", "\n    }");
    for part in [
        "mgr.workspaces()",
        "build_palette_entries(&open)",
        "letcount=filter_palette(&all,&self.palette_query).len();",
        "self.palette_selected.min(count.saturating_sub(1))",
    ] {
        assert!(body.contains(part), "no {part}: {body}");
    }
}
