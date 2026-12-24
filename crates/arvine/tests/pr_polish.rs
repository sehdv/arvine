//! The pull request views are wired to the listing error and the pills.

fn read(file: &str) -> String {
    let path = format!("{}/src/gui/{file}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).expect("source")
}

#[test]
fn every_empty_list_says_why_it_could_not_load() {
    for file in ["pr_list.rs", "overview.rs", "diff_view.rs"] {
        assert!(read(file).contains("load_error(t, "), "{file}");
    }
}

#[test]
fn the_reason_is_redacted_before_it_is_kept() {
    assert!(read("mod.rs").contains("arvine_feed::redact_output(&e)"));
}

#[test]
fn draft_and_read_only_are_pills() {
    assert!(read("pr_list.rs").contains(r#"badge(t, "draft")"#));
    assert!(read("edits_diff.rs").contains(r#"badge(t, "read only")"#));
}

#[test]
fn the_listing_asks_for_the_changed_file_count() {
    assert!(read("../../../mux/src/git.rs").contains("statusCheckRollup,changedFiles"));
}
