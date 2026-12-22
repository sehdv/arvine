//! Inspector regressions for the Overview panel state, the worktree prompt, worktree actions,
//! background git refresh and the committed app icon. Each check accepts any of several fixes.

fn read(rel: &str) -> String {
    let path = format!("{}/{}", env!("CARGO_MANIFEST_DIR"), rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

fn between(src: &str, start: &str, end: &str) -> String {
    let (_, rest) = src
        .split_once(start)
        .unwrap_or_else(|| panic!("start marker not found: {start}"));
    let (body, _) = rest
        .split_once(end)
        .unwrap_or_else(|| panic!("end marker not found after start: {end}"));
    body.to_string()
}

fn any(text: &str, tokens: &[&str]) -> bool {
    tokens.iter().any(|t| text.contains(t))
}

const MOD: &str = "src/gui/mod.rs";
const OVERVIEW: &str = "src/gui/overview.rs";
const WORKTREES: &str = "src/gui/worktrees_view.rs";
const MENU: &str = "src/gui/menu.rs";

/// The root mouse-move code that decides whether the Overview panel stays visible.
fn hover_block() -> String {
    between(&read(MOD), ".on_mouse_move(", "this.drag_divider(ev, cx);")
}

fn open_page_fn() -> String {
    between(
        &read(OVERVIEW),
        "fn open_overview_page(",
        "fn render_overview_edge_hint(",
    )
}

#[test]
fn hidden_worktree_prompt_never_takes_keys() {
    let body = between(
        &read(WORKTREES),
        "fn worktree_input_key(",
        "fn create_worktree_async(",
    );
    let gate = between(&body, "if !self.show_menu {", "let Some(input)");
    assert!(
        gate.contains("self.worktree_input = None"),
        "closing the menu must cancel the prompt, or later keys are swallowed"
    );
}

#[test]
fn new_worktree_opens_the_menu_flyout_not_the_overview() {
    let open = between(
        &read(WORKTREES),
        "fn begin_new_worktree(",
        "fn worktree_input_key(",
    );
    assert!(open.contains("self.show_menu = true"));
    assert!(open.contains("self.show_review_flyout = false"));
    assert!(!open.contains("overview"), "it must not open the overview");
    let menu = read(MENU);
    assert!(menu.contains("self.render_worktree_flyout()"));
    let row = between(&menu, "MenuItem::NewWorktree => {", "MenuItem::SplitRight");
    assert!(row.contains("return;"), "the menu must stay open");
}

#[test]
fn only_one_menu_flyout_is_open_at_a_time() {
    // Whitespace removed, so line endings and indentation do not matter.
    let menu: String = read(MENU).split_whitespace().collect();
    let opened = menu.matches("show_review_flyout=true;").count();
    let cancelled = menu
        .matches("show_review_flyout=true;self.worktree_input=None;")
        .count()
        + menu
            .matches("show_review_flyout=true;this.worktree_input=None;")
            .count();
    assert!(opened > 0, "no place opens Review");
    assert_eq!(
        opened, cancelled,
        "opening Review must drop the worktree prompt"
    );
}

#[test]
fn create_error_stays_in_the_flyout_and_success_closes_the_menu() {
    let create = between(
        &read(WORKTREES),
        "fn create_worktree_async(",
        "fn open_or_switch_worktree(",
    );
    let (ok, err) = create.split_once("Err(err) =>").expect("error arm");
    assert!(ok.contains("this.show_menu = false"));
    assert!(!err.contains("show_menu") && !err.contains("worktree_input"));
    let flyout = between(
        &read(WORKTREES),
        "fn render_worktree_flyout(",
        "fn render_worktrees_drawer(",
    );
    assert!(flyout.contains("worktree_status") && flyout.contains("name, name:base or :branch"));
}

#[test]
fn a_creation_in_flight_blocks_a_second_one() {
    let src: String = read(WORKTREES).split_whitespace().collect();
    assert!(
        src.contains("letbusy=std::mem::replace(&mutself.worktree_creating,true);")
            && src.contains("if!busy{self.create_worktree_async("),
        "Enter must be guarded by the in-flight flag, not by the status text"
    );
    assert!(src.contains("this.worktree_creating=false;matchres{"));
    // Reopening the prompt or another action must not touch the flag.
    assert_eq!(src.matches("worktree_creating").count(), 2);
}

/// Fields that an opener assigns, apart from the ones the hover code already overwrites.
fn open_markers(body: &str) -> Vec<String> {
    let known = [
        "overview_mode",
        "overview_hover",
        "overview_page",
        "worktree_status",
    ];
    body.lines()
        .filter_map(|l| l.trim().strip_prefix("self."))
        .filter_map(|l| l.split_once(" = "))
        .map(|(field, _)| field.to_string())
        .filter(|f| !known.contains(&f.as_str()))
        .collect()
}

fn survives_mouse_move(opener: &str) -> bool {
    let block = hover_block();
    open_markers(opener).iter().any(|f| block.contains(f))
}

#[test]
fn page_opened_by_shortcut_survives_the_next_mouse_move() {
    assert!(
        survives_mouse_move(&open_page_fn()),
        "the first mouse move left of the panel hides a page the user just opened"
    );
}

#[test]
fn every_explicit_open_survives_the_next_mouse_move() {
    let openers = [("open_overview_page", open_page_fn())];
    let bad: Vec<&str> = openers
        .iter()
        .filter(|(_, body)| !survives_mouse_move(body))
        .map(|(name, _)| *name)
        .collect();
    assert!(bad.is_empty(), "hidden by the next mouse move: {bad:?}");
}

fn link(id: &str, end: &str) -> String {
    between(&read(OVERVIEW), id, end)
}

#[test]
fn pull_requests_header_opens_the_pull_requests_tab() {
    assert!(
        link("ov-open-prs", ".when(prs.is_empty()").contains("PullRequests"),
        "the Pull Requests header opens the Diff page on whatever tab was last used"
    );
}

#[test]
fn overview_home_links_choose_the_matching_diff_tab() {
    let changes = ["DiffTab::Changes", "DiffTab::default()"];
    let links = [
        ("ov-open-prs", ".when(prs.is_empty()", &["PullRequests"][..]),
        ("ov-diff-file", ".child(f.path.clone())", &changes),
    ];
    let bad: Vec<&str> = links
        .iter()
        .filter(|(id, end, want)| !any(&link(id, end), want))
        .map(|(id, _, _)| *id)
        .collect();
    assert!(bad.is_empty(), "links that keep a stale tab: {bad:?}");
}

#[test]
fn show_all_expands_in_place_and_keeps_every_action_reachable() {
    let ov = read(OVERVIEW);
    let order = [
        "id: \"ov-open-diff\"",
        "id: \"ov-open-worktrees\"",
        "id: \"ov-open-prs\"",
        "id: \"ov-open-barn\"",
        ".child(\"Panes\")",
    ]
    .map(|m| ov.find(m).unwrap_or_else(|| panic!("missing {m}")));
    assert!(order.is_sorted(), "section order: {order:?}");
    for token in [
        "render_worktrees_drawer(",
        "render_barn_drawer(",
        "Show less",
    ] {
        assert!(ov.contains(token), "home lacks {token}");
    }
    let drawer = read(WORKTREES);
    assert!(
        !drawer.contains("wt-ide"),
        "an open in editor button is back"
    );
    for id in ["wt-reveal", "wt-rm"] {
        assert!(drawer.contains(id), "worktree rows lost {id}");
    }
    for gone in ["wt-new-btn", "wt-prune-btn", "prune_worktrees"] {
        assert!(!drawer.contains(gone), "{gone} is back");
    }
    assert!(read("src/gui/panels.rs").contains("barn-clear"));
}

#[test]
fn sessions_and_context_pages_are_gone() {
    for file in [MOD, OVERVIEW, "src/gui/wiring.rs", MENU] {
        let src = read(file);
        for token in [
            "sessions_view",
            "context_view",
            "OverviewPage::Sessions",
            "OverviewPage::Context",
        ] {
            assert!(!src.contains(token), "{file} still has {token}");
        }
    }
}

const ACTIONS: [(&str, &str); 2] = [
    ("fn remove_worktree_entry(", "fn run_worktree_action("),
    ("fn create_worktree_async(", "fn open_or_switch_worktree("),
];

#[test]
fn failed_worktree_removal_is_reported() {
    let (start, end) = ACTIONS[0];
    assert!(
        between(&read(WORKTREES), start, end).contains("worktree_status"),
        "git refuses to remove a dirty or locked worktree and the user is told nothing"
    );
}

#[test]
fn every_worktree_action_reports_its_error() {
    let src = read(WORKTREES);
    let bad: Vec<&str> = ACTIONS
        .iter()
        .filter(|(start, end)| !between(&src, start, end).contains("worktree_status"))
        .map(|(start, _)| *start)
        .collect();
    assert!(bad.is_empty(), "errors dropped in: {bad:?}");
}

fn refresh_block() -> String {
    between(
        &read(MOD),
        "if git_refresh_due(",
        "fn refresh_active_snapshots(",
    )
}

/// True when gh is bounded, or the probe result is stored or its task ends before gh is called.
fn independent_of_gh(probe: &str, store: &str) -> bool {
    let git = read("../mux/src/git.rs");
    let call = between(&git, "fn list_pull_requests(", "pub fn inspect_git(");
    if any(&call, &["timeout", "try_wait"]) {
        return true;
    }
    let block = refresh_block();
    let Some(gh) = block.find("list_pull_requests(") else {
        return true;
    };
    let at = block.find(probe).expect("probe is called");
    any(&block[at.min(gh)..at.max(gh)], &[store, "spawn_blocking"])
}

#[test]
fn git_status_does_not_wait_for_the_github_cli() {
    assert!(
        independent_of_gh("inspect_git(", "set_workspace_git("),
        "local git status is stored only after an unbounded network call returns"
    );
}

#[test]
fn no_local_git_result_waits_for_the_github_cli() {
    let probes = [
        ("inspect_git(", "set_workspace_git("),
        ("list_worktrees(", "set_workspace_worktrees("),
    ];
    let bad: Vec<&str> = probes
        .iter()
        .filter(|(probe, store)| !independent_of_gh(probe, store))
        .map(|(probe, _)| *probe)
        .collect();
    assert!(bad.is_empty(), "held back by gh: {bad:?}");
}

/// True when an old value is dropped on a failed probe or when the directory changes.
fn stale_value_is_dropped(store: &str, field: &str) -> bool {
    let on_move = between(&read(MOD), "if cwd::cwd_changed(", "if git_refresh_due(");
    let follow = between(
        &read("../mux/src/workspace.rs"),
        "fn follow_active_cwd(",
        "pub struct WorkspaceManager",
    );
    let block: String = refresh_block().split_whitespace().collect();
    let (_, after) = block.split_once(store).expect("result is stored");
    let (call, tail) = after.split_once(";").expect("store call ends");
    on_move.contains(store)
        || follow.contains(&format!("self.{field}"))
        || tail.starts_with("}else")
        || block.matches(store).count() > 1
        || call.contains("unwrap_or")
}

#[test]
fn pull_requests_of_the_previous_repo_are_dropped() {
    assert!(
        stale_value_is_dropped("set_workspace_prs(", "prs"),
        "after cd to a directory where gh fails, the pull requests of the old repo stay listed"
    );
}

#[test]
fn no_repo_data_survives_a_move_to_another_directory() {
    let kept = [
        ("set_workspace_prs(", "prs"),
        ("set_workspace_worktrees(", "worktrees"),
    ];
    let bad: Vec<&str> = kept
        .iter()
        .filter(|(store, field)| !stale_value_is_dropped(store, field))
        .map(|(_, field)| *field)
        .collect();
    assert!(
        bad.is_empty(),
        "still showing data of the previous directory: {bad:?}"
    );
}

const ICON: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/arvine.ico");

#[test]
fn app_icon_is_committed() {
    assert!(
        std::path::Path::new(ICON).exists(),
        "build.rs skips the resource without assets/arvine.ico, so the exe has no icon"
    );
}

#[test]
fn app_icon_holds_every_size_windows_asks_for() {
    let ico = std::fs::read(ICON).unwrap_or_else(|e| panic!("cannot read {ICON}: {e}"));
    assert_eq!(ico[0..4], [0, 0, 1, 0], "ICO magic");
    let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
    let sizes: Vec<u8> = (0..count).map(|i| ico[6 + i * 16]).collect();
    for want in [16u8, 24, 32, 48, 64, 0] {
        assert!(
            sizes.contains(&want),
            "no {want} px entry (0 is 256): {sizes:?}"
        );
    }
}
