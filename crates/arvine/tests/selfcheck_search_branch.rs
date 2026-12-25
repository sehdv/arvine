//! The command search names the branch of the folder a pane is in, also away from its
//! holder's folder.

use std::path::{Path, PathBuf};

use arvine::palette::{
    build_palette_entries, filter_palette, name_branches, PaletteAction, PaletteEntry,
};
use arvine_mux::workspace::{PaneId, SplitAxis, Workspace, WorkspaceId, WorkspaceManager};

fn folder(name: &str) -> PathBuf {
    PathBuf::from("top").join(name)
}

/// One pane in `cwd`, held by `name` whose folder "demo" is on "main".
fn moved(name: &str, cwd: &str) -> (Vec<Workspace>, WorkspaceId, PaneId) {
    let mut mgr = WorkspaceManager::new();
    let (ws, pane) = mgr.create_workspace(name, folder("demo"));
    let mut spaces: Vec<Workspace> = mgr.workspaces().into_iter().cloned().collect();
    spaces[0].worktree_branch = Some("main".into());
    spaces[0].panes.get_mut(&pane).expect("pane").cwd = folder(cwd);
    (spaces, ws, pane)
}

fn pane_entry(entries: &[PaletteEntry]) -> &PaletteEntry {
    entries.last().expect("pane entry")
}

#[test]
fn a_pane_entry_takes_the_branch_the_lookup_knows() {
    // (holder name, pane folder, what the lookup says of it, subtitle)
    let table: [(&str, &str, Option<Option<&str>>, &str); 8] = [
        ("demo", "demo", Some(Some("feat/own")), "demo · feat/own"),
        ("demo", "demo", None, "demo · main"),
        ("demo", "demo", Some(None), "demo"),
        (
            "demo",
            "wt-alpha",
            Some(Some("feat/alpha")),
            "wt-alpha · feat/alpha · demo",
        ),
        ("demo", "wt-alpha", None, "wt-alpha · demo"),
        ("demo", "wt-alpha", Some(None), "wt-alpha · demo"),
        (
            "billing",
            "wt-alpha",
            Some(Some("feat/alpha")),
            "wt-alpha · feat/alpha · billing",
        ),
        (
            "workspace",
            "wt-alpha",
            Some(Some("feat/alpha")),
            "wt-alpha · feat/alpha",
        ),
    ];
    for (name, cwd, known, want) in table {
        let (spaces, ..) = moved(name, cwd);
        let entries = name_branches(build_palette_entries(&spaces), &spaces, |dir: &Path| {
            assert_eq!(dir, folder(cwd), "asked about the pane's own folder");
            known.map(|branch| branch.map(str::to_string))
        });
        assert_eq!(
            pane_entry(&entries).subtitle,
            want,
            "{name} {cwd} {known:?}"
        );
    }
}

#[test]
fn a_pane_is_found_by_its_branch_and_nothing_else_changes() {
    let (spaces, ws, pane) = moved("demo", "wt-alpha");
    let built = build_palette_entries(&spaces);
    let named = name_branches(built.clone(), &spaces, |_| Some(Some("qxj/zvk".into())));

    let shown = filter_palette(&named, "qxj/zvk");
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].action, PaletteAction::FocusPane(ws, pane));

    assert_eq!(named.len(), built.len());
    let commands = built.len() - 1;
    assert_eq!(named[..commands], built[..commands]);
    assert_eq!(named[commands].title, built[commands].title);
    assert_eq!(named[commands].action, built[commands].action);
}

/// The count, the arrow keys, Enter and the drawn list must filter the same entries.
#[test]
fn every_list_of_the_window_names_the_branches() {
    let gui = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui");
    let mut calls = 0;
    for file in std::fs::read_dir(gui).expect("read gui") {
        let path = file.expect("entry").path();
        if path.is_dir() {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read source");
        let code = src.split("mod tests {").next().unwrap_or_default();
        let code: String = code.split_whitespace().collect();
        let filtered = code.matches("filter_palette(&").count();
        for part in [
            "letall=name_branches(build_palette_entries(",
            "self.folder_git(dir).map(|g|g.branch)",
        ] {
            assert_eq!(code.matches(part).count(), filtered, "{path:?}: {part}");
        }
        assert_eq!(
            code.matches("build_palette_entries(").count(),
            filtered,
            "{path:?}"
        );
        calls += filtered;
    }
    assert_eq!(calls, 4, "count, down, enter and the drawn list");
}

/// Several holders with several panes: each entry takes the answer for its own folder.
#[test]
fn each_pane_of_each_holder_takes_its_own_folders_branch() {
    let mut mgr = WorkspaceManager::new();
    let dirs = ["own", "проект", "a b", "detached", "unknown"];
    for holder in ["one", "two"] {
        let (ws, first) = mgr.create_workspace(holder, folder(holder));
        for _ in 1..dirs.len() {
            mgr.split_pane(ws, first, SplitAxis::Horizontal)
                .expect("split");
        }
    }
    let mut spaces: Vec<Workspace> = mgr.workspaces().into_iter().cloned().collect();
    let mut want = Vec::new();
    for ws in &mut spaces {
        for (pane, dir) in ws.panes.values_mut().zip(dirs) {
            pane.cwd = folder(dir);
            want.push(match dir {
                "detached" | "unknown" => format!("{dir} · {}", ws.name),
                _ => format!("{dir} · b-{dir} · {}", ws.name),
            });
        }
    }
    assert_eq!(want.len(), 2 * dirs.len());

    let lookup = |dir: &Path| -> Option<Option<String>> {
        let name = dir.file_name()?.to_str()?;
        match name {
            "unknown" => None,
            "detached" => Some(None),
            _ => Some(Some(format!("b-{name}"))),
        }
    };
    let built = build_palette_entries(&spaces);
    let named = name_branches(built.clone(), &spaces, lookup);
    let commands = built.len() - want.len();
    let got: Vec<_> = named[commands..].iter().map(|e| &e.subtitle).collect();
    assert_eq!(got, want.iter().collect::<Vec<_>>());
    assert_eq!(named[..commands], built[..commands]);
    assert_eq!(name_branches(named.clone(), &spaces, lookup), named);
    assert_eq!(name_branches(built.clone(), &spaces, |_| None), built);
}
