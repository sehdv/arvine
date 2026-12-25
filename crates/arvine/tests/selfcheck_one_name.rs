//! A renamed pane has one name: the pane header and the Overview list show its label, which
//! `PaneState::label` makes the user's name, else the program's title. Source checks of the wiring.

#[test]
fn the_header_and_the_overview_list_name_a_pane_by_its_label() {
    for (name, from, to) in [
        ("mod.rs", "fnrender_split(", "self.render_pane_header("),
        ("overview.rs", "letpanes_list:", ".unwrap_or_default();"),
    ] {
        let path = format!("{}/src/gui/{name}", env!("CARGO_MANIFEST_DIR"));
        let src = std::fs::read_to_string(path).expect(name);
        let src: String = src.split_whitespace().collect();
        let (_, rest) = src.split_once(from).expect(from);
        // The list's first `unwrap_or_default` ends it; the header's lookup ends at its use.
        let (part, _) = rest.split_once(to).expect(to);
        assert!(part.contains("p.label().to_string(),"), "{name}");
        assert!(!part.contains("p.title"), "{name}");
    }
}
