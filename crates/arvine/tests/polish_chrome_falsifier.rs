//! A pane's diff count must show that pane's diff, a long workspace name must stay inside its
//! fixed-height sidebar card, and icons must stand out on every surface they are drawn on.
//! The source checks accept any of several fixes.

use arvine::theme::{Appearance, Theme, UiPrefs};
use gpui::Rgba;

fn gui_sources() -> Vec<(String, String)> {
    let dir = format!("{}/src/gui", env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read {dir}: {e}"))
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let src = std::fs::read_to_string(&path).expect("read source");
            let name = path.file_name().expect("name").to_string_lossy();
            (name.into_owned(), src)
        })
        .collect()
}

fn source(name: &str) -> String {
    let mut all = gui_sources().into_iter();
    let found = all.find(|(file, _)| file == name);
    found.unwrap_or_else(|| panic!("missing {name}")).1
}

/// The function in `src` named `name`, up to the next function.
fn function<'a>(src: &'a str, name: &str) -> &'a str {
    src.split("fn ")
        .find(|f| f.starts_with(&format!("{name}(")))
        .unwrap_or_else(|| panic!("missing fn {name}"))
}

/// True when opening the page already on screen shuts it, whichever pane it was opened for.
fn opener_toggles_blindly() -> bool {
    let overview = source("overview.rs");
    let opener = function(&overview, "open_overview_page");
    let knows_pane = ["PaneId", "pane_id", "active_pane"];
    opener.contains("self.overview_hover = false") && !knows_pane.iter().any(|t| opener.contains(t))
}

/// A handler that moves to another pane or workspace, then calls the toggling opener as is.
fn shuts_the_page_of_another_pane(handler: &str) -> bool {
    let Some(open) = handler.find("open_overview_page(") else {
        return false;
    };
    let before = &handler[..open];
    let moves = ["focus_pane(", "select_workspace("]
        .iter()
        .any(|t| before.contains(t));
    let guarded = ["overview_hover = false", "active_pane"]
        .iter()
        .any(|t| before.contains(t));
    moves && !guarded
}

#[test]
fn clicking_another_panes_diff_count_does_not_shut_the_diff_page() {
    let src = source("pane_header.rs");
    let (_, rest) = src.split_once("when_some(diff").expect("diff count");
    let (handler, _) = rest.split_once("added > 0").expect("diff numbers");
    assert!(
        !(opener_toggles_blindly() && shuts_the_page_of_another_pane(handler)),
        "with pane A's diff open, a click on pane B's count focuses B and closes the page"
    );
}

#[test]
fn no_click_that_changes_the_pane_shuts_the_page_it_opens() {
    let blind = opener_toggles_blindly();
    let bad: Vec<String> = gui_sources()
        .iter()
        .filter(|(_, src)| {
            src.split("cx.listener(")
                .skip(1)
                .any(|handler| blind && shuts_the_page_of_another_pane(handler))
        })
        .map(|(file, _)| file.clone())
        .collect();
    assert!(bad.is_empty(), "page toggled after moving focus: {bad:?}");
}

fn one_line(body: &str) -> bool {
    [
        "truncate()",
        "text_ellipsis",
        "whitespace_nowrap",
        "line_clamp",
    ]
    .iter()
    .any(|t| body.contains(t))
}

/// Text in gpui wraps by default, so a card of fixed height needs one-line text.
fn card_height_is_fixed() -> bool {
    function(&source("panels.rs"), "sidebar_card").contains(".h(px(")
}

#[test]
fn a_long_workspace_name_stays_inside_its_sidebar_card() {
    let panels = source("panels.rs");
    let fits = !card_height_is_fixed()
        || one_line(function(&panels, "sidebar_card"))
        || one_line(function(&panels, "render_sidebar"));
    assert!(
        fits,
        "a 48 character name wraps to three lines and spills over the 42px card"
    );
}

#[test]
fn every_fixed_height_sidebar_card_keeps_a_variable_label_on_one_line() {
    let shared =
        !card_height_is_fixed() || one_line(function(&source("panels.rs"), "sidebar_card"));
    let mut bad = Vec::new();
    for (file, src) in gui_sources() {
        for body in src.split("fn ").filter(|f| !f.starts_with("sidebar_card(")) {
            let variable = ["sidebar_label(", "&ws.name"]
                .iter()
                .any(|t| body.contains(t));
            if body.contains("sidebar_card(") && variable && !shared && !one_line(body) {
                let name = body.split('(').next().unwrap_or_default();
                bad.push(format!("{file}: {name}"));
            }
        }
    }
    assert!(bad.is_empty(), "labels that can wrap: {bad:?}");
}

fn solid(appearance: Appearance) -> Theme {
    Theme::from_prefs(UiPrefs {
        appearance,
        frosted: false,
        ..UiPrefs::default()
    })
}

/// WCAG contrast ratio; theme.rs keeps its own copy private.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let luminance = |c: Rgba| {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn light_icons_stand_out_on_an_active_button() {
    let t = solid(Appearance::Light);
    let ratio = contrast(t.icon(), t.bg_card_active());
    assert!(ratio >= 3.0, "{ratio}");
}

#[test]
fn icons_stand_out_on_every_surface() {
    let mut bad = Vec::new();
    for appearance in [Appearance::Dark, Appearance::Light] {
        let t = solid(appearance);
        for (name, bg) in [
            ("base", t.bg_base()),
            ("menubar", t.bg_menubar()),
            ("sidebar", t.bg_sidebar()),
            ("header", t.bg_header()),
            ("panel", t.bg_panel()),
            ("dropdown", t.bg_dropdown()),
            ("floating", t.bg_floating()),
            ("card", t.bg_card()),
            ("active card", t.bg_card_active()),
        ] {
            let ratio = contrast(t.icon(), bg);
            if ratio < 3.0 {
                bad.push(format!("{appearance:?} {name}: {ratio}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}
