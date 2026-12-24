//! Release builds use thin LTO, one codegen unit and no symbols. Panics still unwind, and dev and
//! test builds keep Cargo's defaults.

/// The workspace manifest's lines, without comments, blanks and line endings.
fn manifest() -> Vec<String> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml");
    let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    src.lines()
        .map(|l| l.split('#').next().unwrap_or_default().trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

#[test]
fn the_release_profile_holds_exactly_these_settings() {
    let lines = manifest();
    let mut release: Vec<&str> = lines
        .iter()
        .skip_while(|l| *l != "[profile.release]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .map(String::as_str)
        .collect();
    release.sort_unstable();
    // The whole section, so a `panic` or any other setting added here fails too.
    assert_eq!(
        release,
        ["codegen-units = 1", "lto = \"thin\"", "strip = \"symbols\"",]
    );
}

#[test]
fn no_other_profile_is_changed_and_panic_is_never_set() {
    let lines = manifest();
    let profiles: Vec<&String> = lines.iter().filter(|l| l.contains("profile")).collect();
    assert_eq!(profiles, ["[profile.release]"]);
    assert!(!lines.iter().any(|l| l.starts_with("panic")));
}
