//! The Overview home page is one scroll area whose sections expand in place. A command that
//! opens a section must put it on screen, and rows must fit the home panel's width.
//! Each check accepts any of several fixes.

fn read(rel: &str) -> String {
    let path = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

const OVERVIEW: &str = "src/gui/overview.rs";
const WORKTREES: &str = "src/gui/worktrees_view.rs";

/// The function in `src` whose signature starts with `fn name(`, up to the next function.
fn function<'a>(src: &'a str, name: &str) -> &'a str {
    src.split("fn ")
        .find(|f| f.starts_with(&format!("{name}(")))
        .unwrap_or_else(|| panic!("missing fn {name}"))
}

/// Scrolls to the section, or collapses the others so that it cannot be pushed out of view.
fn reveals(body: &str) -> bool {
    ["scroll", "reveal", "clear()", "retain(", "HashSet::from"]
        .iter()
        .any(|t| body.contains(t))
}

fn clips_or_shrinks(src: &str, child: &str) -> bool {
    let (before, _) = src
        .split_once(child)
        .unwrap_or_else(|| panic!("missing {child}"));
    let element = &before[before.rfind("div()").expect("element")..];
    [
        "overflow_hidden",
        "overflow_x_hidden",
        "truncate",
        "text_ellipsis",
        "min_w(px(0.))",
    ]
    .iter()
    .any(|t| element.contains(t))
}

/// Width the worktree rows were laid out for before they moved into the home page.
fn home_is_wide_enough() -> bool {
    let src = read(OVERVIEW);
    let (_, rest) = src
        .split_once("OverviewPage::Home => ")
        .expect("home panel width");
    let width: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    width.parse::<f32>().is_ok_and(|w| w >= 400.0)
}

#[test]
fn barn_command_brings_the_barn_section_on_screen() {
    let src = read(OVERVIEW);
    assert!(
        reveals(function(&src, "open_overview_section")),
        "the barn is the third section: with Worktrees or Pull Requests expanded above it, the Barn \
         shortcut opens the panel at the top and the barn stays below the fold"
    );
}

#[test]
fn every_command_that_expands_a_section_brings_it_on_screen() {
    let mut hidden = Vec::new();
    for file in [OVERVIEW, WORKTREES] {
        for body in read(file).split("fn ") {
            let name = body.split('(').next().unwrap_or_default();
            // A click on the section itself: it is already on screen.
            if name != "toggle_section"
                && body.contains("overview_expanded.insert(")
                && !reveals(body)
                && !body.contains("self.open_overview_section(")
            {
                hidden.push(format!("{file}: {name}"));
            }
        }
    }
    assert!(
        hidden.is_empty(),
        "sections opened without being brought on screen (the worktree prompt takes the \
         keyboard while invisible): {hidden:?}"
    );
}

#[test]
fn worktree_row_name_does_not_run_over_the_row_buttons() {
    let src = read(WORKTREES);
    assert!(
        home_is_wide_enough() || clips_or_shrinks(&src, ".child(label)"),
        "an unclipped branch name overflows the 316px panel's rows onto their buttons"
    );
}

#[test]
fn every_single_line_row_text_on_the_home_page_is_clipped() {
    let (overview, worktrees) = (read(OVERVIEW), read(WORKTREES));
    let pr_diffs = read("src/gui/pr_diffs.rs");
    let bad: Vec<&str> = [
        (&worktrees, ".child(label)"),
        (&worktrees, ".child(path_str)"),
        (&overview, ".child(label)"),
        (&pr_diffs, ".child(path)"),
        (&overview, ".child(r.summary.clone())"),
    ]
    .into_iter()
    .filter(|(src, child)| !clips_or_shrinks(src, child))
    .map(|(_, child)| child)
    .collect();
    assert!(
        home_is_wide_enough() || bad.is_empty(),
        "row text that can overflow: {bad:?}"
    );
}
